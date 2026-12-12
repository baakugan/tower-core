//! Wire types of the queue API. Backward-compatible across kernel tags: fields may be added (with serde
//! defaults), never renamed or removed.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const DEFAULT_PORT: u16 = 8799;
pub const DEFAULT_URL: &str = "http://127.0.0.1:8799";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What one step needs: device amounts in MiB (top-level keys) plus exclusive lanes.
/// JSON: `{"gpu0": 12000, "ram": 8000, "lanes": ["img"]}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Needs {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<String>,
    #[serde(flatten)]
    pub devices: BTreeMap<String, u64>,
}

impl Needs {
    /// Parse the CLI form `gpu0=12000,ram=8000,lane=img,lane=net`.
    pub fn parse(spec: &str) -> Result<Needs, String> {
        let mut n = Needs::default();
        for kv in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (k, v) = kv.split_once('=').ok_or_else(|| format!("expected key=value, got '{kv}'"))?;
            let (k, v) = (k.trim(), v.trim());
            if k == "lane" || k == "lanes" {
                n.lanes.push(v.to_string());
            } else {
                let mib = v.parse::<u64>().map_err(|_| format!("'{k}' needs an integer MiB amount, got '{v}'"))?;
                n.devices.insert(k.to_string(), mib);
            }
        }
        Ok(n)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Job,
    Lease,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Queued,
    Granted,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl State {
    pub fn is_terminal(self) -> bool {
        matches!(self, State::Done | State::Failed | State::Cancelled)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Granted => "granted",
            State::Running => "running",
            State::Done => "done",
            State::Failed => "failed",
            State::Cancelled => "cancelled",
        }
    }
}

/// Release hook of a lease: the daemon calls it when a front item of the queue needs what the lease holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hook {
    pub url: String,
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    /// A 2xx answer drops the lease at once (the holder need not DELETE it).
    #[serde(default)]
    pub drop_on_ok: bool,
}

fn default_method() -> String {
    "POST".into()
}

/// A job or a lease — one id sequence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub kind: Kind,
    pub name: String,
    #[serde(default)]
    pub holder: Option<String>,
    #[serde(default)]
    pub priority: i64,
    pub pos: u64,
    pub steps: Vec<Needs>,
    #[serde(default)]
    pub step: usize,
    pub state: State,
    pub ttl_s: u64,
    #[serde(default)]
    pub hook: Option<Hook>,
    #[serde(default)]
    pub hook_fired_ms: Option<u64>,
    #[serde(default)]
    pub hook_error: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
    #[serde(default)]
    pub granted_ms: Option<u64>,
    /// First grant; never reset between steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_ms: Option<u64>,
    pub expires_ms: u64,
    /// Free-form labels of the item's owner, set on a job or a lease (ADR 0038: `{session, parent?, origin,
    /// harness, profile?, pid?, title?, …}`). The daemon stores and returns it, never reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl Item {
    /// The needs of the current step (a lease has exactly one).
    pub fn current(&self) -> Option<&Needs> {
        self.steps.get(self.step)
    }
}

/// Permission to run the current step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    pub id: u64,
    pub step: usize,
    pub steps: usize,
    pub needs: Needs,
    pub expires_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WaitResp {
    pub item: Item,
    pub grant: Option<Grant>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NewJob {
    pub name: String,
    #[serde(default)]
    pub holder: Option<String>,
    #[serde(default)]
    pub priority: i64,
    pub steps: Vec<Needs>,
    #[serde(default)]
    pub ttl_s: Option<u64>,
    /// Copied onto the item as `meta`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NewLease {
    pub holder: String,
    pub needs: Needs,
    #[serde(default)]
    pub ttl_s: Option<u64>,
    #[serde(default)]
    pub hook: Option<Hook>,
    #[serde(default)]
    pub priority: i64,
    /// Long-poll up to this many seconds for admission (max 60).
    #[serde(default)]
    pub wait_s: Option<u64>,
    /// Copied onto the item as `meta`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WaitReq {
    #[serde(default)]
    pub timeout_s: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepDone {
    #[serde(default = "yes")]
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MoveReq {
    /// up | down | top | bottom
    pub dir: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemList {
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrBody {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApiErr {
    pub error: ErrBody,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Counts {
    pub queued: usize,
    pub granted: usize,
    pub running: usize,
    pub leases: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub index: Option<u32>,
    #[serde(default)]
    pub label: Option<String>,
    pub total_mib: u64,
    pub claimed_mib: u64,
    #[serde(default)]
    pub real_total_mib: Option<u64>,
    #[serde(default)]
    pub real_used_mib: Option<u64>,
    #[serde(default)]
    pub real_free_mib: Option<u64>,
    pub margin_mib: u64,
    pub available_mib: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LaneStatus {
    pub name: String,
    pub held_by: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PollStatus {
    /// ok | absent | error | pending
    pub gpu: String,
    pub at_ms: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub uptime_s: u64,
    pub head: Option<u64>,
    pub counts: Counts,
    pub devices: Vec<DeviceStatus>,
    pub lanes: Vec<LaneStatus>,
    pub poll: PollStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Health {
    pub ok: bool,
    pub db: bool,
    pub gpu_poll: String,
    pub version: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_json_and_cli_forms_agree() {
        let n = Needs::parse("gpu0=12000, ram=8000,lane=img").unwrap();
        let j = serde_json::to_value(&n).unwrap();
        assert_eq!(j, serde_json::json!({"gpu0": 12000, "ram": 8000, "lanes": ["img"]}));
        let back: Needs = serde_json::from_value(j).unwrap();
        assert_eq!(back, n);
        assert!(Needs::parse("gpu0=lots").is_err());
    }
}
