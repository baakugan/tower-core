//! Saved views: the only place that writes the `views` table (besides migrations and option renames in
//! `write::rename_in_views`). Positions are dense per entity (0..n, migration 010); create / delete /
//! reorder / rename are audited under the pseudo-entity `_views` and reverted by `write::undo`. Config / type
//! edits are not audited — the ⚙ panel saves them debounced on every click (UI state, not business data).
//!
//! Private views (ADR 0010): `owner = NULL` is shared, `owner = <user>` is visible to that user only. Every read
//! goes through `list` (viewer filter); update / delete go through `check_owner`. Positions are dense per owner
//! scope — the shared views of an entity have their own 0..n, each user's private views theirs.

use crate::now;
use crate::schema::registry;
use crate::write::{audit_pub, new_batch};
use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

/// Audit-log entity of view writes (never a registry entity).
pub const VIEWS: &str = "_views";

fn check_entity(entity: &str) -> Result<()> {
    registry().get(entity).ok_or_else(|| anyhow!("unknown entity {entity}"))?;
    Ok(())
}

/// Ids of one owner scope of an entity (`owner` None = the shared views), in position order.
fn ids_of(tx: &Connection, entity: &str, owner: Option<&str>) -> Result<Vec<i64>> {
    let mut st = tx.prepare("SELECT id FROM views WHERE entity = ? AND owner IS ? ORDER BY position, id")?;
    let r = st.query_map(params![entity, owner], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(r)
}

/// (entity, owner) of a view the `user` may see; a foreign private view answers exactly like a missing one.
pub fn check_owner(c: &Connection, id: i64, user: &str) -> Result<(String, Option<String>)> {
    let row: Option<(String, Option<String>)> =
        c.query_row("SELECT entity, owner FROM views WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    match row {
        Some((e, o)) if o.as_deref().is_none_or(|o| o == user) => Ok((e, o)),
        _ => bail!("view {id} not found"),
    }
}

/// Every view `viewer` may see (None = all, for maintenance like the bench): shared ones first, then the
/// viewer's private ones, each in position order. The `/api/meta.views` shape.
pub fn list(c: &Connection, viewer: Option<&str>) -> Result<Vec<Value>> {
    let mut st = c.prepare(
        "SELECT id, entity, name, type, position, config, import_note, version, owner FROM views
         WHERE ?1 IS NULL OR owner IS NULL OR owner = ?1 ORDER BY entity, owner IS NOT NULL, position, id",
    )?;
    let rows = st.query_map([viewer], |r| {
        Ok(json!({
            "id": r.get::<_, i64>(0)?, "entity": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?,
            "type": r.get::<_, String>(3)?, "position": r.get::<_, i64>(4)?,
            "config": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or(json!({})),
            "note": r.get::<_, Option<String>>(6)?, "version": r.get::<_, i64>(7)?, "owner": r.get::<_, Option<String>>(8)?,
        }))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Apply an id order to every owner scope those ids belong to (`merged_order` per scope); ids of other
/// entities are ignored. `only_for` Some(user) = the shared scope + that user's (a request); None = every
/// scope the ids belong to (undo). Returns the scopes' (old, new) orders concatenated.
fn apply_order(tx: &Connection, entity: &str, ids: &[i64], only_for: Option<&str>) -> Result<(Vec<i64>, Vec<i64>)> {
    let mut scopes: Vec<Option<String>> = vec![None];
    if let Some(u) = only_for {
        scopes.push(Some(u.to_string()));
    } else {
        for id in ids {
            let o: Option<Option<String>> =
                tx.query_row("SELECT owner FROM views WHERE id = ? AND entity = ?", params![id, entity], |r| r.get(0)).optional()?;
            if let Some(Some(o)) = o {
                if !scopes.contains(&Some(o.clone())) {
                    scopes.push(Some(o));
                }
            }
        }
    }
    let (mut old, mut new) = (Vec::new(), Vec::new());
    for sc in &scopes {
        let cur = ids_of(tx, entity, sc.as_deref())?;
        let next = merged_order(&cur, ids);
        renumber(tx, &next)?;
        old.extend(cur);
        new.extend(next);
    }
    Ok((old, new))
}

/// Write positions 0..n in the given order (ids of one entity).
fn renumber(tx: &Connection, ids: &[i64]) -> Result<()> {
    for (i, id) in ids.iter().enumerate() {
        tx.execute("UPDATE views SET position = ? WHERE id = ?", params![i as i64, id])?;
    }
    Ok(())
}

/// `ids` first in the given order, every other view of the entity keeps its relative order after them.
/// Unknown / foreign ids are ignored (same rule as `write::reorder_options`).
fn merged_order(cur: &[i64], ids: &[i64]) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::with_capacity(cur.len());
    for id in ids {
        if cur.contains(id) && !out.contains(id) {
            out.push(*id);
        }
    }
    let rest: Vec<i64> = cur.iter().copied().filter(|id| !out.contains(id)).collect();
    out.extend(rest);
    out
}

fn row_json(tx: &Connection, id: i64) -> Result<Option<Value>> {
    Ok(tx
        .query_row(
            "SELECT entity, name, type, position, config, notion_view_id, import_note, created_at, owner FROM views WHERE id = ?",
            [id],
            |r| {
                Ok(json!({
                    "id": id, "entity": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "type": r.get::<_, String>(2)?,
                    "position": r.get::<_, i64>(3)?, "config": r.get::<_, String>(4)?, "notion_view_id": r.get::<_, Option<String>>(5)?,
                    "import_note": r.get::<_, Option<String>>(6)?, "created_at": r.get::<_, String>(7)?,
                    "owner": r.get::<_, Option<String>>(8)?,
                }))
            },
        )
        .optional()?)
}

/// Insert a view at `at` (None = last) of its owner scope; later views shift down. Returns the new id.
fn insert_at(tx: &Connection, entity: &str, name: &str, vtype: &str, config: &str, at: Option<usize>, owner: Option<&str>) -> Result<i64> {
    let mut seq = ids_of(tx, entity, owner)?;
    tx.execute(
        "INSERT INTO views (entity, name, type, position, config, created_at, updated_at, owner) VALUES (?,?,?,?,?,?,?,?)",
        params![entity, name, vtype, seq.len() as i64, config, now(), now(), owner],
    )?;
    let id = tx.last_insert_rowid();
    seq.insert(at.unwrap_or(seq.len()).min(seq.len()), id);
    renumber(tx, &seq)?;
    Ok(id)
}

/// Create a view (`at` None = append to its scope; `owner` Some = private to that user). Audited; returns (id, batch).
#[allow(clippy::too_many_arguments)]
pub fn create(c: &mut Connection, actor: &str, entity: &str, name: &str, vtype: &str, config: &Value, at: Option<usize>, owner: Option<&str>) -> Result<(i64, i64)> {
    check_entity(entity)?;
    let name = name.trim();
    if name.is_empty() {
        bail!("name required");
    }
    let tx = c.transaction()?;
    let batch = new_batch(&tx, actor, &format!("Ansicht „{name}“ angelegt"))?;
    let id = insert_at(&tx, entity, name, vtype, &config.to_string(), at, owner)?;
    audit_pub(&tx, batch, actor, VIEWS, id, "create", Some(entity), &Value::Null, &row_json(&tx, id)?.unwrap_or_default())?;
    tx.commit()?;
    Ok((id, batch))
}

/// Change name / type / config (any subset) of a view `user` may see. Config / type edits are not audited (see
/// module doc); a rename is audited under `_views` and returns its batch so undo restores the old name.
pub fn update(c: &mut Connection, user: &str, id: i64, name: Option<&str>, vtype: Option<&str>, config: Option<&Value>) -> Result<Option<i64>> {
    let tx = c.transaction()?;
    let (entity, _) = check_owner(&tx, id, user)?;
    let old_name: String = tx.query_row("SELECT name FROM views WHERE id = ?", [id], |r| r.get(0))?;
    let mut batch = None;
    if let Some(n) = name.map(str::trim) {
        if n.is_empty() {
            bail!("name required");
        }
        if n != old_name {
            let b = new_batch(&tx, user, &format!("Ansicht „{n}“ umbenannt"))?;
            audit_pub(&tx, b, user, VIEWS, id, "update", Some(&entity), &json!({"name": old_name}), &json!({"name": n}))?;
            tx.execute("UPDATE views SET name = ? WHERE id = ?", params![n, id])?;
            batch = Some(b);
        }
    }
    if let Some(t) = vtype {
        tx.execute("UPDATE views SET type = ? WHERE id = ?", params![t, id])?;
    }
    if let Some(cfg) = config {
        tx.execute("UPDATE views SET config = ? WHERE id = ?", params![cfg.to_string(), id])?;
    }
    tx.execute("UPDATE views SET version = version + 1, updated_at = ? WHERE id = ?", params![now(), id])?;
    tx.commit()?;
    Ok(batch)
}

/// Delete a view `actor` may see (never an entity's last shared one). Audited with the full row, so undo
/// restores it in place. Returns (entity, batch).
pub fn delete(c: &mut Connection, actor: &str, id: i64) -> Result<(String, i64)> {
    let tx = c.transaction()?;
    let (entity, owner) = check_owner(&tx, id, actor)?;
    let row = row_json(&tx, id)?.ok_or_else(|| anyhow!("view {id} not found"))?;
    let mut seq = ids_of(&tx, &entity, owner.as_deref())?;
    if owner.is_none() && seq.len() <= 1 {
        bail!("Die letzte Ansicht einer Datenbank kann nicht gelöscht werden");
    }
    let batch = new_batch(&tx, actor, &format!("Ansicht „{}“ gelöscht", row["name"].as_str().unwrap_or_default()))?;
    tx.execute("DELETE FROM views WHERE id = ?", [id])?;
    seq.retain(|x| *x != id);
    renumber(&tx, &seq)?;
    audit_pub(&tx, batch, actor, VIEWS, id, "delete", Some(&entity), &row, &Value::Null)?;
    tx.commit()?;
    Ok((entity, batch))
}

/// Set an entity's view order in one transaction: the shared views and `actor`'s private views, each scope
/// on its own (see `merged_order`; no cross-scope moves, other users' private ids are ignored). Audited.
pub fn reorder(c: &mut Connection, actor: &str, entity: &str, ids: &[i64]) -> Result<i64> {
    check_entity(entity)?;
    let tx = c.transaction()?;
    let batch = new_batch(&tx, actor, "Ansichten umsortiert")?;
    let (cur, next) = apply_order(&tx, entity, ids, Some(actor))?;
    audit_pub(&tx, batch, actor, VIEWS, 0, "order", Some(entity), &json!(cur), &json!(next))?;
    tx.commit()?;
    Ok(batch)
}

/// Revert one audited view write inside `write::undo`'s transaction. Returns whether anything changed.
pub(crate) fn undo_entry(tx: &Transaction, batch: i64, actor: &str, id: i64, action: &str, entity: &str, old: &Value, new: &Value) -> Result<bool> {
    match action {
        "create" => {
            if tx.execute("DELETE FROM views WHERE id = ?", [id])? == 0 {
                return Ok(false);
            }
            renumber(tx, &ids_of(tx, entity, new["owner"].as_str())?)?;
            audit_pub(tx, batch, actor, VIEWS, id, "delete", Some(entity), new, &Value::Null)?;
            Ok(true)
        }
        "delete" => {
            // restore under the old id when it is still free (links `#v=<id>` keep working), at its old place
            let free = tx.query_row("SELECT 1 FROM views WHERE id = ?", [id], |_| Ok(())).optional()?.is_none();
            let owner = old["owner"].as_str();
            let mut seq = ids_of(tx, entity, owner)?;
            tx.execute(
                "INSERT INTO views (id, entity, name, type, position, config, notion_view_id, import_note, created_at, updated_at, owner) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    if free { Some(id) } else { None },
                    entity,
                    old["name"].as_str().unwrap_or("Ansicht"),
                    old["type"].as_str().unwrap_or("table"),
                    seq.len() as i64,
                    old["config"].as_str().unwrap_or("{}"),
                    old["notion_view_id"].as_str(),
                    old["import_note"].as_str(),
                    old["created_at"].as_str().unwrap_or_default(),
                    now(),
                    owner
                ],
            )?;
            let nid = tx.last_insert_rowid();
            let at = old["position"].as_i64().unwrap_or(seq.len() as i64).clamp(0, seq.len() as i64) as usize;
            seq.insert(at, nid);
            renumber(tx, &seq)?;
            audit_pub(tx, batch, actor, VIEWS, nid, "create", Some(entity), &Value::Null, old)?;
            Ok(true)
        }
        "update" => {
            // view rename: `old` / `new` carry {"name": …}
            let Some(old_name) = old["name"].as_str() else { return Ok(false); };
            if tx.execute("UPDATE views SET name = ?, version = version + 1, updated_at = ? WHERE id = ?", params![old_name, now(), id])? == 0 {
                return Ok(false);
            }
            audit_pub(tx, batch, actor, VIEWS, id, "update", Some(entity), new, old)?;
            Ok(true)
        }
        "order" => {
            // `old` = every scope's order concatenated (pre-0010 entries: the shared order only)
            let ids: Vec<i64> = serde_json::from_value(old.clone()).unwrap_or_default();
            let (cur, next) = apply_order(tx, entity, &ids, None)?;
            audit_pub(tx, batch, actor, VIEWS, 0, "order", Some(entity), &json!(cur), &json!(next))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::undo;

    fn names(c: &Connection, e: &str) -> Vec<String> {
        let mut st = c.prepare("SELECT name || ':' || position FROM views WHERE entity = ? AND owner IS NULL ORDER BY position, id").unwrap();
        st.query_map([e], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    #[test]
    fn create_reorder_delete_undo() {
        crate::test_support::init();
        let mut c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        c.execute("DELETE FROM views", []).unwrap();
        let cfg = json!({"columns": []});
        let (a, _) = create(&mut c, "t", "things", "A", "table", &cfg, None, None).unwrap();
        let (b, _) = create(&mut c, "t", "things", "B", "table", &cfg, None, None).unwrap();
        let (cc, _) = create(&mut c, "t", "things", "C", "gallery", &cfg, Some(0), None).unwrap();
        assert_eq!(names(&c, "things"), ["C:0", "A:1", "B:2"]);
        assert!(create(&mut c, "t", "nope", "X", "table", &cfg, None, None).is_err());

        // partial list: named first, rest keep their order; foreign ids ignored
        let ob = reorder(&mut c, "t", "things", &[b, 999]).unwrap();
        assert_eq!(names(&c, "things"), ["B:0", "C:1", "A:2"]);
        undo(&mut c, "t", ob).unwrap();
        assert_eq!(names(&c, "things"), ["C:0", "A:1", "B:2"]);

        // delete in the middle, undo restores same id at the same place with its config
        c.execute("UPDATE views SET config = '{\"wrap\":true}' WHERE id = ?", [a]).unwrap();
        let (ent, db) = delete(&mut c, "t", a).unwrap();
        assert_eq!(ent, "things");
        assert_eq!(names(&c, "things"), ["C:0", "B:1"]);
        let touched = undo(&mut c, "t", db).unwrap();
        assert_eq!(touched, vec![(VIEWS.to_string(), a)]);
        assert_eq!(names(&c, "things"), ["C:0", "A:1", "B:2"]);
        let cfg_a: String = c.query_row("SELECT config FROM views WHERE id = ?", [a], |r| r.get(0)).unwrap();
        assert_eq!(cfg_a, "{\"wrap\":true}");

        // the last view of an entity is never deleted
        delete(&mut c, "t", a).unwrap();
        delete(&mut c, "t", b).unwrap();
        assert!(delete(&mut c, "t", cc).is_err());
    }

    fn mine(c: &Connection, e: &str, u: &str) -> Vec<String> {
        list(c, Some(u)).unwrap().into_iter().filter(|v| v["entity"] == e && v["owner"] == u)
            .map(|v| format!("{}:{}", v["name"].as_str().unwrap(), v["position"])).collect()
    }

    #[test]
    fn private_views_scoped_per_owner() {
        crate::test_support::init();
        let mut c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        c.execute("DELETE FROM views", []).unwrap();
        let cfg = json!({});
        let (s1, _) = create(&mut c, "philip", "things", "S1", "table", &cfg, None, None).unwrap();
        let (s2, _) = create(&mut c, "philip", "things", "S2", "table", &cfg, None, None).unwrap();
        let (p1, _) = create(&mut c, "philip", "things", "P1", "table", &cfg, None, Some("philip")).unwrap();
        let (p2, pb) = create(&mut c, "philip", "things", "P2", "table", &cfg, None, Some("philip")).unwrap();
        let (a1, _) = create(&mut c, "artur", "things", "A1", "table", &cfg, None, Some("artur")).unwrap();
        // dense per scope; each viewer sees shared first, then only their own
        assert_eq!(names(&c, "things"), ["S1:0", "S2:1"]);
        assert_eq!(mine(&c, "things", "philip"), ["P1:0", "P2:1"]);
        assert_eq!(mine(&c, "things", "artur"), ["A1:0"]);
        let seen: Vec<i64> = list(&c, Some("philip")).unwrap().iter().map(|v| v["id"].as_i64().unwrap()).collect();
        assert_eq!(seen, [s1, s2, p1, p2]);
        assert_eq!(list(&c, None).unwrap().len(), 5);

        // nobody edits / deletes a foreign private view by id
        assert!(update(&mut c, "artur", p1, Some("x"), None, None).unwrap_err().to_string().contains("not found"));
        assert!(delete(&mut c, "artur", p1).is_err());
        let rb = update(&mut c, "philip", p1, Some("P1b"), None, None).unwrap().unwrap();
        assert_eq!(mine(&c, "things", "philip"), ["P1b:0", "P2:1"]);
        undo(&mut c, "philip", rb).unwrap();
        assert_eq!(mine(&c, "things", "philip"), ["P1:0", "P2:1"]);
        let _ = update(&mut c, "philip", p1, Some("P1b"), None, None).unwrap();

        // reorder: both own scopes at once, artur's id ignored, no cross-scope move
        let ob = reorder(&mut c, "philip", "things", &[p2, s2, a1, p1, s1]).unwrap();
        assert_eq!(names(&c, "things"), ["S2:0", "S1:1"]);
        assert_eq!(mine(&c, "things", "philip"), ["P2:0", "P1b:1"]);
        assert_eq!(mine(&c, "things", "artur"), ["A1:0"]);
        undo(&mut c, "artur", ob).unwrap();
        assert_eq!(names(&c, "things"), ["S1:0", "S2:1"]);
        assert_eq!(mine(&c, "things", "philip"), ["P1b:0", "P2:1"]);

        // delete + undo restores the private view in its own scope; undo of create removes it again
        let (_, db) = delete(&mut c, "philip", p1).unwrap();
        assert_eq!(mine(&c, "things", "philip"), ["P2:0"]);
        undo(&mut c, "philip", db).unwrap();
        assert_eq!(mine(&c, "things", "philip"), ["P1b:0", "P2:1"]);
        undo(&mut c, "philip", pb).unwrap();
        assert_eq!(mine(&c, "things", "philip"), ["P1b:0"]);

        // the last SHARED view stays; private views never count toward it
        delete(&mut c, "philip", s1).unwrap();
        assert!(delete(&mut c, "philip", s2).is_err());
        delete(&mut c, "philip", p1).unwrap();
    }

    #[test]
    fn undo_create_removes_view() {
        crate::test_support::init();
        let mut c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        let before = names(&c, "things").len();
        let (_, batch) = create(&mut c, "t", "things", "Neu", "table", &json!({}), None, None).unwrap();
        assert_eq!(names(&c, "things").len(), before + 1);
        undo(&mut c, "t", batch).unwrap();
        assert_eq!(names(&c, "things").len(), before);
    }
}
