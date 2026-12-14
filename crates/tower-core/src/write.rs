//! Writes: create / update / trash / restore with per-row version check. Every change is recorded
//! in `audit_log` under a batch; undo replays a batch backwards.

use crate::module::{Snapshot, write_hooks};
use crate::schema::{Entity, Field, Kind, registry};
use crate::{ensure_option, now};
use anyhow::{Result, anyhow, bail};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

#[derive(Debug)]
pub struct Conflict {
    pub entity: String,
    pub id: i64,
    pub expected: i64,
    pub actual: i64,
}
impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "conflict: {} #{} changed meanwhile (you had v{}, now v{})", self.entity, self.id, self.expected, self.actual)
    }
}
impl std::error::Error for Conflict {}

pub fn new_batch(tx: &Connection, actor: &str, label: &str) -> Result<i64> {
    tx.execute("INSERT INTO batches (actor, ts, label) VALUES (?,?,?)", params![actor, now(), label])?;
    Ok(tx.last_insert_rowid())
}

fn audit(tx: &Connection, batch: i64, actor: &str, entity: &str, id: i64, action: &str, field: Option<&str>, old: &Value, new: &Value) -> Result<()> {
    tx.execute(
        "INSERT INTO audit_log (batch_id, ts, actor, entity, row_id, action, field, old, new) VALUES (?,?,?,?,?,?,?,?,?)",
        params![batch, now(), actor, entity, id, action, field, old.to_string(), new.to_string()],
    )?;
    Ok(())
}

/// For composite actions (e.g. a domain's sale) that write rows outside `create_in`/`update_in`.
#[allow(clippy::too_many_arguments)]
pub fn audit_pub(tx: &Connection, batch: i64, actor: &str, entity: &str, id: i64, action: &str, field: Option<&str>, old: &Value, new: &Value) -> Result<()> {
    audit(tx, batch, actor, entity, id, action, field, old, new)
}

fn entity(key: &str) -> Result<&'static Entity> {
    registry().get(key).ok_or_else(|| anyhow!("unknown entity {key}"))
}

fn rel_ids(tx: &Connection, f: &Field, id: i64, table: &str) -> Result<Vec<i64>> {
    let r = f.rel.as_ref().unwrap();
    let sql = format!("SELECT x FROM (SELECT ({}) AS x FROM {table} t WHERE t.id = ?)", "NULL");
    let _ = sql;
    if let Some((jt, me, other)) = r.join {
        let mut st = tx.prepare_cached(&format!("SELECT {other} FROM {jt} WHERE {me} = ? ORDER BY rowid"))?;
        let v = st.query_map([id], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    } else if let Some(col) = r.fk_col {
        let v: Option<i64> = tx.query_row(&format!("SELECT {col} FROM {table} WHERE id = ?"), [id], |r| r.get(0))?;
        Ok(v.into_iter().collect())
    } else {
        bail!("relation {} is read-only", f.key)
    }
}

fn read_cell(tx: &Connection, e: &Entity, f: &Field, id: i64) -> Result<Value> {
    if f.kind == Kind::Relation {
        return Ok(json!(rel_ids(tx, f, id, e.table)?));
    }
    let col = f.col.ok_or_else(|| anyhow!("field {} is read-only", f.key))?;
    let v: SqlValue = tx.query_row(&format!("SELECT {col} FROM {} WHERE id = ?", e.table), [id], |r| r.get(0))?;
    Ok(crate::query::sql_to_json(Some(f), v))
}

/// Normalise an incoming value for a field and write it. Returns the stored value.
fn write_cell(tx: &Connection, e: &Entity, f: &Field, id: i64, v: &Value) -> Result<Value> {
    if !f.editable {
        bail!("field {} is read-only", f.key);
    }
    if f.kind == Kind::Relation {
        let r = f.rel.as_ref().unwrap();
        let ids: Vec<i64> = match v {
            Value::Null => vec![],
            Value::Array(a) => a.iter().filter_map(|x| x.as_i64().or_else(|| x.get("id").and_then(|i| i.as_i64()))).collect(),
            x => x.as_i64().into_iter().collect(),
        };
        let target = entity(r.target)?;
        for i in &ids {
            let ok: bool = tx.query_row(&format!("SELECT COUNT(*) > 0 FROM {} WHERE id = ?", target.table), [i], |r| r.get(0))?;
            if !ok {
                bail!("{} #{i} does not exist", target.singular);
            }
        }
        if let Some((jt, me, other)) = r.join {
            tx.execute(&format!("DELETE FROM {jt} WHERE {me} = ?"), [id])?;
            for i in &ids {
                tx.execute(&format!("INSERT OR IGNORE INTO {jt} ({me}, {other}) VALUES (?, ?)"), [id, *i])?;
            }
        } else if let Some(col) = r.fk_col {
            if ids.len() > 1 {
                bail!("{} takes one value", f.label);
            }
            if r.target == e.key && ids.first() == Some(&id) {
                bail!("a {} cannot be its own {}", e.singular, f.label);
            }
            tx.execute(&format!("UPDATE {} SET {col} = ? WHERE id = ?", e.table), params![ids.first(), id])?;
        }
        return Ok(json!(ids));
    }
    let col = f.col.unwrap();
    let (sql_v, stored): (SqlValue, Value) = match f.kind {
        Kind::Number | Kind::Money => match v {
            Value::Null => (SqlValue::Null, Value::Null),
            Value::String(s) if s.trim().is_empty() => (SqlValue::Null, Value::Null),
            Value::String(s) => {
                let n: f64 = s.trim().replace('€', "").replace(' ', "").replace(',', ".").parse().map_err(|_| anyhow!("'{s}' is not a number"))?;
                (SqlValue::Real(n), json!(n))
            }
            Value::Number(n) => (SqlValue::Real(n.as_f64().unwrap()), v.clone()),
            _ => bail!("{} expects a number", f.label),
        },
        Kind::Checkbox => {
            let b = v.as_bool().unwrap_or(false);
            (SqlValue::Integer(b as i64), json!(b))
        }
        Kind::Multi => {
            let list: Vec<String> = match v {
                Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect(),
                Value::String(s) if !s.trim().is_empty() => vec![s.trim().to_string()],
                _ => vec![],
            };
            for o in &list {
                ensure_option(tx, e.key, f.key, o)?;
            }
            let j = json!(list);
            (SqlValue::Text(j.to_string()), j)
        }
        Kind::Select | Kind::Status => match v.as_str().map(str::trim) {
            Some(s) if !s.is_empty() => {
                if f.kind == Kind::Select {
                    ensure_option(tx, e.key, f.key, s)?;
                } else {
                    let ok: bool = tx.query_row(
                        "SELECT COUNT(*) > 0 FROM prop_options WHERE entity = ? AND field = ? AND name = ?",
                        params![e.key, f.key, s],
                        |r| r.get(0),
                    )?;
                    if !ok {
                        bail!("'{s}' is not a {} option", f.label);
                    }
                }
                (SqlValue::Text(s.into()), json!(s))
            }
            _ => (SqlValue::Null, Value::Null),
        },
        Kind::Date => match v.as_str().map(str::trim) {
            Some(s) if !s.is_empty() => {
                let d = &s[..s.len().min(19)];
                if chrono::NaiveDate::parse_from_str(&d[..d.len().min(10)], "%Y-%m-%d").is_err() {
                    bail!("'{s}' is not a date (YYYY-MM-DD)");
                }
                (SqlValue::Text(d.into()), json!(d))
            }
            _ => (SqlValue::Null, Value::Null),
        },
        Kind::Title => {
            let s = v.as_str().unwrap_or("").to_string();
            (SqlValue::Text(s.clone()), json!(s))
        }
        // One or more numbers, one per line: a list or a multi-line string; lines trimmed, blank ones dropped.
        Kind::Phone => {
            let lines: Vec<&str> = match v {
                Value::Array(a) => a.iter().filter_map(Value::as_str).flat_map(str::lines).collect(),
                Value::String(s) => s.lines().collect(),
                Value::Null => vec![],
                _ => bail!("{} expects a phone number or a list of them", f.label),
            };
            let s = lines.into_iter().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
            if s.is_empty() {
                (SqlValue::Null, Value::Null)
            } else {
                (SqlValue::Text(s.clone()), json!(s))
            }
        }
        _ => match v.as_str() {
            Some(s) if !s.is_empty() => (SqlValue::Text(s.into()), json!(s)),
            _ => (SqlValue::Null, Value::Null),
        },
    };
    tx.execute(&format!("UPDATE {} SET {col} = ? WHERE id = ?", e.table), params![sql_v, id])?;
    Ok(stored)
}

fn current_version(tx: &Connection, e: &Entity, id: i64) -> Result<i64> {
    tx.query_row(&format!("SELECT version FROM {} WHERE id = ?", e.table), [id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| anyhow!("{} #{id} not found", e.singular))
}

fn bump(tx: &Connection, e: &Entity, id: i64) -> Result<i64> {
    tx.execute(&format!("UPDATE {} SET version = version + 1, updated_at = ? WHERE id = ?", e.table), params![now(), id])?;
    current_version(tx, e, id)
}

/// Before-state of every write hook that watches row `ekey #id` (`all` = ask every hook, else only those
/// whose `affects` says yes for `changes`).
fn hook_snapshots(tx: &Transaction, ekey: &str, id: i64, changes: Option<&serde_json::Map<String, Value>>) -> Result<Vec<(usize, Snapshot)>> {
    let mut v = vec![];
    for (i, h) in write_hooks().iter().enumerate() {
        if changes.is_some_and(|c| !h.affects(ekey, c)) {
            continue;
        }
        if let Some(s) = h.snapshot(tx, ekey, id)? {
            v.push((i, s));
        }
    }
    Ok(v)
}

/// Let each hook that took a snapshot compare and write its follow-ups (same transaction + batch).
fn hook_settle(tx: &Transaction, batch: i64, actor: &str, snaps: Vec<(usize, Snapshot)>) -> Result<()> {
    let hooks = write_hooks();
    for (i, s) in snaps {
        hooks[i].settle(tx, batch, actor, s)?;
    }
    Ok(())
}

/// Field-level changes on one row. `expected` = the version the client last saw (None = no check).
/// `changes` keys are field keys, plus `_note` for the Markdown body. Runs the modules' write hooks
/// (`WriteHook::affects` → snapshot → settle, e.g. the domain's stock rule).
pub fn update_in(tx: &Transaction, batch: i64, actor: &str, ekey: &str, id: i64, expected: Option<i64>, changes: &serde_json::Map<String, Value>) -> Result<i64> {
    let snaps = hook_snapshots(tx, ekey, id, Some(changes))?;
    let v = update_cells(tx, batch, actor, ekey, id, expected, changes)?;
    hook_settle(tx, batch, actor, snaps)?;
    Ok(v)
}

/// `update_in` without the snapshot/settle hooks: undo replays the audited follow-up writes itself, and a
/// hook's own follow-up writes use this. `WriteHook::field_changed` still runs for every changed cell.
pub fn update_cells(tx: &Transaction, batch: i64, actor: &str, ekey: &str, id: i64, expected: Option<i64>, changes: &serde_json::Map<String, Value>) -> Result<i64> {
    let e = entity(ekey)?;
    let cur = current_version(tx, e, id)?;
    if let Some(x) = expected {
        if x != cur {
            return Err(Conflict { entity: ekey.into(), id, expected: x, actual: cur }.into());
        }
    }
    let mut changed = false;
    for (k, v) in changes {
        if k == "_note" {
            let old: String = tx.query_row(&format!("SELECT note_md FROM {} WHERE id = ?", e.table), [id], |r| r.get(0))?;
            let new = v.as_str().unwrap_or("");
            if old != new {
                tx.execute(&format!("UPDATE {} SET note_md = ? WHERE id = ?", e.table), params![new, id])?;
                audit(tx, batch, actor, ekey, id, "update", Some("_note"), &json!(old), &json!(new))?;
                changed = true;
            }
            continue;
        }
        let f = e.field(k).ok_or_else(|| anyhow!("unknown field {k}"))?;
        let old = read_cell(tx, e, f, id)?;
        let new = write_cell(tx, e, f, id, v)?;
        if old != new {
            audit(tx, batch, actor, ekey, id, "update", Some(f.key), &old, &new)?;
            changed = true;
            for h in write_hooks() {
                h.field_changed(tx, actor, ekey, id, f.key, &old, &new)?;
            }
        }
    }
    if changed {
        tx.execute(&format!("UPDATE {} SET edit_count = edit_count + 1 WHERE id = ?", e.table), [id])?;
        bump(tx, e, id)
    } else { Ok(cur) }
}

pub fn update(c: &mut Connection, actor: &str, ekey: &str, id: i64, expected: Option<i64>, changes: &serde_json::Map<String, Value>) -> Result<(i64, i64)> {
    let tx = c.transaction()?;
    let batch = new_batch(&tx, actor, &format!("edit {ekey} #{id}"))?;
    let v = update_in(&tx, batch, actor, ekey, id, expected, changes)?;
    tx.commit()?;
    Ok((v, batch))
}

/// Link one more record into the editable relation `rel_key` of `ekey #id` (pipette drop, ADR 0011 C3):
/// current ids + `target_id`, written through `update_in` as one audited batch (undo restores the old list).
/// A single-valued (fk) relation is replaced. Already linked → `Ok(None)`: no batch, no write.
pub fn add_rel(c: &mut Connection, actor: &str, ekey: &str, id: i64, rel_key: &str, target_id: i64) -> Result<Option<(i64, i64)>> {
    let e = entity(ekey)?;
    let f = e.field(rel_key).ok_or_else(|| anyhow!("unknown field {rel_key}"))?;
    if f.kind != Kind::Relation || !f.editable {
        bail!("field {} is not an editable relation", f.key);
    }
    let r = f.rel.as_ref().unwrap();
    let tx = c.transaction()?;
    let mut ids = rel_ids(&tx, f, id, e.table)?;
    if ids.contains(&target_id) {
        return Ok(None);
    }
    if r.many { ids.push(target_id) } else { ids = vec![target_id] }
    let batch = new_batch(&tx, actor, &format!("link {ekey} #{id} {rel_key} → {} #{target_id}", r.target))?;
    let mut m = serde_json::Map::new();
    m.insert(f.key.into(), json!(ids));
    let v = update_in(&tx, batch, actor, ekey, id, None, &m)?;
    tx.commit()?;
    Ok(Some((v, batch)))
}

/// Same changes on many rows (bulk edit), one batch = one undo step. No version check.
pub fn bulk_update(c: &mut Connection, actor: &str, ekey: &str, ids: &[i64], changes: &serde_json::Map<String, Value>) -> Result<i64> {
    let tx = c.transaction()?;
    let batch = new_batch(&tx, actor, &format!("bulk edit {} {ekey}", ids.len()))?;
    for id in ids {
        update_in(&tx, batch, actor, ekey, *id, None, changes)?;
    }
    tx.commit()?;
    Ok(batch)
}

pub fn create_in(tx: &Transaction, batch: i64, actor: &str, ekey: &str, values: &serde_json::Map<String, Value>) -> Result<i64> {
    create_row(tx, batch, actor, ekey, values, true)
}

/// Create a row without the snapshot/settle write hooks (e.g. a row recording a past event whose
/// follow-ups — like stock — happened long ago). Defaults (`after_insert`, `new_row_defaults`) still apply.
pub fn create_in_history(tx: &Transaction, batch: i64, actor: &str, ekey: &str, values: &serde_json::Map<String, Value>) -> Result<i64> {
    create_row(tx, batch, actor, ekey, values, false)
}

fn create_row(tx: &Transaction, batch: i64, actor: &str, ekey: &str, values: &serde_json::Map<String, Value>, hooks: bool) -> Result<i64> {
    let e = entity(ekey)?;
    let ts = now();
    tx.execute(&format!("INSERT INTO {} (created_at, updated_at) VALUES (?, ?)", e.table), params![ts, ts])?;
    let id = tx.last_insert_rowid();
    for f in &e.fields {
        if f.kind == Kind::AutoId && !f.computed {
            tx.execute(
                &format!("UPDATE {t} SET {k} = (SELECT COALESCE(MAX({k}), 0) + 1 FROM {t}) WHERE id = ?", t = e.table, k = f.key),
                [id],
            )?;
        }
    }
    for h in write_hooks() {
        h.after_insert(tx, ekey, id, values)?;
    }
    let snaps = if hooks { hook_snapshots(tx, ekey, id, None)? } else { vec![] };
    let mut values = values.clone();
    for h in write_hooks() {
        h.new_row_defaults(ekey, &mut values);
    }
    let values = &values;
    audit(tx, batch, actor, ekey, id, "create", None, &Value::Null, &json!(values))?;
    for (k, v) in values {
        if k == "_note" {
            tx.execute(&format!("UPDATE {} SET note_md = ? WHERE id = ?", e.table), params![v.as_str().unwrap_or(""), id])?;
            continue;
        }
        let f = e.field(k).ok_or_else(|| anyhow!("unknown field {k}"))?;
        write_cell(tx, e, f, id, v)?;
    }
    hook_settle(tx, batch, actor, snaps)?;
    Ok(id)
}

pub fn create(c: &mut Connection, actor: &str, ekey: &str, values: &serde_json::Map<String, Value>) -> Result<(i64, i64)> {
    let tx = c.transaction()?;
    let batch = new_batch(&tx, actor, &format!("new {ekey}"))?;
    let id = create_in(&tx, batch, actor, ekey, values)?;
    tx.commit()?;
    Ok((id, batch))
}

/// Retire a select/multi option: strip it from every row that carries it (trashed rows included, one batch =
/// one undo step; undo re-creates the option through `write_cell`) and delete it from `prop_options`.
/// `dry` only counts the rows. Status options are workflow states and cannot be retired here.
pub fn delete_option(c: &mut Connection, actor: &str, ekey: &str, fkey: &str, name: &str, dry: bool) -> Result<(usize, Option<i64>)> {
    let e = entity(ekey)?;
    let f = e.field(fkey).ok_or_else(|| anyhow!("unknown field {fkey}"))?;
    let col = f.col.ok_or_else(|| anyhow!("field {fkey} is read-only"))?;
    let filter = match f.kind {
        Kind::Multi => format!("EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid({col}) THEN {col} ELSE '[]' END) WHERE value = ?1)"),
        Kind::Select => format!("{col} = ?1"),
        _ => return Err(anyhow!("only select / multi-select options can be deleted")),
    };
    let tx = c.transaction()?;
    let ids: Vec<i64> = {
        let mut st = tx.prepare(&format!("SELECT id FROM {} WHERE {filter}", e.table))?;
        let rows = st.query_map([name], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if dry {
        return Ok((ids.len(), None));
    }
    let batch = if ids.is_empty() {
        None
    } else {
        let b = new_batch(&tx, actor, &format!("delete option {ekey}.{fkey} \"{name}\""))?;
        for id in &ids {
            let mut ch = serde_json::Map::new();
            let new = match read_cell(&tx, e, f, *id)? {
                Value::Array(a) => json!(a.into_iter().filter(|x| x.as_str() != Some(name)).collect::<Vec<_>>()),
                _ => Value::Null,
            };
            ch.insert(fkey.to_string(), new);
            update_in(&tx, b, actor, ekey, *id, None, &ch)?;
        }
        Some(b)
    };
    tx.execute("DELETE FROM prop_options WHERE entity = ? AND field = ? AND name = ?", params![ekey, fkey, name])?;
    tx.commit()?;
    Ok((ids.len(), batch))
}

/// Edit an option like Notion does: rename and/or recolour. A rename rewrites every row that carries the old name
/// (trashed rows included, one batch = one undo step) and the saved views that filter / hide groups by it; the
/// colour is metadata (not undoable, like reorder). Status options can be recoloured but not renamed (workflow
/// states the code relies on). Returns (rows renamed, batch).
pub fn edit_option(c: &mut Connection, actor: &str, ekey: &str, fkey: &str, name: &str, new_name: Option<&str>, color: Option<&str>) -> Result<(usize, Option<i64>)> {
    const COLORS: &[&str] = &["default", "gray", "brown", "orange", "yellow", "green", "blue", "purple", "pink", "red"];
    let e = entity(ekey)?;
    let f = e.field(fkey).ok_or_else(|| anyhow!("unknown field {fkey}"))?;
    if !matches!(f.kind, Kind::Select | Kind::Multi | Kind::Status) {
        bail!("only select / multi-select / status options can be edited");
    }
    let tx = c.transaction()?;
    let exists: bool = tx.query_row("SELECT COUNT(*) > 0 FROM prop_options WHERE entity = ? AND field = ? AND name = ?", params![ekey, fkey, name], |r| r.get(0))?;
    if !exists {
        bail!("{} has no option '{name}'", f.label);
    }
    if let Some(col) = color {
        if !COLORS.contains(&col) {
            bail!("unknown colour '{col}'");
        }
        tx.execute("UPDATE prop_options SET color = ? WHERE entity = ? AND field = ? AND name = ?", params![col, ekey, fkey, name])?;
    }
    let new = new_name.map(str::trim).filter(|n| !n.is_empty() && *n != name);
    let mut out = (0, None);
    if let Some(new) = new {
        if f.kind == Kind::Status {
            bail!("status options cannot be renamed");
        }
        let taken: bool = tx.query_row("SELECT COUNT(*) > 0 FROM prop_options WHERE entity = ? AND field = ? AND name = ?", params![ekey, fkey, new], |r| r.get(0))?;
        if taken {
            bail!("{} already has an option '{new}'", f.label);
        }
        let col = f.col.ok_or_else(|| anyhow!("field {fkey} is read-only"))?;
        let filter = match f.kind {
            Kind::Multi => format!("EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid({col}) THEN {col} ELSE '[]' END) WHERE value = ?1)"),
            _ => format!("{col} = ?1"),
        };
        let ids: Vec<i64> = {
            let mut st = tx.prepare(&format!("SELECT id FROM {} WHERE {filter}", e.table))?;
            let rows = st.query_map([name], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // rename the option first, so write_cell's ensure_option finds the new name in place (keeps colour/position)
        tx.execute("UPDATE prop_options SET name = ? WHERE entity = ? AND field = ? AND name = ?", params![new, ekey, fkey, name])?;
        if !ids.is_empty() {
            let b = new_batch(&tx, actor, &format!("rename option {ekey}.{fkey} \"{name}\" → \"{new}\""))?;
            for id in &ids {
                let v = match read_cell(&tx, e, f, *id)? {
                    Value::Array(a) => json!(a.into_iter().map(|x| if x.as_str() == Some(name) { json!(new) } else { x }).collect::<Vec<_>>()),
                    _ => json!(new),
                };
                let mut ch = serde_json::Map::new();
                ch.insert(fkey.to_string(), v);
                update_in(&tx, b, actor, ekey, *id, None, &ch)?;
            }
            out = (ids.len(), Some(b));
        }
        rename_in_views(&tx, ekey, fkey, name, new)?;
    }
    tx.commit()?;
    Ok(out)
}

/// Saved views follow an option rename: filter values (incl. colour-rule filters) on this field and the hidden
/// board groups / sub-groups when the view groups by it.
fn rename_in_views(tx: &Transaction, ekey: &str, fkey: &str, old: &str, new: &str) -> Result<()> {
    fn walk(v: &mut Value, fkey: &str, old: &str, new: &str) -> bool {
        let mut hit = false;
        match v {
            Value::Object(m) => {
                if m.get("field").and_then(Value::as_str) == Some(fkey) {
                    if let Some(val) = m.get_mut("value") {
                        match val {
                            Value::String(s) if s == old => {
                                *val = json!(new);
                                hit = true;
                            }
                            Value::Array(a) => {
                                for x in a.iter_mut().filter(|x| x.as_str() == Some(old)) {
                                    *x = json!(new);
                                    hit = true;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                for (_, x) in m.iter_mut() {
                    hit |= walk(x, fkey, old, new);
                }
            }
            Value::Array(a) => {
                for x in a {
                    hit |= walk(x, fkey, old, new);
                }
            }
            _ => {}
        }
        hit
    }
    let views: Vec<(i64, String)> = {
        let mut st = tx.prepare("SELECT id, config FROM views WHERE entity = ?")?;
        let rows = st.query_map([ekey], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (id, raw) in views {
        let Ok(mut cfg) = serde_json::from_str::<Value>(&raw) else { continue };
        let mut hit = walk(&mut cfg, fkey, old, new);
        let groups = [("board_by", "hidden_groups"), ("board_by", "board_order"), ("group", "hidden_groups"), ("sub_group", "hidden_sub_groups")];
        for (by, hid) in groups {
            let on = match &cfg[by] {
                Value::String(s) => s == fkey,
                Value::Object(m) => m.get("field").and_then(Value::as_str) == Some(fkey),
                _ => false,
            };
            if on {
                if let Some(a) = cfg.get_mut(hid).and_then(Value::as_array_mut) {
                    for x in a.iter_mut().filter(|x| x.as_str() == Some(old)) {
                        *x = json!(new);
                        hit = true;
                    }
                }
            }
        }
        if hit {
            tx.execute("UPDATE views SET config = ?, version = version + 1, updated_at = ? WHERE id = ?", params![cfg.to_string(), now(), id])?;
        }
    }
    Ok(())
}

/// Reorder a select / multi / status field's options: `names` first in the given order, any option not named
/// keeps its relative order after them. Unknown names are ignored.
pub fn reorder_options(c: &mut Connection, ekey: &str, fkey: &str, names: &[String]) -> Result<()> {
    let tx = c.transaction()?;
    let cur: Vec<String> = {
        let mut st = tx.prepare("SELECT name FROM prop_options WHERE entity = ? AND field = ? ORDER BY position, name")?;
        let rows = st.query_map([ekey, fkey], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if cur.is_empty() {
        bail!("{ekey}.{fkey} has no options");
    }
    let mut seq: Vec<&String> = names.iter().filter(|n| cur.contains(n)).collect();
    seq.dedup();
    seq.extend(cur.iter().filter(|n| !names.contains(n)));
    for (i, n) in seq.iter().enumerate() {
        tx.execute("UPDATE prop_options SET position = ? WHERE entity = ? AND field = ? AND name = ?", params![i as i64, ekey, fkey, n])?;
    }
    tx.commit()?;
    Ok(())
}

/// Move rows to the trash (soft delete) or restore them.
pub fn set_trashed(c: &mut Connection, actor: &str, ekey: &str, ids: &[i64], trashed: bool) -> Result<i64> {
    let e = entity(ekey)?;
    let tx = c.transaction()?;
    let label = format!("{} {} {ekey}", if trashed { "trash" } else { "restore" }, ids.len());
    let batch = new_batch(&tx, actor, &label)?;
    let ts = now();
    for id in ids {
        let old: Option<String> = tx.query_row(&format!("SELECT deleted_at FROM {} WHERE id = ?", e.table), [id], |r| r.get(0))?;
        let new = if trashed { Some(ts.clone()) } else { None };
        if old.is_some() == trashed {
            continue;
        }
        let snaps = hook_snapshots(&tx, ekey, *id, None)?;
        tx.execute(&format!("UPDATE {} SET deleted_at = ? WHERE id = ?", e.table), params![new, id])?;
        bump(&tx, e, *id)?;
        audit(&tx, batch, actor, ekey, *id, if trashed { "delete" } else { "restore" }, None, &json!(old), &json!(new))?;
        // e.g. trashing a row whose follow-ups a hook tracks gives them back, restoring takes them again
        hook_settle(&tx, batch, actor, snaps)?;
    }
    tx.commit()?;
    Ok(batch)
}

/// Undo one batch: reverse its audit entries newest-first. Returns affected (entity, id) pairs.
pub fn undo(c: &mut Connection, actor: &str, batch: i64) -> Result<Vec<(String, i64)>> {
    let tx = c.transaction()?;
    let undone: Option<i64> = tx.query_row("SELECT undone FROM batches WHERE id = ?", [batch], |r| r.get(0)).optional()?;
    match undone {
        None => bail!("unknown batch {batch}"),
        Some(1) => bail!("already undone"),
        _ => {}
    }
    let entries: Vec<(String, i64, String, Option<String>, String, String)> = {
        let mut st = tx.prepare("SELECT entity, row_id, action, field, old, new FROM audit_log WHERE batch_id = ? ORDER BY id DESC")?;
        st.query_map([batch], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<rusqlite::Result<_>>()?
    };
    let ub = new_batch(&tx, actor, &format!("undo #{batch}"))?;
    let mut touched = Vec::new();
    for (ekey, id, action, field, old, new) in entries {
        let old: Value = serde_json::from_str(&old).unwrap_or(Value::Null);
        if ekey == crate::views::VIEWS {
            // saved views (create / delete / order): `field` holds the view's entity
            let newv: Value = serde_json::from_str(&new).unwrap_or(Value::Null);
            if crate::views::undo_entry(&tx, ub, actor, id, &action, field.as_deref().unwrap_or_default(), &old, &newv)? {
                touched.push((ekey, id));
            }
            continue;
        }
        let e = entity(&ekey)?;
        match action.as_str() {
            "update" => {
                let mut m = serde_json::Map::new();
                m.insert(field.unwrap_or_default(), old);
                // no snapshot/settle hooks: the batch's own follow-up entries are replayed too
                update_cells(&tx, ub, actor, &ekey, id, None, &m)?;
            }
            "document" if field.as_deref() == Some(DOC_LINK_FIELD) => {
                // documents reordered (doc_reorder): put the old order back
                let newv: Value = serde_json::from_str(&new).unwrap_or(Value::Null);
                if !undo_doc_order(&tx, &ekey, id, &old)? {
                    continue;
                }
                bump(&tx, e, id)?;
                audit(&tx, ub, actor, &ekey, id, "document", Some("_doc_undo"), &newv, &old)?;
            }
            "document" => {
                // a document add (audit old is 'null', new = name) soft-deletes the newest matching row;
                // a document delete (audit old = name, new = '"delete"') un-deletes it.
                let newv: Value = serde_json::from_str(&new).unwrap_or(Value::Null);
                let added = old.is_null();
                let dname = if added { newv.as_str().unwrap_or_default() } else { old.as_str().unwrap_or_default() };
                let ts_val: SqlValue = if added { SqlValue::Text(now()) } else { SqlValue::Null };
                let changed = if let (false, Some(doc)) = (added, newv["doc"].as_i64()) {
                    // a precise removal (`trash_document`, new = {"delete": true, "doc": id}): restore exactly that row
                    tx.execute("UPDATE documents SET deleted_at = NULL WHERE id = ? AND entity = ? AND row_id = ? AND deleted_at IS NOT NULL", params![doc, ekey, id])?
                } else {
                    tx.execute(
                    &format!(
                        "UPDATE documents SET deleted_at = ? WHERE id = (SELECT MAX(id) FROM documents \
                         WHERE entity = ? AND row_id = ? AND name = ? AND deleted_at IS {})",
                        if added { "NULL" } else { "NOT NULL" }
                    ),
                    params![ts_val, ekey, id, dname],
                )?
                };
                if changed == 0 {
                    continue; // the document row is gone or was already reverted meanwhile
                }
                bump(&tx, e, id)?;
                audit(&tx, ub, actor, &ekey, id, "document", None, &old, &newv)?;
            }
            "image" if field.as_deref() == Some(IMAGE_SWAP_FIELD) => {
                // a picture swapped in place (see `swap_image_file`): point the row back at the old file.
                // Other `image` entries (add / delete / first, old/new = plain names) stay non-undoable.
                let newv: Value = serde_json::from_str(&new).unwrap_or(Value::Null);
                let (Some(pi), Some(from), Some(to)) = (old["pi"].as_i64(), newv["file_id"].as_i64(), old["file_id"].as_i64()) else { continue };
                let (t, _) = img_t(&ekey)?;
                if tx.execute(&format!("UPDATE {t} SET file_id = ? WHERE id = ? AND file_id = ?"), params![to, pi, from])? == 0 {
                    continue; // the row is gone or was changed again meanwhile
                }
                bump(&tx, e, id)?;
                audit(&tx, ub, actor, &ekey, id, "image", Some(IMAGE_SWAP_FIELD), &newv, &old)?;
            }
            "image" if field.as_deref() == Some(IMAGE_LINK_FIELD) => {
                // an image link added / removed / moved first (add_image, remove_image, image_first)
                let newv: Value = serde_json::from_str(&new).unwrap_or(Value::Null);
                if !undo_image_link(&tx, &ekey, &old, &newv)? {
                    continue;
                }
                bump(&tx, e, id)?;
                // audit the inverse; it is never undone itself (redo is not offered)
                audit(&tx, ub, actor, &ekey, id, "image", Some("_image_undo"), &newv, &old)?;
            }
            "create" | "restore" => {
                tx.execute(&format!("UPDATE {} SET deleted_at = ? WHERE id = ?", e.table), params![now(), id])?;
                bump(&tx, e, id)?;
                audit(&tx, ub, actor, &ekey, id, "delete", None, &Value::Null, &Value::Null)?;
            }
            "delete" => {
                tx.execute(&format!("UPDATE {} SET deleted_at = NULL WHERE id = ?", e.table), [id])?;
                bump(&tx, e, id)?;
                audit(&tx, ub, actor, &ekey, id, "restore", None, &Value::Null, &Value::Null)?;
            }
            _ => {}
        }
        touched.push((ekey, id));
    }
    tx.execute("UPDATE batches SET undone = 1 WHERE id = ?", [batch])?;
    tx.commit()?;
    Ok(touched)
}

/// Audit field of an in-place picture swap (`swap_image_file`), reverted by `undo`.
pub const IMAGE_SWAP_FIELD: &str = "_image_file";
/// Audit field of an image link added / removed / moved to the front (`add_image`, `remove_image`,
/// `image_first`), reverted by `undo`. Older `_images` entries (plain names) stay non-undoable.
pub const IMAGE_LINK_FIELD: &str = "_image_link";
/// Audit field of a documents reorder (`doc_reorder`), reverted by `undo`.
pub const DOC_LINK_FIELD: &str = "_doc_link";

/// Image table + owner column of an entity with an image strip (`Entity::image_table`).
fn img_t(ekey: &str) -> Result<(&'static str, &'static str)> {
    crate::schema::image_table(ekey).ok_or_else(|| anyhow!("{ekey} has no images"))
}

fn image_row(tx: &Connection, ekey: &str, pi: i64) -> Result<Value> {
    let (t, o) = img_t(ekey)?;
    Ok(tx.query_row(
        &format!(
            "SELECT pi.{o}, pi.file_id, pi.position, pi.alt, pi.notion_block_id, pi.created_at, f.sha256 || '.' || f.ext \
             FROM {t} pi JOIN files f ON f.id = pi.file_id WHERE pi.id = ?"
        ),
        [pi],
        |r| {
            // `product_id` keeps its name (older audit entries); every image table's owner goes there
            Ok(json!({"pi": pi, "product_id": r.get::<_, i64>(0)?, "file_id": r.get::<_, i64>(1)?, "position": r.get::<_, i64>(2)?,
                "alt": r.get::<_, Option<String>>(3)?, "notion_block_id": r.get::<_, Option<String>>(4)?,
                "created_at": r.get::<_, String>(5)?, "name": r.get::<_, String>(6)?}))
        },
    )?)
}

fn image_order(tx: &Connection, ekey: &str, pid: i64) -> Result<Value> {
    let (t, o) = img_t(ekey)?;
    let mut s = tx.prepare(&format!("SELECT id, position FROM {t} WHERE {o} = ? ORDER BY position, id"))?;
    let v: Vec<Value> = s.query_map([pid], |r| Ok(json!([r.get::<_, i64>(0)?, r.get::<_, i64>(1)?])))?.collect::<rusqlite::Result<_>>()?;
    Ok(json!({ "order": v }))
}

/// Owner row of image `pi` in `ekey`'s image table.
pub fn image_owner(tx: &Connection, ekey: &str, pi: i64) -> Result<i64> {
    let (t, o) = img_t(ekey)?;
    Ok(tx.query_row(&format!("SELECT {o} FROM {t} WHERE id = ?"), [pi], |r| r.get(0))?)
}

/// Link the stored file `file_id` to row `ekey #pid` as an image — at `position` (shifting the others back)
/// or, with `None`, at the end. Undoable (`_image_link`). Returns the new image row id.
pub fn add_row_image(tx: &rusqlite::Transaction, batch: i64, actor: &str, ekey: &str, pid: i64, file_id: i64, position: Option<i64>) -> Result<i64> {
    let (t, o) = img_t(ekey)?;
    let pos = match position {
        Some(p) => {
            tx.execute(&format!("UPDATE {t} SET position = position + 1 WHERE {o} = ? AND position >= ?"), params![pid, p])?;
            p
        }
        None => tx.query_row(&format!("SELECT COALESCE(MAX(position), -1) + 1 FROM {t} WHERE {o} = ?"), [pid], |r| r.get(0))?,
    };
    tx.execute(&format!("INSERT INTO {t} ({o}, file_id, position, created_at) VALUES (?, ?, ?, ?)"), params![pid, file_id, pos, now()])?;
    let pi = tx.last_insert_rowid();
    audit(tx, batch, actor, ekey, pid, "image", Some(IMAGE_LINK_FIELD), &Value::Null, &image_row(tx, ekey, pi)?)?;
    bump(tx, entity(ekey)?, pid)?;
    Ok(pi)
}

/// Unlink one image row `pi` of `ekey`'s image table; the file stays in the store. Undoable: `undo`
/// re-inserts the row with the same id, file, position and alt. Returns the owner row id.
pub fn remove_row_image(tx: &rusqlite::Transaction, batch: i64, actor: &str, ekey: &str, pi: i64) -> Result<i64> {
    let (t, _) = img_t(ekey)?;
    let row = image_row(tx, ekey, pi)?;
    let pid = row["product_id"].as_i64().unwrap_or_default();
    tx.execute(&format!("DELETE FROM {t} WHERE id = ?"), [pi])?;
    audit(tx, batch, actor, ekey, pid, "image", Some(IMAGE_LINK_FIELD), &row, &Value::Null)?;
    bump(tx, entity(ekey)?, pid)?;
    Ok(pid)
}

/// Make image `pi` the first one (title image). Undoable: `undo` restores the previous order. Returns the owner row id.
pub fn row_image_first(tx: &rusqlite::Transaction, batch: i64, actor: &str, ekey: &str, pi: i64) -> Result<i64> {
    let (t, o) = img_t(ekey)?;
    let pid = image_owner(tx, ekey, pi)?;
    let before = image_order(tx, ekey, pid)?;
    tx.execute(&format!("UPDATE {t} SET position = position + 1 WHERE {o} = ?"), [pid])?;
    tx.execute(&format!("UPDATE {t} SET position = 0 WHERE id = ?"), [pi])?;
    let after = image_order(tx, ekey, pid)?;
    audit(tx, batch, actor, ekey, pid, "image", Some(IMAGE_LINK_FIELD), &before, &after)?;
    bump(tx, entity(ekey)?, pid)?;
    Ok(pid)
}

/// Put row `ekey #pid`'s images in the order `ids` (image row ids; drag & drop, 0.9.7). Ids missing from
/// `ids` keep their relative order behind the listed ones. Undoable like `row_image_first`. Returns `pid`.
pub fn row_image_reorder(tx: &rusqlite::Transaction, batch: i64, actor: &str, ekey: &str, pid: i64, ids: &[i64]) -> Result<i64> {
    let (t, _) = img_t(ekey)?;
    let before = image_order(tx, ekey, pid)?;
    let current: Vec<i64> = before["order"].as_array().map(|a| a.iter().filter_map(|p| p[0].as_i64()).collect()).unwrap_or_default();
    if let Some(bad) = ids.iter().find(|i| !current.contains(i)) {
        anyhow::bail!("image {bad} does not belong to {ekey} {pid}");
    }
    let mut seq: Vec<i64> = Vec::with_capacity(current.len());
    for i in ids.iter().chain(current.iter()) {
        if !seq.contains(i) {
            seq.push(*i);
        }
    }
    for (pos, pi) in seq.iter().enumerate() {
        tx.execute(&format!("UPDATE {t} SET position = ? WHERE id = ?"), params![pos as i64, pi])?;
    }
    let after = image_order(tx, ekey, pid)?;
    audit(tx, batch, actor, ekey, pid, "image", Some(IMAGE_LINK_FIELD), &before, &after)?;
    bump(tx, entity(ekey)?, pid)?;
    Ok(pid)
}

/// Revert one `_image_link` audit entry of `ekey`. `false` = nothing to do (already changed meanwhile).
fn undo_image_link(tx: &Connection, ekey: &str, old: &Value, new: &Value) -> Result<bool> {
    let (t, o) = img_t(ekey)?;
    if let Some(prev) = old["order"].as_array() {
        // a reorder: put every row that still exists back on its old position
        for p in prev {
            if let (Some(id), Some(pos)) = (p[0].as_i64(), p[1].as_i64()) {
                tx.execute(&format!("UPDATE {t} SET position = ? WHERE id = ?"), params![pos, id])?;
            }
        }
        return Ok(true);
    }
    if old.is_null() {
        // an add: drop exactly that row, if it still holds the same file
        let (Some(pi), Some(fid)) = (new["pi"].as_i64(), new["file_id"].as_i64()) else {
            return Ok(false);
        };
        return Ok(tx.execute(&format!("DELETE FROM {t} WHERE id = ? AND file_id = ?"), params![pi, fid])? > 0);
    }
    // a removal: re-insert the row (same id), making room at its old position
    let (Some(pi), Some(pid), Some(fid), Some(pos)) = (old["pi"].as_i64(), old["product_id"].as_i64(), old["file_id"].as_i64(), old["position"].as_i64()) else {
        return Ok(false);
    };
    let taken: bool = tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {t} WHERE id = ?)"), [pi], |r| r.get(0))?;
    if taken {
        return Ok(false);
    }
    tx.execute(&format!("UPDATE {t} SET position = position + 1 WHERE {o} = ? AND position >= ?"), params![pid, pos])?;
    tx.execute(
        &format!("INSERT INTO {t} (id, {o}, file_id, position, alt, notion_block_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)"),
        params![pi, pid, fid, pos, old["alt"].as_str(), old["notion_block_id"].as_str(), old["created_at"].as_str().unwrap_or_default()],
    )?;
    Ok(true)
}


/// Replace the picture of one image row `pi` of `ekey`'s image table with `file_id`, keeping its
/// position, alt and id — inside the caller's `tx`/`batch`. Undoable: the audit row (action `image`,
/// field `_image_file`, old/new = `{pi, file_id, name}`) is reverted by `undo`. The old file stays in the
/// store. Returns the owner row id.
pub fn swap_image_file(tx: &rusqlite::Transaction, batch: i64, actor: &str, ekey: &str, pi: i64, file_id: i64) -> Result<i64> {
    let (t, o) = img_t(ekey)?;
    let (pid, old_fid, old_name): (i64, i64, String) = tx.query_row(
        &format!("SELECT pi.{o}, pi.file_id, f.sha256 || '.' || f.ext FROM {t} pi JOIN files f ON f.id = pi.file_id WHERE pi.id = ?"),
        [pi],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let new_name: String = tx.query_row("SELECT sha256 || '.' || ext FROM files WHERE id = ?", [file_id], |r| r.get(0))?;
    tx.execute(&format!("UPDATE {t} SET file_id = ? WHERE id = ?"), params![file_id, pi])?;
    audit(
        tx,
        batch,
        actor,
        ekey,
        pid,
        "image",
        Some(IMAGE_SWAP_FIELD),
        &json!({"pi": pi, "file_id": old_fid, "name": old_name}),
        &json!({"pi": pi, "file_id": file_id, "name": new_name}),
    )?;
    bump(tx, entity(ekey)?, pid)?;
    Ok(pid)
}

/// Attach an already-stored file (`file_id`) as a Dokument on `entity #id`: documents row (position = next),
/// audit row (action `document`, old 'null', new = json name), version bump — inside the caller's `tx`/`batch`.
/// The server's document upload and the Mapping print jobs share this. Returns the new `documents.id`.
pub fn add_document(tx: &rusqlite::Transaction, batch: i64, actor: &str, entity: &str, id: i64, file_id: i64, name: &str) -> anyhow::Result<i64> {
    let table = registry().get(entity).ok_or_else(|| anyhow!("unknown entity {entity}"))?.table;
    tx.execute(
        "INSERT INTO documents (entity, row_id, file_id, name, position, created_at, created_by) \
         VALUES (?, ?, ?, ?, (SELECT COALESCE(MAX(position), -1) + 1 FROM documents WHERE entity = ? AND row_id = ?), ?, ?)",
        params![entity, id, file_id, name, entity, id, now(), actor],
    )?;
    let doc = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO audit_log (batch_id, ts, actor, entity, row_id, action, field, old, new) VALUES (?,?,?,?,?,'document','_documents','null',?)",
        params![batch, now(), actor, entity, id, json!(name).to_string()],
    )?;
    tx.execute(&format!("UPDATE {table} SET version = version + 1, updated_at = ? WHERE id = ?"), params![now(), id])?;
    Ok(doc)
}

/// Soft-delete one live Dokument (`documents.id = doc`) inside the caller's `tx`/`batch`: sets `deleted_at`,
/// audit row (action `document`, old = json name, new = `{"delete": true, "doc": id}`), version bump. Undoable:
/// `undo` restores exactly this row (by id, so same-named documents can't be mixed up). The file stays in the
/// store. Returns `(entity, row_id)`.
pub fn trash_document(tx: &rusqlite::Transaction, batch: i64, actor: &str, doc: i64) -> anyhow::Result<(String, i64)> {
    let (ekey, rid, name): (String, i64, String) =
        tx.query_row("SELECT entity, row_id, name FROM documents WHERE id = ? AND deleted_at IS NULL", [doc], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let e = entity(&ekey)?;
    tx.execute("UPDATE documents SET deleted_at = ? WHERE id = ?", params![now(), doc])?;
    audit(tx, batch, actor, &ekey, rid, "document", Some("_documents"), &json!(name), &json!({"delete": true, "doc": doc}))?;
    bump(tx, e, rid)?;
    Ok((ekey, rid))
}

/// Live documents of `entity #rid` as `{"order": [[doc id, position], …]}` (the audit value of a reorder).
fn doc_order(tx: &Connection, entity: &str, rid: i64) -> Result<Value> {
    let mut s = tx.prepare("SELECT id, position FROM documents WHERE entity = ? AND row_id = ? AND deleted_at IS NULL ORDER BY position, id")?;
    let v: Vec<Value> = s.query_map(params![entity, rid], |r| Ok(json!([r.get::<_, i64>(0)?, r.get::<_, i64>(1)?])))?.collect::<rusqlite::Result<_>>()?;
    Ok(json!({ "order": v }))
}

/// Owner `(entity, row_id)` of the live document `doc`.
pub fn document_owner(tx: &Connection, doc: i64) -> Result<(String, i64)> {
    Ok(tx.query_row("SELECT entity, row_id FROM documents WHERE id = ? AND deleted_at IS NULL", [doc], |r| Ok((r.get(0)?, r.get(1)?)))?)
}

/// Put the documents of `doc`'s row in the order `ids` (live document ids of that row; drag & drop). Ids missing
/// from `ids` keep their relative order behind the listed ones. Undoable (`_doc_link`): `undo` restores the previous
/// order. Returns `(entity, row_id)`.
pub fn doc_reorder(tx: &rusqlite::Transaction, batch: i64, actor: &str, doc: i64, ids: &[i64]) -> Result<(String, i64)> {
    let (ekey, rid) = document_owner(tx, doc)?;
    let before = doc_order(tx, &ekey, rid)?;
    let current: Vec<i64> = before["order"].as_array().map(|a| a.iter().filter_map(|p| p[0].as_i64()).collect()).unwrap_or_default();
    if let Some(bad) = ids.iter().find(|i| !current.contains(i)) {
        bail!("document {bad} does not belong to {ekey} {rid}");
    }
    let mut seq: Vec<i64> = Vec::with_capacity(current.len());
    for i in ids.iter().chain(current.iter()) {
        if !seq.contains(i) {
            seq.push(*i);
        }
    }
    for (pos, d) in seq.iter().enumerate() {
        tx.execute("UPDATE documents SET position = ? WHERE id = ?", params![pos as i64, d])?;
    }
    let after = doc_order(tx, &ekey, rid)?;
    audit(tx, batch, actor, &ekey, rid, "document", Some(DOC_LINK_FIELD), &before, &after)?;
    bump(tx, entity(&ekey)?, rid)?;
    Ok((ekey, rid))
}

/// Revert one `_doc_link` audit entry: every document of the row that still exists gets its old position back.
/// `false` = none of them is left.
fn undo_doc_order(tx: &Connection, ekey: &str, rid: i64, old: &Value) -> Result<bool> {
    let mut n = 0;
    for p in old["order"].as_array().into_iter().flatten() {
        if let (Some(d), Some(pos)) = (p[0].as_i64(), p[1].as_i64()) {
            n += tx.execute("UPDATE documents SET position = ? WHERE id = ? AND entity = ? AND row_id = ?", params![pos, d, ekey, rid])?;
        }
    }
    Ok(n > 0)
}

/// Markdown images `![alt](/f/<sha>.<ext>)` in a note, in order: (byte range, file name). Other text untouched.
pub fn note_images(md: &str) -> Vec<(std::ops::Range<usize>, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(a) = md[i..].find("![").map(|p| p + i) {
        let Some(close) = md[a + 2..].find("](").map(|p| p + a + 2) else { break };
        if md[a + 2..close].contains('\n') || !md[close + 2..].starts_with("/f/") {
            i = a + 2;
            continue;
        }
        let Some(end) = md[close + 2..].find(')').map(|p| p + close + 2) else { break };
        let name = md[close + 5..end].split('?').next().unwrap_or_default().to_string();
        out.push((a..end + 1, name));
        i = end + 1;
    }
    out
}

/// One-off (0.10.40): move the pictures in `ekey #id`'s note into its image strip, in note order, and take
/// them out of the note (text kept; blank-line runs collapsed). One batch, undoable like any edit.
/// Returns (images moved, batch) or None when the note holds no stored picture.
pub fn move_note_images(c: &mut Connection, actor: &str, ekey: &str, id: i64) -> Result<Option<(usize, i64)>> {
    let e = entity(ekey)?;
    img_t(ekey)?;
    let tx = c.transaction()?;
    let md: String = tx.query_row(&format!("SELECT note_md FROM {} WHERE id = ?", e.table), [id], |r| r.get(0))?;
    let found = note_images(&md);
    if found.is_empty() {
        return Ok(None);
    }
    let batch = new_batch(&tx, actor, &format!("note images → strip {ekey} #{id}"))?;
    let (t, o) = img_t(ekey)?;
    let mut moved = 0;
    for (_, name) in &found {
        let sha = name.split('.').next().unwrap_or_default();
        let Some(fid) = tx.query_row("SELECT id FROM files WHERE sha256 = ?", [sha], |r| r.get::<_, i64>(0)).optional()? else { continue };
        let dup: bool = tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {t} WHERE {o} = ? AND file_id = ?)"), params![id, fid], |r| r.get(0))?;
        if !dup {
            add_row_image(&tx, batch, actor, ekey, id, fid, None)?;
            moved += 1;
        }
    }
    let mut rest = String::with_capacity(md.len());
    let mut last = 0;
    for (r, _) in &found {
        rest.push_str(&md[last..r.start]);
        last = r.end;
    }
    rest.push_str(&md[last..]);
    let mut clean = String::new();
    for l in rest.lines() {
        let l = l.trim_end();
        if l.is_empty() && (clean.is_empty() || clean.ends_with("\n\n")) {
            continue;
        }
        clean.push_str(l);
        clean.push('\n');
    }
    let clean = clean.trim_end().to_string();
    let mut m = serde_json::Map::new();
    m.insert("_note".into(), json!(clean));
    update_in(&tx, batch, actor, ekey, id, None, &m)?;
    tx.commit()?;
    Ok(Some((moved, batch)))
}

#[cfg(test)]
mod add_rel_tests {
    use super::*;

    fn setup() -> Connection {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        c
    }
    fn mk(c: &mut Connection, name: &str) -> i64 {
        let mut v = serde_json::Map::new();
        v.insert("name".into(), json!(name));
        create(c, "t", "things", &v).unwrap().0
    }
    fn links(c: &Connection, id: i64) -> Vec<i64> {
        c.prepare("SELECT b FROM thing_links WHERE a = ? ORDER BY rowid").unwrap().query_map([id], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    #[test]
    fn join_relation_appends_dedups_and_undoes() {
        let mut c = setup();
        let (a, b, x) = (mk(&mut c, "A"), mk(&mut c, "B"), mk(&mut c, "X"));
        let (_, b1) = add_rel(&mut c, "t", "things", a, "links", b).unwrap().unwrap();
        add_rel(&mut c, "t", "things", a, "links", x).unwrap().unwrap();
        assert_eq!(links(&c, a), [b, x]);
        // duplicate = no-op: no batch, no write
        let batches: i64 = c.query_row("SELECT COUNT(*) FROM batches", [], |r| r.get(0)).unwrap();
        assert!(add_rel(&mut c, "t", "things", a, "links", b).unwrap().is_none());
        assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM batches", [], |r| r.get(0)).unwrap(), batches);
        // one audited entry per add; undo of the last add restores [b]
        let last: i64 = c.query_row("SELECT MAX(id) FROM batches", [], |r| r.get(0)).unwrap();
        assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM audit_log WHERE batch_id = ? AND field = 'links'", [last], |r| r.get(0)).unwrap(), 1);
        undo(&mut c, "t", last).unwrap();
        assert_eq!(links(&c, a), [b]);
        undo(&mut c, "t", b1).unwrap();
        assert!(links(&c, a).is_empty());
        // missing target is rejected, nothing written
        assert!(add_rel(&mut c, "t", "things", a, "links", 9999).is_err());
        assert!(links(&c, a).is_empty());
    }

    #[test]
    fn fk_relation_replaces_and_rejects_bad_fields() {
        let mut c = setup();
        let (a, p, q) = (mk(&mut c, "A"), mk(&mut c, "P"), mk(&mut c, "Q"));
        let pid = |c: &Connection| c.query_row::<Option<i64>, _, _>("SELECT parent_id FROM things WHERE id = ?", [a], |r| r.get(0)).unwrap();
        add_rel(&mut c, "t", "things", a, "parent", p).unwrap().unwrap();
        assert_eq!(pid(&c), Some(p));
        assert!(add_rel(&mut c, "t", "things", a, "parent", p).unwrap().is_none());
        let (_, b) = add_rel(&mut c, "t", "things", a, "parent", q).unwrap().unwrap();
        assert_eq!(pid(&c), Some(q));
        undo(&mut c, "t", b).unwrap();
        assert_eq!(pid(&c), Some(p));
        assert!(add_rel(&mut c, "t", "things", a, "parent", a).is_err());   // own parent
        assert!(add_rel(&mut c, "t", "things", a, "name", p).is_err());     // not a relation
        assert!(add_rel(&mut c, "t", "things", a, "nope", p).is_err());
    }

    #[test]
    fn phone_holds_several_numbers_one_per_line() {
        let mut c = setup();
        let a = mk(&mut c, "A");
        let set = |c: &mut Connection, v: Value| {
            let v0 = current_version(c, entity("things").unwrap(), a).unwrap();
            update(c, "t", "things", a, Some(v0), json!({ "phone": v }).as_object().unwrap())
        };
        let stored = |c: &Connection| c.query_row::<Option<String>, _, _>("SELECT phone FROM things WHERE id = ?", [a], |r| r.get(0)).unwrap();
        set(&mut c, json!(" 0171 111 \n\n  0221 222\r\n")).unwrap();
        assert_eq!(stored(&c).as_deref(), Some("0171 111\n0221 222"));
        set(&mut c, json!(["0171 111", " ", "0221 222\n0300 333"])).unwrap();
        assert_eq!(stored(&c).as_deref(), Some("0171 111\n0221 222\n0300 333"));
        set(&mut c, json!(" \n ")).unwrap();
        assert_eq!(stored(&c), None);
        set(&mut c, json!("0171 111")).unwrap();
        assert!(set(&mut c, json!(42)).is_err());
        assert_eq!(stored(&c).as_deref(), Some("0171 111"));
    }
}

#[cfg(test)]
mod edit_count_tests {
    use super::*;

    fn setup() -> Connection {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        c
    }
    fn edits(c: &Connection, id: i64) -> i64 {
        c.query_row("SELECT edit_count FROM things WHERE id = ?", [id], |r| r.get(0)).unwrap()
    }

    #[test]
    fn column_exists_on_every_entity_table_and_migrate_is_idempotent() {
        let mut c = setup();
        let n: i64 = c.query_row("SELECT COUNT(*) FROM pragma_table_info('things') WHERE name = 'edit_count'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        crate::migrate(&c).unwrap(); // second run: no duplicate column, no error
        let n: i64 = c.query_row("SELECT COUNT(*) FROM pragma_table_info('things') WHERE name = 'edit_count'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn edit_count_counts_field_edits_only() {
        let mut c = setup();
        let mut v = serde_json::Map::new();
        v.insert("name".into(), json!("T"));
        let (id, _) = create(&mut c, "t", "things", &v).unwrap();
        assert_eq!(edits(&c, id), 0, "a fresh row is not an edit");
        let mut v = serde_json::Map::new();
        v.insert("name".into(), json!("T2"));
        update(&mut c, "t", "things", id, None, &v).unwrap();
        assert_eq!(edits(&c, id), 1);
        // no-op update (same value) does not count
        update(&mut c, "t", "things", id, None, &v).unwrap();
        assert_eq!(edits(&c, id), 1);
        // the counter itself is read-only
        let mut v = serde_json::Map::new();
        v.insert("edit_count".into(), json!(99));
        assert!(update(&mut c, "t", "things", id, None, &v).is_err());
        assert_eq!(edits(&c, id), 1);
    }

    #[test]
    fn every_entity_carries_the_read_only_xray_field() {
        crate::test_support::init();
        let e = crate::schema::registry().get("things").unwrap();
        let f = e.field("edit_count").expect("edit_count field injected");
        assert!(f.xray, "record-keeping field stays out of the default views");
        assert!(!f.editable, "the counter is kernel-managed");
        assert_eq!(f.col, Some("edit_count"));
    }
}
