//! The module contract (ADR 0006 "modules are compile-time bricks"): an app module is a crate that
//! implements [`Module`] and is switched into the app's one server binary by a Cargo feature. Everything a
//! module contributes is declared here as DATA (migrations, job kinds, row actions, MCP tools, its UI
//! script) or as one narrow code hook (its axum routes under `/api/m/<id>/…`, the app's named events).
//!
//! Dependency rule: a module crate depends on `tower-core` + helper crates (`tower-files`, the app's helpers)
//! only — never on another module crate and never on the app's server crate. Exception: the app's domain
//! module (its entities and domain rules) may be a dependency of the feature modules that build on it.
//!
//! The server keeps a `Vec<Arc<dyn Module>>` (assembled from Cargo features in its `main.rs`), runs each
//! module's migrations at start, nests its routes under `/api/m/<id>`, serves its UI script in
//! `/modules.js` and lists modules + row actions in `/api/meta`. The app's MCP binary collects [`McpTool`]s
//! the same way without linking the server.

use crate::{Db, Entity, Migration};
use rusqlite::{Connection, Transaction};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tokio::sync::broadcast;

/// A background job kind a module runs (`POST /api/m/<id>/jobs {kind, ids}`).
#[derive(Serialize, Clone, Copy, Debug)]
pub struct JobKind {
    pub kind: &'static str,
    pub label: &'static str,
}

/// Where a row action shows: on one row's detail page, or in the bar of a multi-row selection.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ActionScope {
    Row,
    Selection,
}

/// What a row action does: start a job of its module (`target` = job kind), call a module route
/// (`target` = path below `/api/m/<module>`), or run module UI code only (`target` names it).
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Job,
    Route,
    Ui,
}

/// A button on a row / a selection, declared as data. The UI renders it generically (label, title,
/// visibility); the click runs the handler the module's UI script registered under `id`
/// (`zw.registerModule({id, actions: {<action id>: ctx => …}})`), or — escape hatch for a bespoke
/// widget — `render: {<action id>: ctx => element}`.
#[derive(Serialize, Clone, Copy, Debug)]
pub struct RowAction {
    /// Unique per module; the UI handler key.
    pub id: &'static str,
    pub module: &'static str,
    pub entity: &'static str,
    pub scope: ActionScope,
    /// Leading icon (may be empty); shown before the label.
    pub icon: &'static str,
    /// Button text; `{n}` = number of selected rows (selection scope).
    pub label: &'static str,
    /// Tooltip.
    pub title: &'static str,
    pub kind: ActionKind,
    pub target: &'static str,
    /// Permission needed (None = everyone who can see the entity).
    pub permission: Option<&'static str>,
    /// Visibility condition evaluated by the UI. Known: `live` (row not in the trash / not the trash view).
    pub visible_if: Option<&'static str>,
    /// UI: collapse this button into the shared "Aktionen ▾" dropdown instead of a standalone button
    /// (only meaningful when several actions on one entity set this; a lone group action renders plain).
    pub group: bool,
    /// UI: do not render the button at all (feature retired but its job kind stays callable, e.g. via MCP).
    #[serde(default)]
    pub hidden: bool,
    /// Reserved for the planners (ADR 0011 C5): inputs the action asks for before it runs. Always `&[]` until
    /// C5 ships; the UI ignores it.
    pub params: &'static [Param],
}

/// One input of a parameterised row action (ADR 0011 C5, reserved — not rendered yet).
#[derive(Serialize, Clone, Copy, Debug)]
pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: crate::schema::Kind,
}

/// What a module's code gets from the host: the database, the data dir, the live-refresh channel.
pub struct Host {
    pub db: Arc<Db>,
    /// `<data>` — root of the file store (`files/`, `thumbs/`, `jobs/`, `exports/`, …).
    pub data: PathBuf,
    pub events: broadcast::Sender<String>,
}

impl Host {
    /// Live refresh: tell every open tab that rows of `entity` changed (same message as the core routes send).
    pub fn emit(&self, entity: &str, ids: &[i64], actor: &str, batch: Option<i64>) {
        emit(&self.events, entity, ids, actor, batch);
    }
}

/// The SSE `rows` event every write sends.
pub fn emit(events: &broadcast::Sender<String>, entity: &str, ids: &[i64], actor: &str, batch: Option<i64>) {
    let _ = events.send(json!({"kind": "rows", "entity": entity, "ids": ids, "actor": actor, "batch": batch}).to_string());
}

/// Context of one MCP tool call.
pub struct ToolCtx<'a> {
    pub db: &'a Db,
    /// `<data>` dir (file store root).
    pub data: &'a Path,
    /// Audit-log actor of this MCP session, e.g. `mcp:default`.
    pub actor: &'a str,
}

/// One MCP tool a module contributes to the app's MCP server (`tower-mcp`). `def` returns
/// `{name, description, inputSchema}`. `writer` tools are listed and callable only with `<prefix>_MCP_ROLE=writer`.
#[derive(Clone, Copy)]
pub struct McpTool {
    pub name: &'static str,
    pub writer: bool,
    pub def: fn() -> Value,
    pub call: fn(&ToolCtx, &Value) -> anyhow::Result<Value>,
}

/// One insight mark of the X-ray view (hold Opt/Alt in the UI, ADR 0008). `field` = a field key of the
/// entity (the cell / property gets the colour + tooltip), or `""` = a row-level line in the detail's
/// insight panel. Readiness states (drawn as a cell frame): `missing` (red) · `warn` (amber) · `ok` (green).
/// Origin states (cell fill; core emits them for the last writer of each field): `info` (a person, no fill) ·
/// `research` (blue) · `enrich` (violet) · `legacy` (grey: old mapping tool / Notion import) · `agent` (brown).
/// `group` names the aspect (e.g. "Pamono", "Enrich") — the panel groups row lines by it.
#[derive(Serialize, Clone, Debug)]
pub struct Mark {
    pub row: i64,
    pub field: String,
    pub state: &'static str,
    pub group: &'static str,
    pub note: String,
}

impl Mark {
    pub fn new(row: i64, field: &str, state: &'static str, group: &'static str, note: impl Into<String>) -> Self {
        Mark { row, field: field.to_string(), state, group, note: note.into() }
    }
}

/// An app module. Every method but `id`/`label` has an empty default, so a module declares only what it has.
/// The FIRST module of a binary is its domain module: the entities the core REST API serves.
pub trait Module: Send + Sync {
    /// Stable id: URL segment (`/api/m/<id>`), `_migrations.module`, UI module id.
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    /// Permission a user needs to see the module at all (None = everyone).
    fn permission(&self) -> Option<&'static str> {
        None
    }
    /// The `zw.pages` ids this module owns (ADR 0052 §4): the nav / Start doors its UI registers. Served in
    /// `meta.modules[].pages`; a nav door shows only for a permitted module. Empty = no page doors.
    fn pages(&self) -> &'static [&'static str] {
        &[]
    }
    /// Entities the module adds to the registry. The binary assembles the registry from every module's
    /// entities at startup ([`init_registry`]); entity keys must be unique across modules.
    fn entities(&self) -> &'static [Entity] {
        &[]
    }
    /// Schema migrations, recorded as `_migrations(<id>, name)`; run in order at server start.
    fn migrations(&self) -> &'static [Migration] {
        &[]
    }
    /// The module's HTTP routes, relative paths (`/jobs`, `/{id}`); the server nests them under
    /// `/api/m/<id>` behind the same auth/CSRF layer as the core routes.
    #[cfg(feature = "web")]
    fn routes(&self, _host: Arc<Host>) -> Option<axum::Router> {
        None
    }
    fn row_actions(&self) -> &'static [RowAction] {
        &[]
    }
    fn job_kinds(&self) -> &'static [JobKind] {
        &[]
    }
    fn mcp_tools(&self) -> Vec<McpTool> {
        vec![]
    }
    /// The module's UI script (plain JS, ADR 0003), embedded from the crate; served in `/modules.js`.
    fn ui_js(&self) -> Option<&'static str> {
        None
    }
    /// X-ray marks for these rows of `entity` (read-only, called by `POST /api/insight/{entity}` when the
    /// user holds Opt/Alt). Must be cheap: it runs for every row of the open table view. Core adds the
    /// per-field provenance (last writer) itself; a module adds what only it knows (channel readiness, …).
    fn insights(&self, _c: &rusqlite::Connection, _entity: &str, _ids: &[i64]) -> anyhow::Result<Vec<Mark>> {
        Ok(vec![])
    }
    /// A named app event after a committed write (detached from the request): the app's domain fires it
    /// (e.g. `"sale"` with the sold rows' ids), every module sees it and ignores the names it does not know.
    /// The kernel never fires one itself; the event names are the app's vocabulary.
    fn on_event(&self, _host: &Arc<Host>, _event: &str, _ids: &[i64]) {}
    /// The module's crate dir, shown in the wiki and used to place the module in a repo: relative = inside the
    /// app's own repo (`crates/mod-x`), `~/projects/<repo>/crates/<crate>` = another repo (a shared module).
    /// None = convention `crates/<App::bin>-<id>`; the domain module `crates/<id>-domain`.
    fn crate_dir(&self) -> Option<&'static str> {
        None
    }
    /// Wiki entries of the module's own key family (e.g. `repo:<name>`) — see [`crate::wiki::WikiSource`].
    fn wiki_source(&self) -> Option<Arc<dyn crate::wiki::WikiSource>> {
        None
    }
    /// Seed data, run by `Db::open` after every module's migrations (idempotent: check before inserting).
    fn seed(&self, _c: &Connection) -> anyhow::Result<()> {
        Ok(())
    }
    /// Rules the write door (`tower_core::write`) runs for this module's entities.
    fn write_hooks(&self) -> Vec<Arc<dyn WriteHook>> {
        vec![]
    }
}

/// State a [`WriteHook`] captures before a write and compares after it (opaque to the kernel).
pub type Snapshot = Box<dyn Any>;

/// A domain rule inside the write door. Every method has a no-op default. `write::undo` never runs
/// `affects`/`snapshot`/`settle` (it replays the audited follow-up writes itself); `field_changed` runs
/// wherever a cell changes (`write::update_cells`), undo included.
pub trait WriteHook: Send + Sync {
    /// Does this field-level change to a row of `ekey` concern the hook (an update; trash/restore and
    /// creates always ask for a [`snapshot`](WriteHook::snapshot))?
    fn affects(&self, _ekey: &str, _changes: &Map<String, Value>) -> bool {
        false
    }
    /// State of row `ekey #id` before the write (None = nothing to watch).
    fn snapshot(&self, _tx: &Transaction, _ekey: &str, _id: i64) -> anyhow::Result<Option<Snapshot>> {
        Ok(None)
    }
    /// After the write, in the same transaction and batch: compare with `before` and write follow-ups.
    fn settle(&self, _tx: &Transaction, _batch: i64, _actor: &str, _before: Snapshot) -> anyhow::Result<()> {
        Ok(())
    }
    /// A row of `ekey` was just inserted (empty, before its values are written): set column defaults the
    /// caller did not give (`values` = the caller's values).
    fn after_insert(&self, _tx: &Transaction, _ekey: &str, _id: i64, _values: &Map<String, Value>) -> anyhow::Result<()> {
        Ok(())
    }
    /// Field defaults of a new row of `ekey`: add entries the caller did not give (audited with the create).
    fn new_row_defaults(&self, _ekey: &str, _values: &mut Map<String, Value>) {}
    /// Field `field` of `ekey #id` changed from `old` to `new` (audited already).
    #[allow(clippy::too_many_arguments)]
    fn field_changed(&self, _tx: &Connection, _actor: &str, _ekey: &str, _id: i64, _field: &str, _old: &Value, _new: &Value) -> anyhow::Result<()> {
        Ok(())
    }
}

static MODS: OnceLock<Vec<Arc<dyn Module>>> = OnceLock::new();
static HOOKS: OnceLock<Vec<Arc<dyn WriteHook>>> = OnceLock::new();

/// Register the binary's modules — once, at startup, before anything reads `registry()` or opens a `Db`:
/// fills the entity registry from their entities (in module order), keeps their migrations + seeds for
/// `Db::open` and their write hooks for `tower_core::write`. Errors on a duplicate module id or entity key.
/// Idempotent for the same module list.
pub fn init_registry(mods: &[Arc<dyn Module>]) -> anyhow::Result<()> {
    let mut ids = std::collections::HashSet::new();
    let mut all: Vec<Entity> = Vec::new();
    for m in mods {
        anyhow::ensure!(ids.insert(m.id()), "duplicate module id {}", m.id());
        for e in m.entities() {
            anyhow::ensure!(all.iter().all(|x| x.key != e.key), "module {}: entity {} is already registered", m.id(), e.key);
            // kernel record-keeping: every entity carries the read-only `edit_count` field (schema::edit_count_field)
            let mut e = e.clone();
            e.fields.push(crate::schema::edit_count_field());
            all.push(e);
        }
    }
    let mut emap: std::collections::HashMap<&'static str, &'static str> = std::collections::HashMap::new();
    for m in mods {
        for e in m.entities() {
            emap.insert(e.key, m.id());
        }
    }
    ENTITY_MOD.get_or_init(|| emap);
    crate::schema::init(all)?;
    let have = MODS.get_or_init(|| mods.to_vec());
    let a: Vec<&str> = have.iter().map(|m| m.id()).collect();
    let b: Vec<&str> = mods.iter().map(|m| m.id()).collect();
    anyhow::ensure!(a == b, "modules already registered as {a:?}, not {b:?}");
    HOOKS.get_or_init(|| mods.iter().flat_map(|m| m.write_hooks()).collect());
    Ok(())
}

/// The registered modules (in order). Panics before [`init_registry`].
pub fn registered() -> &'static [Arc<dyn Module>] {
    MODS.get().expect("modules not registered — call module::init_registry at startup")
}

/// The registered modules, or none when [`init_registry`] has not run (a bare kernel: `Db::open` then
/// builds only the kernel baseline).
pub fn registered_or_empty() -> &'static [Arc<dyn Module>] {
    MODS.get().map(Vec::as_slice).unwrap_or(&[])
}

/// The write hooks of every registered module. Panics before [`init_registry`].
pub fn write_hooks() -> &'static [Arc<dyn WriteHook>] {
    HOOKS.get().expect("write hooks not registered — call module::init_registry at startup")
}

/// Permission check (ADR 0052 §2): `None` → everyone; role `*` → everything; otherwise the user's
/// comma-separated `users.role` list must contain the permission. A user without a row (MCP actors,
/// `mcp:x`) is denied gated permissions.
pub fn permits(c: &Connection, user: &str, permission: Option<&str>) -> bool {
    let Some(perm) = permission else { return true };
    let Ok(role) = c.query_row("SELECT role FROM users WHERE name = ?", [user], |r| r.get::<_, String>(0)) else {
        return false;
    };
    if role == "*" {
        return true;
    }
    role.split(',').any(|g| g.trim() == perm)
}

static ENTITY_MOD: OnceLock<std::collections::HashMap<&'static str, &'static str>> = OnceLock::new();

/// The module that owns `entity` (ADR 0052 §4), or None when no registered module declares it.
pub fn module_of(entity: &str) -> Option<&'static str> {
    ENTITY_MOD.get().and_then(|m| m.get(entity).copied())
}

/// ADR 0052 §5: may `user` see `entity` — true when no module owns it or its owner is permitted.
pub fn entity_permitted(c: &Connection, user: &str, entity: &str) -> bool {
    match module_of(entity) {
        Some(mid) => registered_or_empty().iter().find(|m| m.id() == mid).map(|m| permits(c, user, m.permission())).unwrap_or(true),
        None => true,
    }
}

/// HTTP glue shared by the server and module routes (axum types; only with feature `web`).
#[cfg(feature = "web")]
pub mod web {
    use crate::write::Conflict;
    use axum::Json;
    use axum::http::StatusCode;
    use axum::response::{IntoResponse, Response};
    use serde_json::json;

    /// The logged-in user; the auth middleware puts it into the request extensions.
    #[derive(Clone)]
    pub struct User {
        pub name: String,
        pub csrf: String,
    }

    /// JSON error `{"error": …}`: a version conflict → 409, "not found" → 404, anything else → 400.
    pub struct ApiError(pub StatusCode, pub String);
    impl IntoResponse for ApiError {
        fn into_response(self) -> Response {
            (self.0, Json(json!({"error": self.1}))).into_response()
        }
    }
    impl From<anyhow::Error> for ApiError {
        fn from(e: anyhow::Error) -> Self {
            if let Some(c) = e.downcast_ref::<Conflict>() {
                return ApiError(StatusCode::CONFLICT, c.to_string());
            }
            let s = format!("{e:#}");
            let code = if s.contains("not found") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
            ApiError(code, s)
        }
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    use crate::schema::{Kind, col};

    fn things() -> &'static [Entity] {
        static E: OnceLock<Vec<Entity>> = OnceLock::new();
        E.get_or_init(|| {
            vec![Entity {
                key: "things", label: "Things", singular: "Thing", table: "things", title_tpl: "{a}.name", title_field: "name",
                icon: "", fields: vec![col("name", "Name", Kind::Title)], has_images: false, image_table: None, searchable: true, tool_args: &[], tip_fields: &[],
            }]
        })
    }
    struct A(&'static str);
    impl Module for A {
        fn id(&self) -> &'static str {
            self.0
        }
        fn label(&self) -> &'static str {
            "A"
        }
        fn entities(&self) -> &'static [Entity] {
            things()
        }
    }

    #[test]
    fn duplicate_entity_key_or_module_id_is_refused() {
        let mods: Vec<Arc<dyn Module>> = vec![Arc::new(A("a")), Arc::new(A("dup"))];
        let e = init_registry(&mods).unwrap_err().to_string();
        assert!(e.contains("module dup: entity things is already registered"), "{e}");
        let mods: Vec<Arc<dyn Module>> = vec![Arc::new(A("a")), Arc::new(A("a"))];
        assert!(init_registry(&mods).unwrap_err().to_string().contains("duplicate module id a"));
    }
}

#[cfg(test)]
mod grants_tests {
    //! ADR 0052: the permits matrix, the entity→module map and the migration default.
    use super::*;
    use crate::test_support;

    /// A DB with the kernel baseline (users table, role column added by 004).
    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::ensure_migrations_table(&c).unwrap();
        crate::migrate_module(&c, crate::TOWER, crate::MIGRATIONS).unwrap();
        c
    }

    fn user(c: &Connection, name: &str, role: &str) {
        c.execute("INSERT INTO users (name, pw_hash, created_at, role) VALUES (?, '', '', ?)", [name, role]).unwrap();
    }

    #[test]
    fn permits_matrix() {
        let c = db();
        // None → everyone, no row needed
        assert!(permits(&c, "nobody", None));
        user(&c, "philip", "*");
        user(&c, "artur", "");
        user(&c, "kim", "mail,lab");
        // `*` → everything
        assert!(permits(&c, "philip", Some("mail")));
        // list hit / miss
        assert!(permits(&c, "kim", Some("mail")));
        assert!(permits(&c, "kim", Some("lab")));
        assert!(!permits(&c, "kim", Some("modlab")));
        // empty role → no unlocks
        assert!(!permits(&c, "artur", Some("mail")));
        // unknown user → gated denied
        assert!(!permits(&c, "ghost", Some("mail")));
    }

    #[test]
    fn migration_default_is_star() {
        let c = db();
        // a user created without a role gets the column default `*`
        c.execute("INSERT INTO users (name, pw_hash, created_at) VALUES ('new', '', '')", []).unwrap();
        let role: String = c.query_row("SELECT role FROM users WHERE name = 'new'", [], |r| r.get(0)).unwrap();
        assert_eq!(role, "*");
    }

    #[test]
    fn entity_module_map_and_entity_permitted() {
        test_support::init(); // registers Things (entity "things", no permission)
        assert_eq!(module_of("things"), Some("things"));
        assert_eq!(module_of("nope"), None);
        let c = db();
        // Things declares no permission → its entity is visible to everyone, even a gated user
        assert!(entity_permitted(&c, "artur", "things"));
        assert!(entity_permitted(&c, "ghost", "things"));
    }
}
