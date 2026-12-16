//! tower-mcp — the kernel's MCP server (ADR 0016, second-app plan step 4): newline-delimited JSON-RPC 2.0 on
//! stdin/stdout (MCP stdio transport), hand-rolled — `initialize`, `tools/list`, `tools/call`, `ping`. Nothing but
//! JSON goes to stdout; diagnostics go to stderr. No network listener.
//!
//! Env (prefix = the app's, `tower_core::app`, e.g. `APP`):
//! - `<prefix>_MCP_ROLE`  = `reader` (default) | `writer` — writer adds the writing tools.
//! - `<prefix>_MCP_ACTOR` = audit-log actor, e.g. `mcp:default` (default `mcp:<role>`).
//! - `<prefix>_DATA`      = data dir (default: found next to the binary, like the server).
//! - `<prefix>_DB`        = database file (default `<data>/<App::db_file>`).
//!
//! The kernel's tools ([`core_tools`]: list_databases, find, get, history, create, update, attach) work on any registry;
//! an app adds its domain module's and feature modules' `Module::mcp_tools()` and fixes the `tools/list` order.
//! The app's wording (server instructions, the database list) comes from [`McpTexts`] ([`set_texts`]).
//! Every write goes through `tower_core::write`, i.e. the same version check, audit log and undo batches as the
//! web UI.

use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::OnceLock;
use tower_core::query::{self, FilterNode, Query, ViewConfig};
use tower_core::write::Conflict;
use tower_core::module::{McpTool, ToolCtx};
use tower_core::{Db, Kind, load_options, registry};
use tower_files::Store;
use rusqlite::OptionalExtension;

const PROTOCOL: &str = "2025-06-18";

/// The app's wording in tool definitions and the `initialize` reply.
#[derive(Clone, Copy, Debug)]
pub struct McpTexts {
    /// `initialize.instructions`.
    pub instructions: &'static str,
    /// Description of `list_databases`.
    pub list_databases: &'static str,
    /// Lead of the `find` description (the kernel appends the filter grammar).
    pub find: &'static str,
    /// Description of `find.query`.
    pub find_query: &'static str,
    /// Description of `get`.
    pub get: &'static str,
}

/// Neutral wording for an app that sets none.
pub const DEFAULT_TEXTS: McpTexts = McpTexts {
    instructions: "Start with list_databases to learn field keys and option values.",
    list_databases: "List the databases with every field: key, label, kind, editable, and the allowed options of select/status fields. Call this first to learn field keys and option values for find filters and writes.",
    find: "Find rows. Without `database`: global text search over all databases. With `database`: rows of that database, optionally text-searched, filtered and sorted. `fields`: a list of field keys to return per row — without it only a default column set comes back, so pass the fields you need when checking a field the default hides.",
    find_query: "free text (title, text fields, note body)",
    get: "One row with every field, its Markdown page body (note_md), the version needed for update, local image file paths and the latest audit-log entries for the row. Pipette tokens (ADR 0021): `@<app>/<database>:<id> \"title\"` → get {database, id} on the MCP server named <app>; `@<app>/<database>:<id>.<field>:\"value\"` = that field of that row.",
};

static TEXTS: OnceLock<McpTexts> = OnceLock::new();

/// Set the app's wording (first call wins).
pub fn set_texts(t: McpTexts) {
    let _ = TEXTS.set(t);
}

fn texts() -> &'static McpTexts {
    TEXTS.get().unwrap_or(&DEFAULT_TEXTS)
}

/// The data dir (`<prefix>_DATA`, else next to the binary) — see `tower_core::app::data_dir`.
pub fn data_dir() -> PathBuf {
    tower_core::app::data_dir()
}

pub struct Server {
    pub db: Db,
    pub data: PathBuf,
    pub writer: bool,
    pub actor: String,
    /// Every tool, in `tools/list` order (the app fixes it). Listed/callable per role.
    pub tools: Vec<McpTool>,
}

/// The kernel's tools, in their relative `tools/list` order.
pub fn core_tools() -> Vec<McpTool> {
    vec![
        McpTool { name: "list_databases", writer: false, def: def_list_databases, call: |c, _| Core::of(c).list_databases() },
        McpTool { name: "find", writer: false, def: def_find, call: |c, a| Core::of(c).find(a) },
        McpTool { name: "get", writer: false, def: def_get, call: |c, a| Core::of(c).get(a) },
        McpTool { name: "history", writer: false, def: def_history, call: |c, a| Core::of(c).history(a) },
        McpTool { name: "create", writer: true, def: def_create, call: call_create },
        McpTool { name: "update", writer: true, def: def_update, call: call_update },
        McpTool { name: "attach", writer: true, def: def_attach, call: call_attach },
    ]
}

/// `tools` sorted by `names`; tools not named keep their relative order after the named ones.
pub fn ordered(mut tools: Vec<McpTool>, names: &[&str]) -> Vec<McpTool> {
    tools.sort_by_key(|t| names.iter().position(|n| *n == t.name).unwrap_or(names.len()));
    tools
}

/// Local file paths (originals + 640 px thumbnails) of one row's images, in display order — for app tools
/// (e.g. an app's `images` tool). `ekey` must own an image table.
pub fn row_images(x: &ToolCtx, ekey: &str, id: i64) -> Result<Value> {
    Core::of(x).images(ekey, id)
}

pub fn tool(name: &str, desc: &str, schema: Value) -> Value {
    json!({"name": name, "description": desc, "inputSchema": schema})
}

/// `enum` of the `database` argument: every registry entity key.
fn db_enum() -> Value {
    json!(registry().entities.iter().map(|e| e.key).collect::<Vec<_>>())
}

// ── core tools: the definitions (JSON schema) ───────────────────────────────

fn def_list_databases() -> Value {
    tool(
        "list_databases",
        texts().list_databases,
        json!({"type": "object", "properties": {}}),
    )
}

/// plain Levenshtein distance (small strings: field keys/labels)
fn levenshtein(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

fn field_hints(e: &'static tower_core::Entity) -> String {
    let names: Vec<String> = e
        .fields
        .iter()
        .map(|x| if x.label == x.key { x.key.to_string() } else { format!("{}=\"{}\"", x.key, x.label) })
        .collect();
    format!("Field keys of {} (key=\"label\"): {}. Field names are English keys — never pass the German label.", e.key, names.join(", "))
}

fn def_find() -> Value {
    tool(
        "find",
        &format!("{}{}", texts().find, " Filter = one condition {field, cmp, value} or a group {op: \"and\"|\"or\", items: [...]}. cmp by kind — text: contains, not_contains, eq, neq, starts; number/money: eq, neq, gt, gte, lt, lte; select/status: is_any, is_none (value = list of option names); multi: has_any; checkbox: eq (true/false); date: on, before, after, on_or_before, on_or_after (YYYY-MM-DD) or relative (value: today, this_week, last_week, this_month, last_month, this_year, past_7_days, past_30_days, next_7_days, ...); relation: rel_has (ids), contains (title text); any kind: empty, not_empty. Returns id, version, title and the requested fields."),
        json!({"type": "object", "properties": {
            "database": {"type": "string", "enum": db_enum()},
            "view": {"type": "integer", "description": "id of a saved view (pipette token `@<app>/view:<id>`): its database, filter, sort and columns; filter/sort/fields given here refine it"},
            "query": {"type": "string", "description": texts().find_query},
            "filter": {"type": "object"},
            "sort": {"type": "array", "items": {"type": "object", "properties": {"field": {"type": "string"}, "dir": {"type": "string", "enum": ["asc", "desc"]}}, "required": ["field"]}},
            "fields": {"type": "array", "items": {"type": "string"}, "description": "field keys to return (default: the first 8)"},
            "limit": {"type": "integer", "description": "default 25, max 200"}
        }}),
    )
}

fn def_get() -> Value {
    tool(
        "get",
        texts().get,
        json!({"type": "object", "properties": {
            "database": {"type": "string", "enum": db_enum()},
            "id": {"type": "integer"}
        }, "required": ["database", "id"]}),
    )
}

fn def_history() -> Value {
    tool(
        "history",
        "Recent audit-log entries (who changed what, when), newest first. Optional database / id narrow it down; actor filters e.g. 'mcp:default'.",
        json!({"type": "object", "properties": {
            "database": {"type": "string", "enum": db_enum()},
            "id": {"type": "integer"},
            "actor": {"type": "string"},
            "limit": {"type": "integer", "description": "default 20, max 200"}
        }}),
    )
}

fn def_create() -> Value {
    tool(
        "create",
        "Create one row. `values` maps field keys (see list_databases) to values: text/select/status as strings, multi as string lists, phone as one number or a list of numbers (stored one per line), numbers/money as numbers, dates as YYYY-MM-DD, relations as id or id list; `_note` sets the Markdown page body. Logged in the audit log under your actor; undo from the web UI.",
        json!({"type": "object", "properties": {
            "database": {"type": "string", "enum": db_enum()},
            "values": {"type": "object"}
        }, "required": ["database", "values"]}),
    )
}

fn def_update() -> Value {
    tool(
        "update",
        "Change fields of one row. Pass the `version` from get/find: if someone changed the row meanwhile the update is refused as a conflict (re-read, then retry). `changes` uses the same value shapes as create; `_note` replaces the page body. Only changed fields are written and logged.",
        json!({"type": "object", "properties": {
            "database": {"type": "string", "enum": db_enum()},
            "id": {"type": "integer"},
            "version": {"type": "integer"},
            "changes": {"type": "object"}
        }, "required": ["database", "id", "changes"]}),
    )
}

fn def_attach() -> Value {
    tool(
        "attach",
        "Attach a local file (PDF, image, mail, any type) as a document on one row of any database — the same documents strip as the record page. Stored once by content hash; the same file on the same row again is a no-op. Logged in the audit log; undo from the web UI.",
        json!({"type": "object", "properties": {
            "database": {"type": "string", "enum": db_enum()},
            "id": {"type": "integer"},
            "path": {"type": "string", "description": "absolute path of the file"},
            "name": {"type": "string", "description": "display name; defaults to the file name"}
        }, "required": ["database", "id", "path"]}),
    )
}

fn entity(a: &Value) -> Result<&'static tower_core::Entity> {
    let k = a["database"].as_str().ok_or_else(|| anyhow!("database required"))?;
    registry().get(k).ok_or_else(|| anyhow!("unknown database {k}"))
}

pub fn id_arg(a: &Value, k: &str) -> Result<i64> {
    a[k].as_i64().ok_or_else(|| anyhow!("{k} (integer) required"))
}

fn limit(a: &Value, def: i64) -> usize {
    a["limit"].as_i64().unwrap_or(def).clamp(1, 200) as usize
}

// ── core tools: the handlers ────────────────────────────────────────────────

fn call_create(x: &ToolCtx, a: &Value) -> Result<Value> {
    let e = entity(a)?;
    let values = a["values"].as_object().cloned().ok_or_else(|| anyhow!("values (object) required"))?;
    let (id, batch) = x.db.write(|c| tower_core::write::create(c, x.actor, e.key, &values))?;
    let row = x.db.read(|c| query::get_row(c, e, id))?;
    Ok(json!({"id": id, "batch": batch, "version": row.as_ref().and_then(|r| r.get("version").cloned()), "title": row.as_ref().and_then(|r| r.get("title").cloned())}))
}

fn call_update(x: &ToolCtx, a: &Value) -> Result<Value> {
    let e = entity(a)?;
    let id = id_arg(a, "id")?;
    let changes = a["changes"].as_object().cloned().ok_or_else(|| anyhow!("changes (object) required"))?;
    let (v, batch) = x.db.write(|c| tower_core::write::update(c, x.actor, e.key, id, a["version"].as_i64(), &changes))?;
    Ok(json!({"id": id, "version": v, "batch": batch}))
}

fn call_attach(x: &ToolCtx, a: &Value) -> Result<Value> {
    let e = entity(a)?;
    let id = id_arg(a, "id")?;
    let path = a["path"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| anyhow!("path required (absolute path of the file)"))?;
    let bytes = std::fs::read(path).map_err(|err| anyhow!("cannot read {path}: {err}"))?;
    if bytes.is_empty() {
        bail!("file is empty (0 bytes): {path}");
    }
    let fname = std::path::Path::new(path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string());
    let name: String = a["name"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&fname).chars().filter(|c| !c.is_control()).take(200).collect();
    let store = Store::new(x.data);
    x.db.write(|c| {
        let table = e.table;
        let live: Option<Option<String>> = c.query_row(&format!("SELECT deleted_at FROM {table} WHERE id = ?"), [id], |r| r.get(0)).optional()?;
        match live {
            None => bail!("{} #{id} not found", e.singular),
            Some(Some(_)) => bail!("{} #{id} is in the trash", e.singular),
            Some(None) => {}
        }
        let stored = store.put_document(c, &bytes, Some(&name))?;
        let tx = c.transaction()?;
        let existing: Option<i64> = tx
            .query_row("SELECT id FROM documents WHERE entity = ? AND row_id = ? AND file_id = ? AND deleted_at IS NULL", rusqlite::params![e.key, id, stored.id], |r| r.get(0))
            .optional()?;
        if let Some(doc) = existing {
            return Ok(json!({"database": e.key, "id": id, "document": doc, "deduped": true, "batch": null, "file": stored.sha}));
        }
        let batch = tower_core::write::new_batch(&tx, x.actor, &format!("document {} #{id}", e.key))?;
        let doc = tower_core::write::add_document(&tx, batch, x.actor, e.key, id, stored.id, &name)?;
        tx.commit()?;
        Ok(json!({"database": e.key, "id": id, "document": doc, "deduped": false, "batch": batch, "file": stored.sha, "name": name}))
    })
}

/// Live documents of one row (any entity), with local file paths — `get` returns them like images.
fn row_documents(db: &Db, store: &Store, ekey: &str, id: i64) -> Result<Value> {
    let docs = db.read(|c| {
        let mut s = c.prepare(
            "SELECT d.id, d.name, f.sha256, f.ext, f.bytes, d.created_at FROM documents d JOIN files f ON f.id = d.file_id \
             WHERE d.entity = ? AND d.row_id = ? AND d.deleted_at IS NULL ORDER BY d.position, d.id",
        )?;
        let v = s
            .query_map(rusqlite::params![ekey, id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?, r.get::<_, String>(5)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    })?;
    Ok(json!(docs
        .iter()
        .map(|(did, name, sha, ext, bytes, created)| json!({"id": did, "name": name, "path": store.original_path(sha, ext).display().to_string(), "bytes": bytes, "created": created}))
        .collect::<Vec<_>>()))
}

/// The read side of the core tools, over one tool call's context.
struct Core<'a> {
    db: &'a Db,
    store: Store,
}

impl<'a> Core<'a> {
    fn of(c: &ToolCtx<'a>) -> Self {
        Core { db: c.db, store: Store::new(c.data) }
    }

    fn list_databases(&self) -> Result<Value> {
        let opts = self.db.read(load_options)?;
        let dbs: Vec<Value> = registry()
            .entities
            .iter()
            .map(|e| {
                let fields: Vec<Value> = e
                    .fields
                    .iter()
                    .filter(|f| f.kind != Kind::Image)
                    .map(|f| {
                        let mut j = json!({"key": f.key, "label": f.label, "kind": f.kind, "editable": f.editable});
                        if let Some(r) = &f.rel {
                            j["target"] = json!(r.target);
                            j["many"] = json!(r.many);
                        }
                        if let Some(p) = f.prefix {
                            j["prefix"] = json!(p);
                        }
                        let src = f.options_from.map(|(e, f)| format!("{e}.{f}")).unwrap_or_else(|| format!("{}.{}", e.key, f.key));
                        if let Some(o) = opts.get(&src) {
                            j["options"] = json!(o.iter().map(|o| o.name.as_str()).collect::<Vec<_>>());
                        }
                        j
                    })
                    .collect();
                json!({"key": e.key, "label": e.label, "singular": e.singular, "fields": fields})
            })
            .collect();
        Ok(json!(dbs))
    }

    fn find(&self, a: &Value) -> Result<Value> {
        let text = a["query"].as_str().unwrap_or("").trim().to_string();
        let lim = limit(a, 25);
        if a["database"].is_null() && a["view"].is_null() {
            if text.len() < 2 {
                bail!("give a database, or a query of at least 2 characters");
            }
            let hits = self.db.read(|c| query::search(c, &text, lim))?;
            let hits: Vec<Value> = hits.into_iter().map(|mut h| {
                h.as_object_mut().map(|m| m.remove("cover"));
                h
            }).collect();
            return Ok(json!({"hits": hits}));
        }
        // a saved view (pipette token `@<app>/view:<id>`): its entity, filter, sorts and columns are the base;
        // the caller's filter is ANDed on top, its sort / fields replace the view's
        let view = match a["view"].as_i64() {
            Some(vid) => Some(self.db.read(|c| {
                Ok(c.query_row("SELECT entity, name, config FROM views WHERE id = ?", [vid], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                })
                .optional()?)
            })?.ok_or_else(|| anyhow!("view {vid} not found"))?),
            None => None,
        };
        let e = match &view {
            Some((ek, ..)) => {
                if a["database"].as_str().is_some_and(|d| d != ek) {
                    bail!("view {} belongs to database {ek}", a["view"]);
                }
                registry().get(ek).ok_or_else(|| anyhow!("view {} has unknown database {ek}", a["view"]))?
            }
            None => entity(a)?,
        };
        let mut cfg = json!({});
        if let Some((_, _, vc)) = &view {
            let vc: Value = serde_json::from_str(vc).unwrap_or(json!({}));
            for k in ["filter", "sorts", "columns"] {
                if !vc[k].is_null() {
                    cfg[k] = vc[k].clone();
                }
            }
        }
        // the default 8 columns may hide the field the caller is after — tell it what exists,
        // so a follow-up find with an explicit fields list is one call, not a guessing game
        let hint = field_hints(e);
        if !a["filter"].is_null() {
            cfg["filter"] = match cfg["filter"].take() {
                Value::Null => a["filter"].clone(),
                base => json!({"op": "and", "items": [base, a["filter"].clone()]}),
            };
        }
        if !a["sort"].is_null() {
            cfg["sorts"] = a["sort"].clone();
        }
        if let Some(fs) = a["fields"].as_array() {
            for f in fs {
                let k = f.as_str().unwrap_or("");
                if e.field(k).is_none() {
                    // help the caller self-correct: offer the closest field keys (keys are English,
                    // labels German — a German label passed as a key fuzzy-matches against labels)
                    let mut scored: Vec<(usize, &str)> = e
                        .fields
                        .iter()
                        .flat_map(|x| {
                            let mut s = vec![levenshtein(k, x.key)];
                            if !x.label.eq_ignore_ascii_case(x.key) {
                                s.push(levenshtein(&k.to_lowercase(), &x.label.to_lowercase()));
                            }
                            // substring / token containment: semantic guesses like "kontakt" or
                            // "contact_person" land even when the edit distance is too large
                            let (kl, ll) = (k.to_lowercase(), x.label.to_lowercase());
                            if kl.len() >= 4 && (kl.contains(&ll) || ll.contains(&kl)) {
                                s.push(1);
                            }
                            for tok in ll.split(|c: char| !c.is_alphanumeric()) {
                                if tok.chars().count() >= 4 && kl.contains(tok) {
                                    s.push(2);
                                }
                            }
                            s.into_iter().map(move |d| (d, x.key))
                        })
                        .collect();
                    scored.sort_by_key(|(d, _)| *d);
                    scored.dedup_by_key(|(_, key)| *key);
                    let near: Vec<&str> = scored.into_iter().take(3).map(|(_, key)| key).collect();
                    bail!(
                        "unknown field {k} in {} — closest field keys: {}. {}",
                        e.key,
                        near.join(", "),
                        hint
                    );
                }
            }
            cfg["columns"] = json!(fs.iter().map(|f| json!({"field": f})).collect::<Vec<_>>());
        }
        let cfg: ViewConfig = serde_json::from_value(cfg).map_err(|x| anyhow!("bad filter/sort: {x}"))?;
        let extra = (!text.is_empty()).then(|| FilterNode::Cond { field: "_search".into(), cmp: String::new(), value: json!(text) });
        let q = Query::new(e, &cfg, extra)?;
        let res = self.db.read(|c| query::run(c, &q, false))?;
        let total = res.rows.len();
        let rows: Vec<Value> = res
            .rows
            .into_iter()
            .take(lim)
            .map(|r| {
                let mut vals = Map::new();
                for (k, v) in res.fields.iter().zip(r.c) {
                    if e.field(k).is_some_and(|f| f.kind == Kind::Image) {
                        continue;
                    }
                    vals.insert((*k).to_string(), v);
                }
                json!({"id": r.id, "version": r.v, "title": r.t, "values": vals})
            })
            .collect();
        let explicit = a["fields"].as_array().is_some() || view.is_some();
        let vname = view.as_ref().map(|(_, n, _)| n.clone());
        Ok(json!({"database": e.key, "view": vname, "total": total, "returned": rows.len(), "rows": rows,
                  "field_keys": if explicit { Value::Null } else { json!(hint) }}))
    }

    fn get(&self, a: &Value) -> Result<Value> {
        let e = entity(a)?;
        let id = id_arg(a, "id")?;
        let mut row = self.db.read(|c| query::get_row(c, e, id))?.ok_or_else(|| anyhow!("{} #{id} not found", e.singular))?;
        if let Some(Value::Object(v)) = row.get_mut("values") {
            for f in &e.fields {
                if f.kind == Kind::Image {
                    v.remove(f.key);
                }
            }
        }
        if e.has_images {
            row.insert("images".into(), self.images(e.key, id)?);
        }
        let docs = row_documents(self.db, &self.store, e.key, id)?;
        if docs.as_array().is_some_and(|d| !d.is_empty()) {
            row.insert("documents".into(), docs);
        }
        row.insert("history".into(), self.history(&json!({"database": e.key, "id": id, "limit": 15}))?);
        Ok(Value::Object(row))
    }

    fn images(&self, ekey: &str, pid: i64) -> Result<Value> {
        let (t, o) = tower_core::schema::image_table(ekey).ok_or_else(|| anyhow!("{ekey} has no images"))?;
        let imgs = self.db.read(|c| {
            let mut s = c.prepare(&format!("SELECT f.sha256, f.ext, f.width, f.height FROM {t} pi JOIN files f ON f.id = pi.file_id WHERE pi.{o} = ? ORDER BY pi.position, pi.id"))?;
            let v = s
                .query_map([pid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<i64>>(3)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(v)
        })?;
        Ok(json!(imgs
            .iter()
            .map(|(sha, ext, w, h)| json!({
                "path": self.store.original_path(sha, ext).display().to_string(),
                "thumb": self.store.thumb_path(sha, 640).display().to_string(),
                "w": w, "h": h
            }))
            .collect::<Vec<_>>()))
    }

    fn history(&self, a: &Value) -> Result<Value> {
        let mut w = vec!["1".to_string()];
        let mut p: Vec<rusqlite::types::Value> = vec![];
        if let Some(d) = a["database"].as_str() {
            w.push("entity = ?".into());
            p.push(d.to_string().into());
        }
        if let Some(i) = a["id"].as_i64() {
            w.push("row_id = ?".into());
            p.push(i.into());
        }
        if let Some(x) = a["actor"].as_str() {
            w.push("actor = ?".into());
            p.push(x.to_string().into());
        }
        let sql = format!("SELECT ts, actor, entity, row_id, action, field, old, new, batch_id FROM audit_log WHERE {} ORDER BY id DESC LIMIT {}", w.join(" AND "), limit(a, 20));
        let v = self.db.read(|c| {
            let mut s = c.prepare(&sql)?;
            let v = s
                .query_map(rusqlite::params_from_iter(p.iter()), |r| {
                    let j = |i: usize| -> rusqlite::Result<Value> { Ok(r.get::<_, Option<String>>(i)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)) };
                    Ok(json!({"ts": r.get::<_, String>(0)?, "actor": r.get::<_, String>(1)?, "database": r.get::<_, String>(2)?, "id": r.get::<_, i64>(3)?,
                        "action": r.get::<_, String>(4)?, "field": r.get::<_, Option<String>>(5)?, "old": j(6)?, "new": j(7)?, "batch": r.get::<_, Option<i64>>(8)?}))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(v)
        })?;
        Ok(json!(v))
    }

}

impl Server {
    /// Find the tool, enforce the role, run it.
    fn call(&self, name: &str, a: &Value) -> Result<Value> {
        let t = self.tools.iter().find(|t| t.name == name).ok_or_else(|| anyhow!("unknown tool {name}"))?;
        if t.writer && !self.writer {
            bail!("{name} needs the writer role ({}=writer)", tower_core::app::env("MCP_ROLE"));
        }
        (t.call)(&ToolCtx { db: &self.db, data: &self.data, actor: &self.actor }, a)
    }

    pub fn handle(&self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg["method"].as_str().unwrap_or("");
        let result: std::result::Result<Value, (i64, String)> = match method {
            "initialize" => Ok(json!({
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": tower_core::app::get().name, "version": tower_core::app::get().version},
                "instructions": texts().instructions
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tools.iter().filter(|t| self.writer || !t.writer).map(|t| (t.def)()).collect::<Vec<_>>()})),
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or("");
                let args = msg["params"].get("arguments").cloned().unwrap_or(json!({}));
                Ok(match self.call(name, &args) {
                    Ok(v) => json!({"content": [{"type": "text", "text": serde_json::to_string(&v).unwrap_or_default()}], "isError": false}),
                    Err(e) => {
                        let text = if e.downcast_ref::<Conflict>().is_some() { format!("{e} — call get for the current version, then retry") } else { format!("{e:#}") };
                        json!({"content": [{"type": "text", "text": text}], "isError": true})
                    }
                })
            }
            m if m.starts_with("notifications/") => return None,
            m => Err((-32601, format!("method not found: {m}"))),
        };
        let id = id?;
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
        })
    }
}


/// The stdio server of an app: `tower_core::app` and the registry must be set up; `tools` in `tools/list` order.
/// Reads the env (see the crate doc), opens the DB, answers JSON-RPC lines until stdin closes.
pub fn run(tools: Vec<McpTool>) -> Result<()> {
    let app = tower_core::app::get();
    let data = data_dir();
    let db_path = tower_core::app::var_os("DB").map(PathBuf::from).unwrap_or_else(|| data.join(app.db_file));
    let role_var = tower_core::app::env("MCP_ROLE");
    let writer = match std::env::var(&role_var).unwrap_or_default().as_str() {
        "writer" => true,
        "" | "reader" => false,
        r => bail!("{role_var} must be reader or writer, not {r}"),
    };
    let actor = tower_core::app::var_os("MCP_ACTOR").and_then(|s| s.into_string().ok()).unwrap_or_else(|| format!("mcp:{}", if writer { "writer" } else { "reader" }));
    let srv = Server { db: Db::open(&db_path)?, data, writer, actor, tools };
    eprintln!("{}-mcp {} role={} actor={} db={}", app.name, app.version, if writer { "writer" } else { "reader" }, srv.actor, db_path.display());
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let r: Vec<Value> = batch.iter().filter_map(|m| srv.handle(m)).collect();
                (!r.is_empty()).then(|| json!(r))
            }
            Ok(m) => srv.handle(&m),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}})),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}
