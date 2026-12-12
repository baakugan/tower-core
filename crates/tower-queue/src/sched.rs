//! Scheduler core — pure logic, no I/O. Every call takes `now` (ms since the epoch); the daemon owns the
//! clock, the store, the GPU poller and the hook caller around it.
//!
//! - **Ledger:** an item in state `granted` or `running` holds the needs of its current step.
//! - **Order:** queued items by (priority desc, pos asc), per resource. An item is admitted when it fits and
//!   needs no lane or device that an earlier waiting item needs; every waiting item reserves all its
//!   current step needs, so nothing overtakes it on a shared resource. When every item shares one lane this
//!   is strict head-of-line order. The first queued item is still the head (display order).
//! - **Fit:** per device `min(total − claimed, real_free − margin)` (real part only when a reading exists);
//!   lanes are exclusive.
//! - **Leases** queue like jobs, then hold until released or expired; a lease with a hook is asked to let go
//!   when a front item (first in line for all its resources) is short on something it holds.

use crate::types::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevKind {
    /// a GPU; real values from nvidia-smi by this index
    Gpu { index: u32 },
    /// system memory; real value = MemAvailable
    Ram,
    /// ledger only, no real reading
    Pool,
}

impl DevKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DevKind::Gpu { .. } => "gpu",
            DevKind::Ram => "ram",
            DevKind::Pool => "pool",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub kind: DevKind,
    pub label: Option<String>,
    /// MiB
    pub total: u64,
    /// MiB kept free in the reality check
    pub margin: u64,
}

#[derive(Clone, Debug)]
pub struct Timing {
    pub poll_s: u64,
    pub idle_ttl_s: u64,
    pub grant_ttl_s: u64,
    pub job_ttl_s: u64,
    pub lease_ttl_s: u64,
    pub hook_timeout_s: u64,
    pub hook_retry_s: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { poll_s: 5, idle_ttl_s: 90, grant_ttl_s: 60, job_ttl_s: 300, lease_ttl_s: 60, hook_timeout_s: 120, hook_retry_s: 30 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Resources {
    pub devices: Vec<Device>,
    pub lanes: Vec<String>,
    pub timing: Timing,
}

/// One real reading of a device (MiB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Real {
    pub total: u64,
    pub used: u64,
    pub free: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchedErr {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

fn err(status: u16, code: &'static str, message: impl Into<String>) -> SchedErr {
    SchedErr { status, code, message: message.into() }
}

/// A release hook the daemon must call now.
#[derive(Clone, Debug, PartialEq)]
pub struct HookCall {
    pub lease: u64,
    pub hook: Hook,
}

/// Why a queued item cannot be admitted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blockers {
    /// devices short in the ledger (claims) — a lease hook can help
    pub devices: Vec<String>,
    /// lanes held by someone else
    pub lanes: Vec<String>,
    /// devices short only in the reality check (untracked usage)
    pub real: Vec<String>,
}

pub struct Sched {
    pub res: Resources,
    items: BTreeMap<u64, Item>,
    next_id: u64,
    real: BTreeMap<String, Real>,
    dirty: BTreeSet<u64>,
}

/// Lanes and devices needed by earlier waiting items during one walk of the queue.
#[derive(Default)]
struct Reserved {
    lanes: BTreeSet<String>,
    devices: BTreeSet<String>,
}

impl Reserved {
    fn touches(&self, n: &Needs) -> bool {
        n.lanes.iter().any(|l| self.lanes.contains(l)) || n.devices.keys().any(|d| self.devices.contains(d))
    }

    fn add(&mut self, n: &Needs) {
        self.lanes.extend(n.lanes.iter().cloned());
        self.devices.extend(n.devices.keys().cloned());
    }
}

const S: u64 = 1000;

impl Sched {
    pub fn new(res: Resources) -> Self {
        Sched { res, items: BTreeMap::new(), next_id: 1, real: BTreeMap::new(), dirty: BTreeSet::new() }
    }

    /// Restart: take the stored non-terminal items back. Each gets `grant_ttl_s` of grace from `now`, so a
    /// live client can renew / wait in time and a dead one expires.
    pub fn recover(&mut self, items: Vec<Item>, max_id: u64, now: u64) {
        self.next_id = self.next_id.max(max_id + 1);
        for mut it in items {
            self.next_id = self.next_id.max(it.id + 1);
            if !it.state.is_terminal() {
                it.expires_ms = it.expires_ms.max(now + self.res.timing.grant_ttl_s * S);
                self.dirty.insert(it.id);
            }
            self.items.insert(it.id, it);
        }
    }

    fn device(&self, name: &str) -> Option<&Device> {
        self.res.devices.iter().find(|d| d.name == name)
    }

    fn validate(&self, n: &Needs) -> Result<(), SchedErr> {
        for (k, v) in &n.devices {
            let d = self.device(k).ok_or_else(|| err(422, "unknown_resource", format!("unknown device '{k}'")))?;
            if *v > d.total {
                return Err(err(422, "exceeds_total", format!("'{k}' needs {v} MiB, total is {}", d.total)));
            }
        }
        for l in &n.lanes {
            if !self.res.lanes.contains(l) {
                return Err(err(422, "unknown_resource", format!("unknown lane '{l}'")));
            }
        }
        Ok(())
    }

    fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn enqueue(&mut self, j: NewJob, now: u64) -> Result<Item, SchedErr> {
        if j.steps.is_empty() {
            return Err(err(400, "bad_request", "a job needs at least one step"));
        }
        if j.name.trim().is_empty() {
            return Err(err(400, "bad_request", "name is empty"));
        }
        for s in &j.steps {
            self.validate(s)?;
        }
        let id = self.new_id();
        let it = Item {
            id,
            kind: Kind::Job,
            name: j.name,
            holder: j.holder,
            priority: j.priority,
            pos: id,
            steps: j.steps,
            step: 0,
            state: State::Queued,
            ttl_s: j.ttl_s.unwrap_or(self.res.timing.job_ttl_s).max(1),
            hook: None,
            hook_fired_ms: None,
            hook_error: None,
            reason: None,
            created_ms: now,
            updated_ms: now,
            granted_ms: None,
            started_ms: None,
            expires_ms: now + self.res.timing.idle_ttl_s * S,
            meta: j.meta,
        };
        self.items.insert(id, it.clone());
        self.dirty.insert(id);
        Ok(it)
    }

    pub fn acquire(&mut self, l: NewLease, now: u64) -> Result<Item, SchedErr> {
        if l.holder.trim().is_empty() {
            return Err(err(400, "bad_request", "holder is empty"));
        }
        self.validate(&l.needs)?;
        let id = self.new_id();
        let it = Item {
            id,
            kind: Kind::Lease,
            name: l.holder.clone(),
            holder: Some(l.holder),
            priority: l.priority,
            pos: id,
            steps: vec![l.needs],
            step: 0,
            state: State::Queued,
            ttl_s: l.ttl_s.unwrap_or(self.res.timing.lease_ttl_s).max(1),
            hook: l.hook,
            hook_fired_ms: None,
            hook_error: None,
            reason: None,
            created_ms: now,
            updated_ms: now,
            granted_ms: None,
            started_ms: None,
            expires_ms: now + self.res.timing.idle_ttl_s * S,
            meta: l.meta,
        };
        self.items.insert(id, it.clone());
        self.dirty.insert(id);
        Ok(it)
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.get(&id)
    }

    fn get_mut(&mut self, id: u64) -> Result<&mut Item, SchedErr> {
        self.items.get_mut(&id).ok_or_else(|| err(404, "not_found", format!("no item {id}")))
    }

    /// Set the latest real readings (device name → reading). Devices missing from the map have no reading.
    pub fn set_reality(&mut self, real: BTreeMap<String, Real>) {
        self.real = real;
    }

    pub fn reality(&self) -> &BTreeMap<String, Real> {
        &self.real
    }

    fn holding(it: &Item) -> bool {
        matches!(it.state, State::Granted | State::Running)
    }

    /// Claimed MiB per device and the holder of each lane.
    pub fn claims(&self) -> (BTreeMap<String, u64>, BTreeMap<String, u64>) {
        let (mut dev, mut lanes) = (BTreeMap::new(), BTreeMap::new());
        for it in self.items.values().filter(|i| Self::holding(i)) {
            if let Some(n) = it.current() {
                for (k, v) in &n.devices {
                    *dev.entry(k.clone()).or_insert(0) += *v;
                }
                for l in &n.lanes {
                    lanes.insert(l.clone(), it.id);
                }
            }
        }
        (dev, lanes)
    }

    /// Available MiB on a device: the ledger, capped by the real free amount minus the margin.
    pub fn available(&self, d: &Device, claimed: u64) -> u64 {
        let ledger = d.total.saturating_sub(claimed);
        match self.real.get(&d.name) {
            Some(r) => ledger.min(r.free.saturating_sub(d.margin)),
            None => ledger,
        }
    }

    /// `None` = the needs fit now.
    pub fn blockers(&self, n: &Needs) -> Option<Blockers> {
        let (claimed, lanes) = self.claims();
        let mut b = Blockers::default();
        for (k, v) in &n.devices {
            let Some(d) = self.device(k) else { continue };
            let c = claimed.get(k).copied().unwrap_or(0);
            if d.total.saturating_sub(c) < *v {
                b.devices.push(k.clone());
            } else if self.available(d, c) < *v {
                b.real.push(k.clone());
            }
        }
        for l in &n.lanes {
            if lanes.contains_key(l) {
                b.lanes.push(l.clone());
            }
        }
        if b == Blockers::default() { None } else { Some(b) }
    }

    /// Queued ids in queue order.
    pub fn queue_order(&self) -> Vec<u64> {
        let mut q: Vec<&Item> = self.items.values().filter(|i| i.state == State::Queued).collect();
        q.sort_by_key(|i| (-i.priority, i.pos));
        q.into_iter().map(|i| i.id).collect()
    }

    pub fn head(&self) -> Option<u64> {
        self.queue_order().first().copied()
    }

    /// Non-terminal items: holders first (by grant time), then the queue in order.
    pub fn active(&self) -> Vec<Item> {
        let mut held: Vec<Item> = self.items.values().filter(|i| Self::holding(i)).cloned().collect();
        held.sort_by_key(|i| (i.granted_ms, i.id));
        held.extend(self.queue_order().into_iter().map(|id| self.items[&id].clone()));
        held
    }

    /// One scheduling round: expire, admit in per-resource order, request release hooks for the front items.
    pub fn tick(&mut self, now: u64) -> Vec<HookCall> {
        self.expire(now);
        self.admit(now);
        self.hooks(now)
    }

    fn finish(it: &mut Item, state: State, reason: &str, now: u64) {
        it.state = state;
        it.reason = Some(reason.to_string());
        it.updated_ms = now;
    }

    fn expire(&mut self, now: u64) {
        for it in self.items.values_mut() {
            if it.state.is_terminal() || it.expires_ms > now {
                continue;
            }
            let reason = match (it.kind, it.state) {
                (_, State::Queued) => "idle",
                (_, State::Granted) => "grant not picked up",
                (Kind::Lease, _) => "expired",
                _ => "ttl",
            };
            Self::finish(it, State::Failed, reason, now);
            self.dirty.insert(it.id);
        }
    }

    /// Walk the queue in order: grant each item that fits and needs nothing an earlier waiting item needs;
    /// every item that stays reserves its needs for the rest of the walk.
    fn admit(&mut self, now: u64) {
        let mut reserved = Reserved::default();
        for id in self.queue_order() {
            if let Some(n) = self.items[&id].current()
                && (reserved.touches(n) || self.blockers(n).is_some())
            {
                reserved.add(n);
                continue;
            }
            let t = self.res.timing.grant_ttl_s;
            let it = self.items.get_mut(&id).unwrap();
            it.granted_ms = Some(now);
            it.started_ms.get_or_insert(now);
            it.updated_ms = now;
            match it.kind {
                Kind::Job => {
                    it.state = State::Granted;
                    it.expires_ms = now + t * S;
                }
                Kind::Lease => {
                    it.state = State::Running;
                    it.expires_ms = now + it.ttl_s * S;
                }
            }
            self.dirty.insert(id);
        }
    }

    /// Release hooks for the front items: queued items that wait on nothing an earlier waiting item needs
    /// (the same walk as `admit`, which ran just before, so every such item is blocked). Each lease is asked
    /// at most once per round, however many front items it blocks.
    fn hooks(&mut self, now: u64) -> Vec<HookCall> {
        let mut reserved = Reserved::default();
        let mut front: Vec<Blockers> = Vec::new();
        for id in self.queue_order() {
            let Some(need) = self.items[&id].current() else { continue };
            if reserved.touches(need) {
                reserved.add(need);
                continue;
            }
            let Some(b) = self.blockers(need) else { continue };
            reserved.add(need);
            // A release only helps when it can admit the item: one that also waits for what a hook-less holder
            // (a running job) holds would gain nothing but cost the lease holder its warm state (ADR 0038 §7).
            if (b.devices.is_empty() && b.lanes.is_empty()) || !self.fits_without_hooked(need) {
                continue;
            }
            front.push(b);
        }
        if front.is_empty() {
            return vec![];
        }
        let retry = self.res.timing.hook_retry_s * S;
        let mut out = Vec::new();
        for it in self.items.values_mut() {
            if it.kind != Kind::Lease || it.state != State::Running {
                continue;
            }
            let Some(hook) = it.hook.clone() else { continue };
            let Some(n) = it.steps.first() else { continue };
            let holds = front.iter().any(|b| b.devices.iter().any(|d| n.devices.get(d).copied().unwrap_or(0) > 0) || b.lanes.iter().any(|l| n.lanes.contains(l)));
            if !holds {
                continue;
            }
            let due = match it.hook_fired_ms {
                None => true,
                Some(t) => it.hook_error.is_some() && now >= t + retry,
            };
            if due {
                it.hook_fired_ms = Some(now);
                it.hook_error = None;
                it.updated_ms = now;
                self.dirty.insert(it.id);
                out.push(HookCall { lease: it.id, hook });
            }
        }
        out
    }

    /// Would `n` fit in the ledger if every running lease with a release hook let go?
    fn fits_without_hooked(&self, n: &Needs) -> bool {
        let (mut dev, mut lanes) = (BTreeMap::<&str, u64>::new(), BTreeSet::<&str>::new());
        for it in self.items.values().filter(|i| Self::holding(i) && !(i.kind == Kind::Lease && i.hook.is_some())) {
            if let Some(c) = it.current() {
                for (k, v) in &c.devices {
                    *dev.entry(k.as_str()).or_insert(0) += *v;
                }
                lanes.extend(c.lanes.iter().map(String::as_str));
            }
        }
        n.lanes.iter().all(|l| !lanes.contains(l.as_str()))
            && n.devices.iter().all(|(k, v)| self.device(k).is_none_or(|d| d.total.saturating_sub(dev.get(k.as_str()).copied().unwrap_or(0)) >= *v))
    }

    /// Outcome of a hook call. 2xx + `drop_on_ok` drops the lease; an error is recorded and retried later.
    pub fn hook_result(&mut self, id: u64, res: Result<(), String>, now: u64) {
        let Some(it) = self.items.get_mut(&id) else { return };
        if it.state != State::Running {
            return;
        }
        match res {
            Ok(()) => {
                if it.hook.as_ref().is_some_and(|h| h.drop_on_ok) {
                    Self::finish(it, State::Done, "released by hook", now);
                }
            }
            Err(e) => {
                it.hook_error = Some(e);
                it.updated_ms = now;
            }
        }
        self.dirty.insert(id);
    }

    fn grant_of(it: &Item) -> Grant {
        Grant { id: it.id, step: it.step, steps: it.steps.len(), needs: it.current().cloned().unwrap_or_default(), expires_ms: it.expires_ms }
    }

    /// The client's wait: picks a grant up (`granted → running`), repeats it on a running step, renews a
    /// queued item, and reports nothing for a terminal one.
    pub fn take(&mut self, id: u64, now: u64) -> Result<(Item, Option<Grant>), SchedErr> {
        let idle = self.res.timing.idle_ttl_s;
        let it = self.get_mut(id)?;
        let grant = match it.state {
            State::Granted => {
                it.state = State::Running;
                it.expires_ms = now + it.ttl_s * S;
                it.updated_ms = now;
                Some(Self::grant_of(it))
            }
            State::Running => Some(Self::grant_of(it)),
            State::Queued => {
                it.expires_ms = now + idle * S;
                None
            }
            _ => None,
        };
        let out = (it.clone(), grant);
        self.dirty.insert(id);
        Ok(out)
    }

    /// Heartbeat.
    pub fn renew(&mut self, id: u64, now: u64) -> Result<Item, SchedErr> {
        let idle = self.res.timing.idle_ttl_s;
        let it = self.get_mut(id)?;
        match it.state {
            State::Queued => it.expires_ms = now + idle * S,
            State::Running => it.expires_ms = now + it.ttl_s * S,
            State::Granted => {}
            s => return Err(err(409, "wrong_state", format!("item {id} is {}", s.as_str()))),
        }
        let out = it.clone();
        self.dirty.insert(id);
        Ok(out)
    }

    pub fn step_done(&mut self, id: u64, ok: bool, error: Option<String>, now: u64) -> Result<Item, SchedErr> {
        let idle = self.res.timing.idle_ttl_s;
        let it = self.get_mut(id)?;
        if it.kind != Kind::Job {
            return Err(err(409, "wrong_kind", format!("item {id} is a lease")));
        }
        if it.state != State::Running {
            return Err(err(409, "wrong_state", format!("step-done needs a running step; item {id} is {}", it.state.as_str())));
        }
        if !ok {
            let r = error.unwrap_or_else(|| "step failed".into());
            Self::finish(it, State::Failed, &r, now);
        } else if it.step + 1 >= it.steps.len() {
            it.step = it.steps.len() - 1;
            Self::finish(it, State::Done, "done", now);
        } else {
            it.step += 1;
            it.state = State::Queued;
            it.granted_ms = None;
            it.updated_ms = now;
            it.expires_ms = now + idle * S;
        }
        let out = it.clone();
        self.dirty.insert(id);
        Ok(out)
    }

    pub fn cancel(&mut self, id: u64, now: u64) -> Result<Item, SchedErr> {
        let it = self.get_mut(id)?;
        if it.state.is_terminal() {
            return Err(err(409, "wrong_state", format!("item {id} is already {}", it.state.as_str())));
        }
        Self::finish(it, State::Cancelled, "cancelled", now);
        let out = it.clone();
        self.dirty.insert(id);
        Ok(out)
    }

    pub fn release(&mut self, id: u64, now: u64) -> Result<Item, SchedErr> {
        let it = self.get_mut(id)?;
        if it.kind != Kind::Lease {
            return Err(err(409, "wrong_kind", format!("item {id} is a job")));
        }
        if it.state.is_terminal() {
            return Err(err(409, "wrong_state", format!("lease {id} is already {}", it.state.as_str())));
        }
        Self::finish(it, State::Done, "released", now);
        let out = it.clone();
        self.dirty.insert(id);
        Ok(out)
    }

    /// Move a queued item one place (up/down) or to the end (top/bottom) by swapping order keys.
    pub fn move_item(&mut self, id: u64, dir: &str, now: u64) -> Result<Item, SchedErr> {
        let state = self.get_mut(id)?.state;
        if state != State::Queued {
            return Err(err(409, "wrong_state", format!("only queued items move; item {id} is {}", state.as_str())));
        }
        let (step, times): (i64, usize) = match dir {
            "up" => (-1, 1),
            "down" => (1, 1),
            "top" => (-1, usize::MAX),
            "bottom" => (1, usize::MAX),
            _ => return Err(err(400, "bad_request", format!("dir must be up|down|top|bottom, got '{dir}'"))),
        };
        for _ in 0..times {
            let ord = self.queue_order();
            let i = ord.iter().position(|x| *x == id).unwrap() as i64;
            let j = i + step;
            if j < 0 || j >= ord.len() as i64 {
                break;
            }
            let other = ord[j as usize];
            let (pa, qa) = (self.items[&id].priority, self.items[&id].pos);
            let (pb, qb) = (self.items[&other].priority, self.items[&other].pos);
            for (x, p, q) in [(id, pb, qb), (other, pa, qa)] {
                let it = self.items.get_mut(&x).unwrap();
                it.priority = p;
                it.pos = q;
                it.updated_ms = now;
                self.dirty.insert(x);
            }
        }
        Ok(self.items[&id].clone())
    }

    /// Items changed since the last call (for the store).
    pub fn take_dirty(&mut self) -> Vec<Item> {
        let ids = std::mem::take(&mut self.dirty);
        ids.into_iter().filter_map(|id| self.items.get(&id).cloned()).collect()
    }

    /// Drop finished items older than `keep_ms` from memory (they stay in the store).
    pub fn prune(&mut self, now: u64, keep_ms: u64) {
        let dirty = &self.dirty;
        self.items.retain(|id, it| !(it.state.is_terminal() && it.updated_ms + keep_ms < now && !dirty.contains(id)));
    }

    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for it in self.items.values() {
            match (it.kind, it.state) {
                (Kind::Lease, State::Running) => c.leases += 1,
                (_, State::Queued) => c.queued += 1,
                (_, State::Granted) => c.granted += 1,
                (_, State::Running) => c.running += 1,
                _ => {}
            }
        }
        c
    }

    pub fn device_status(&self) -> Vec<DeviceStatus> {
        let (claimed, _) = self.claims();
        self.res
            .devices
            .iter()
            .map(|d| {
                let c = claimed.get(&d.name).copied().unwrap_or(0);
                let r = self.real.get(&d.name);
                DeviceStatus {
                    name: d.name.clone(),
                    kind: d.kind.as_str().into(),
                    index: match d.kind {
                        DevKind::Gpu { index } => Some(index),
                        _ => None,
                    },
                    label: d.label.clone(),
                    total_mib: d.total,
                    claimed_mib: c,
                    real_total_mib: r.map(|r| r.total),
                    real_used_mib: r.map(|r| r.used),
                    real_free_mib: r.map(|r| r.free),
                    margin_mib: d.margin,
                    available_mib: self.available(d, c),
                }
            })
            .collect()
    }

    pub fn lane_status(&self) -> Vec<LaneStatus> {
        let (_, held) = self.claims();
        self.res.lanes.iter().map(|l| LaneStatus { name: l.clone(), held_by: held.get(l).copied() }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_000_000;

    fn res() -> Resources {
        Resources {
            devices: vec![
                Device { name: "gpu0".into(), kind: DevKind::Gpu { index: 0 }, label: None, total: 16000, margin: 500 },
                Device { name: "gpu1".into(), kind: DevKind::Gpu { index: 1 }, label: None, total: 24000, margin: 500 },
                Device { name: "ram".into(), kind: DevKind::Ram, label: None, total: 64000, margin: 4000 },
            ],
            lanes: vec!["lane-a".into(), "lane-b".into(), "llm".into(), "llm.fast".into(), "gpu".into()],
            timing: Timing::default(),
        }
    }

    fn needs(spec: &str) -> Needs {
        Needs::parse(spec).unwrap()
    }

    fn job(s: &mut Sched, name: &str, steps: &[&str]) -> u64 {
        s.enqueue(NewJob { name: name.into(), steps: steps.iter().map(|x| needs(x)).collect(), ..Default::default() }, T0).unwrap().id
    }

    fn state(s: &Sched, id: u64) -> State {
        s.get(id).unwrap().state
    }

    #[test]
    fn two_jobs_race_for_gpu0() {
        let mut s = Sched::new(res());
        let a = job(&mut s, "a", &["gpu0=12000"]);
        let b = job(&mut s, "b", &["gpu0=12000"]);
        assert!(s.tick(T0).is_empty());
        assert_eq!((state(&s, a), state(&s, b)), (State::Granted, State::Queued));
        let (_, g) = s.take(a, T0 + 1).unwrap();
        assert_eq!(g.unwrap().needs, needs("gpu0=12000"));
        assert_eq!(state(&s, a), State::Running);
        // b waits; a third small job behind b does not overtake (strict order)
        let c = job(&mut s, "c", &["gpu0=1000"]);
        s.tick(T0 + 2);
        assert_eq!((state(&s, b), state(&s, c)), (State::Queued, State::Queued));
        s.step_done(a, true, None, T0 + 3).unwrap();
        assert_eq!(state(&s, a), State::Done);
        s.tick(T0 + 4);
        assert_eq!((state(&s, b), state(&s, c)), (State::Granted, State::Granted));
    }

    #[test]
    fn lease_blocks_head_until_its_hook_fires() {
        let mut s = Sched::new(res());
        let hook = Hook { url: "http://127.0.0.1:1/unload".into(), method: "POST".into(), body: None, drop_on_ok: false };
        let l = s.acquire(NewLease { holder: "server-x".into(), needs: needs("gpu0=10000,lane=lane-a"), hook: Some(hook.clone()), ..Default::default() }, T0).unwrap().id;
        assert!(s.tick(T0).is_empty());
        assert_eq!(state(&s, l), State::Running);
        let j = job(&mut s, "j", &["gpu0=10000"]);
        let calls = s.tick(T0 + 1);
        assert_eq!(calls, vec![HookCall { lease: l, hook }]);
        assert_eq!(state(&s, j), State::Queued);
        // fired once, not again on the next tick
        assert!(s.tick(T0 + 2).is_empty());
        // hook answered 2xx but drop_on_ok is off: the lease holds until its holder releases it
        s.hook_result(l, Ok(()), T0 + 3);
        s.tick(T0 + 3);
        assert_eq!(state(&s, j), State::Queued);
        s.release(l, T0 + 4).unwrap();
        s.tick(T0 + 4);
        assert_eq!(state(&s, j), State::Granted);
    }

    #[test]
    fn hook_with_drop_on_ok_and_retry_after_error() {
        let mut t = res().timing;
        t.hook_retry_s = 10;
        let mut s = Sched::new(Resources { timing: t, ..res() });
        let hook = Hook { url: "http://x/".into(), method: "POST".into(), body: None, drop_on_ok: true };
        let l = s.acquire(NewLease { holder: "h".into(), needs: needs("lane=lane-b"), hook: Some(hook), ..Default::default() }, T0).unwrap().id;
        s.tick(T0);
        let j = job(&mut s, "j", &["lane=lane-b"]);
        assert_eq!(s.tick(T0 + 1).len(), 1);
        s.hook_result(l, Err("connection refused".into()), T0 + 2);
        assert!(s.tick(T0 + 5_000).is_empty(), "retry waits hook_retry_s");
        assert_eq!(s.tick(T0 + 12_000).len(), 1, "retried");
        s.hook_result(l, Ok(()), T0 + 12_100);
        assert_eq!(state(&s, l), State::Done);
        s.tick(T0 + 12_200);
        assert_eq!(state(&s, j), State::Granted);
    }

    #[test]
    fn hook_waits_while_a_job_holds_another_lane_of_the_head() {
        let mut s = Sched::new(res());
        let hook = Hook { url: "http://x/unload".into(), method: "POST".into(), body: None, drop_on_ok: true };
        let l = s.acquire(NewLease { holder: "engine".into(), needs: needs("lane=lane-a"), hook: Some(hook.clone()), ..Default::default() }, T0).unwrap().id;
        let session = job(&mut s, "session", &["lane=lane-b"]);
        s.tick(T0);
        s.take(session, T0).unwrap();
        let lab = job(&mut s, "lab", &["lane=lane-a,lane=lane-b"]);
        assert!(s.tick(T0 + 1).is_empty(), "the lease keeps its engine while the session holds lane-b");
        s.step_done(session, true, None, T0 + 2).unwrap();
        assert_eq!(s.tick(T0 + 3), vec![HookCall { lease: l, hook }], "now the release admits the head");
        s.hook_result(l, Ok(()), T0 + 4);
        s.tick(T0 + 4);
        assert_eq!(state(&s, lab), State::Granted);
    }

    #[test]
    fn meta_rides_on_the_item_and_old_bodies_still_parse() {
        let mut s = Sched::new(res());
        let meta = serde_json::json!({"session": "s1", "origin": "chat", "pid": 42});
        let it = s.enqueue(NewJob { name: "turn".into(), steps: vec![needs("lane=lane-a")], meta: Some(meta.clone()), ..Default::default() }, T0).unwrap();
        assert_eq!(it.meta.as_ref(), Some(&meta));
        let wire = serde_json::to_value(&it).unwrap();
        assert_eq!(wire["meta"], meta);
        let back: Item = serde_json::from_value(wire).unwrap();
        assert_eq!(back.meta, Some(meta));
        // a client from before `meta`: no field in the job body, none in the stored item JSON
        let old: NewJob = serde_json::from_str(r#"{"name":"x","steps":[{"lanes":["lane-a"]}]}"#).unwrap();
        assert!(old.meta.is_none());
        let plain = s.enqueue(old, T0).unwrap();
        let wire = serde_json::to_value(&plain).unwrap();
        assert!(wire.get("meta").is_none(), "absent meta is not serialized");
        assert_eq!(serde_json::from_value::<Item>(wire).unwrap().meta, None, "an item stored before `meta` loads");
    }

    #[test]
    fn a_lease_carries_meta_and_an_old_lease_body_still_parses() {
        let mut s = Sched::new(res());
        let meta = serde_json::json!({"origin": "llm", "title": "local LLM loaded"});
        let l = s.acquire(NewLease { holder: "model".into(), needs: needs("lane=lane-a"), meta: Some(meta.clone()), ..Default::default() }, T0).unwrap();
        assert_eq!(l.meta, Some(meta.clone()));
        assert_eq!(serde_json::to_value(&l).unwrap()["meta"], meta);
        let old: NewLease = serde_json::from_str(r#"{"holder":"h","needs":{"lanes":["lane-b"]}}"#).unwrap();
        assert!(s.acquire(old, T0).unwrap().meta.is_none());
    }

    #[test]
    fn lease_expires_without_renew() {
        let mut s = Sched::new(res());
        let l = s.acquire(NewLease { holder: "h".into(), needs: needs("gpu1=20000"), ttl_s: Some(60), ..Default::default() }, T0).unwrap().id;
        s.tick(T0);
        let j = job(&mut s, "j", &["gpu1=20000"]);
        s.tick(T0 + 1);
        assert_eq!(state(&s, j), State::Queued);
        s.renew(l, T0 + 50_000).unwrap(); // now expires at T0+110s
        s.renew(j, T0 + 50_000).unwrap();
        s.tick(T0 + 100_000);
        assert_eq!(state(&s, l), State::Running);
        s.renew(j, T0 + 100_000).unwrap();
        s.tick(T0 + 111_000);
        assert_eq!(state(&s, l), State::Failed);
        assert_eq!(s.get(l).unwrap().reason.as_deref(), Some("expired"));
        assert_eq!(state(&s, j), State::Granted);
    }

    #[test]
    fn multi_step_job_releases_gpu0_between_steps() {
        let mut s = Sched::new(res());
        let a = job(&mut s, "a", &["gpu0=12000,ram=8000", "gpu1=20000"]);
        let b = job(&mut s, "b", &["gpu0=12000"]);
        s.tick(T0);
        s.take(a, T0).unwrap();
        assert_eq!(state(&s, b), State::Queued);
        let it = s.step_done(a, true, None, T0 + 1).unwrap();
        assert_eq!((it.state, it.step), (State::Queued, 1));
        s.tick(T0 + 2);
        // a keeps its place (head) and gets step 2 on gpu1; gpu0 is free again, so b runs alongside
        assert_eq!((state(&s, a), state(&s, b)), (State::Granted, State::Granted));
        let (_, g) = s.take(a, T0 + 3).unwrap();
        assert_eq!(g.unwrap().step, 1);
        let ds = s.device_status();
        assert_eq!(ds.iter().find(|d| d.name == "gpu0").unwrap().claimed_mib, 12000);
        assert_eq!(ds.iter().find(|d| d.name == "ram").unwrap().claimed_mib, 0);
        s.step_done(a, true, None, T0 + 4).unwrap();
        assert_eq!(state(&s, a), State::Done);
    }

    #[test]
    fn started_ms_is_the_first_grant_and_survives_later_steps() {
        let mut s = Sched::new(res());
        let blocker = job(&mut s, "blocker", &["gpu0=12000"]);
        let a = job(&mut s, "a", &["gpu0=12000", "gpu0=12000"]);
        s.tick(T0);
        s.take(blocker, T0).unwrap();
        assert_eq!(s.get(a).unwrap().started_ms, None, "queued, never granted");
        s.step_done(blocker, true, None, T0 + 10).unwrap();
        s.tick(T0 + 10);
        assert_eq!(s.get(a).unwrap().started_ms, Some(T0 + 10));
        s.take(a, T0 + 11).unwrap();
        let it = s.step_done(a, true, None, T0 + 20).unwrap();
        assert_eq!((it.state, it.granted_ms, it.started_ms), (State::Queued, None, Some(T0 + 10)), "back in the queue between steps");
        s.tick(T0 + 30);
        let it = s.get(a).unwrap();
        assert_eq!((it.state, it.granted_ms, it.started_ms), (State::Granted, Some(T0 + 30), Some(T0 + 10)));
    }

    #[test]
    fn reality_check_holds_grant_when_real_vram_is_short() {
        let mut s = Sched::new(res());
        // untracked process: 12000 of 16000 used, nothing claimed
        s.set_reality(BTreeMap::from([("gpu0".to_string(), Real { total: 16000, used: 12000, free: 4000 })]));
        let j = job(&mut s, "j", &["gpu0=8000"]);
        assert!(s.tick(T0).is_empty(), "no hook: the ledger is fine, only reality is short");
        assert_eq!(state(&s, j), State::Queued);
        assert_eq!(s.blockers(&needs("gpu0=8000")).unwrap().real, vec!["gpu0".to_string()]);
        s.set_reality(BTreeMap::from([("gpu0".to_string(), Real { total: 16000, used: 2000, free: 14000 })]));
        s.tick(T0 + 1);
        assert_eq!(state(&s, j), State::Granted);
    }

    #[test]
    fn restart_recovery_expires_granted_rows_of_a_dead_client() {
        let mut s = Sched::new(res());
        let dead = job(&mut s, "dead", &["gpu0=12000"]);
        let live = job(&mut s, "live", &["gpu1=1000"]);
        let next = job(&mut s, "next", &["gpu0=12000"]);
        s.tick(T0);
        s.take(live, T0).unwrap();
        let stored = s.take_dirty();
        // daemon restarts 10 min later
        let now = T0 + 600_000;
        let mut s2 = Sched::new(res());
        s2.recover(stored, next, now);
        assert_eq!(state(&s2, dead), State::Granted, "grace period after restart");
        s2.tick(now + 1);
        s2.renew(live, now + 30_000).unwrap(); // the live client heartbeats
        s2.renew(next, now + 30_000).unwrap();
        s2.tick(now + 61_000);
        assert_eq!(state(&s2, dead), State::Failed);
        assert_eq!(s2.get(dead).unwrap().reason.as_deref(), Some("grant not picked up"));
        assert_eq!(state(&s2, live), State::Running);
        assert_eq!(state(&s2, next), State::Granted);
        let n = s2.enqueue(NewJob { name: "n".into(), steps: vec![needs("ram=1")], ..Default::default() }, now).unwrap();
        assert!(n.id > next, "ids continue after restart");
    }

    #[test]
    fn validation_and_move() {
        let mut s = Sched::new(res());
        assert_eq!(s.enqueue(NewJob { name: "x".into(), steps: vec![needs("gpu9=1")], ..Default::default() }, T0).unwrap_err().code, "unknown_resource");
        assert_eq!(s.enqueue(NewJob { name: "x".into(), steps: vec![needs("gpu0=99999")], ..Default::default() }, T0).unwrap_err().code, "exceeds_total");
        assert_eq!(s.enqueue(NewJob { name: "x".into(), steps: vec![needs("lane=nope")], ..Default::default() }, T0).unwrap_err().code, "unknown_resource");
        let a = job(&mut s, "a", &["lane=lane-a"]);
        s.tick(T0);
        let b = job(&mut s, "b", &["lane=lane-a"]);
        let c = job(&mut s, "c", &["lane=lane-a"]);
        assert_eq!(s.move_item(a, "up", T0).unwrap_err().code, "wrong_state");
        s.move_item(c, "top", T0).unwrap();
        assert_eq!(s.queue_order(), vec![c, b]);
        s.move_item(c, "down", T0).unwrap();
        assert_eq!(s.queue_order(), vec![b, c]);
        assert_eq!(s.step_done(b, true, None, T0).unwrap_err().code, "wrong_state");
        s.cancel(b, T0).unwrap();
        assert_eq!(s.queue_order(), vec![c]);
    }

    /// a running job holding `needs`, granted and picked up
    fn holder(s: &mut Sched, name: &str, needs: &str, now: u64) -> u64 {
        let id = job(s, name, &[needs]);
        s.tick(now);
        s.take(id, now).unwrap();
        assert_eq!(state(s, id), State::Running);
        id
    }

    #[test]
    fn disjoint_lanes_pass_a_blocked_head() {
        let mut s = Sched::new(res());
        holder(&mut s, "hold-fast", "lane=llm.fast", T0);
        let wait = job(&mut s, "wait-fast", &["lane=llm.fast"]);
        let pass = job(&mut s, "pass-heavy", &["lane=llm"]);
        assert_eq!(s.head(), Some(wait));
        assert!(s.tick(T0 + 1).is_empty());
        assert_eq!((state(&s, wait), state(&s, pass)), (State::Queued, State::Granted));
    }

    #[test]
    fn shared_lane_keeps_strict_order() {
        let mut s = Sched::new(res());
        let hold = holder(&mut s, "hold", "lane=llm", T0);
        let a = job(&mut s, "a", &["lane=llm"]);
        let b = job(&mut s, "b", &["lane=llm,lane=gpu"]);
        // c shares nothing with a, but gpu with b, which waits behind a: c waits behind b
        let c = job(&mut s, "c", &["lane=gpu"]);
        s.tick(T0 + 1);
        assert_eq!((state(&s, a), state(&s, b), state(&s, c)), (State::Queued, State::Queued, State::Queued));
        s.step_done(hold, true, None, T0 + 2).unwrap();
        s.tick(T0 + 3);
        assert_eq!((state(&s, a), state(&s, b), state(&s, c)), (State::Granted, State::Queued, State::Queued));
        s.take(a, T0 + 3).unwrap();
        s.step_done(a, true, None, T0 + 4).unwrap();
        s.tick(T0 + 5);
        assert_eq!((state(&s, b), state(&s, c)), (State::Granted, State::Queued));
    }

    #[test]
    fn multi_lane_waiter_reserves_its_lanes() {
        let mut s = Sched::new(res());
        let hold = holder(&mut s, "session", "lane=llm", T0);
        let night = job(&mut s, "night", &["lane=llm,lane=llm.fast"]);
        let fast = job(&mut s, "fast", &["lane=llm.fast"]);
        s.tick(T0 + 1);
        assert_eq!((state(&s, night), state(&s, fast)), (State::Queued, State::Queued), "llm.fast is free, but the night run needs it");
        s.step_done(hold, true, None, T0 + 2).unwrap();
        s.tick(T0 + 3);
        assert_eq!((state(&s, night), state(&s, fast)), (State::Granted, State::Queued));
        s.take(night, T0 + 3).unwrap();
        s.step_done(night, true, None, T0 + 4).unwrap();
        s.tick(T0 + 5);
        assert_eq!(state(&s, fast), State::Granted);
    }

    #[test]
    fn device_claims_reserve_like_lanes() {
        let mut s = Sched::new(res());
        let big = holder(&mut s, "big", "gpu1=20000", T0);
        let wait = job(&mut s, "wait", &["gpu1=20000"]);
        let small = job(&mut s, "small", &["gpu1=2000"]);
        let other = job(&mut s, "other", &["gpu0=1000"]);
        s.tick(T0 + 1);
        assert_eq!(s.blockers(&needs("gpu1=2000")), None, "small would fit on its own");
        assert_eq!((state(&s, wait), state(&s, small), state(&s, other)), (State::Queued, State::Queued, State::Granted));
        s.step_done(big, true, None, T0 + 2).unwrap();
        s.tick(T0 + 3);
        assert_eq!((state(&s, wait), state(&s, small)), (State::Granted, State::Granted), "both fit once nobody waits ahead");
    }

    #[test]
    fn hook_fires_for_the_first_waiter_of_a_lane() {
        let mut s = Sched::new(res());
        let hook = Hook { url: "http://x/unload".into(), method: "POST".into(), body: None, drop_on_ok: true };
        holder(&mut s, "hold-fast", "lane=llm.fast", T0);
        let l = s.acquire(NewLease { holder: "image-server".into(), needs: needs("lane=gpu,gpu0=10000"), hook: Some(hook.clone()), ..Default::default() }, T0).unwrap().id;
        s.tick(T0);
        assert_eq!(state(&s, l), State::Running);
        let head = job(&mut s, "wait-fast", &["lane=llm.fast"]);
        let lab = job(&mut s, "image-lab", &["lane=gpu,lane=llm"]);
        // a second front item blocked by the same lease (gpu0 only): the lease is still asked once
        let vram = job(&mut s, "vram", &["gpu0=10000"]);
        assert_eq!(s.tick(T0 + 1), vec![HookCall { lease: l, hook }], "the head waits on a job; the lab run is first for gpu + llm");
        assert!(s.tick(T0 + 2).is_empty(), "fired once");
        s.hook_result(l, Ok(()), T0 + 3);
        s.tick(T0 + 4);
        assert_eq!((state(&s, head), state(&s, lab), state(&s, vram)), (State::Queued, State::Granted, State::Granted));
    }
}
