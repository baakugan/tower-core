//! tower-core: the kernel — SQLite + migration runner, the typed entity registry (filled by the modules),
//! view queries, writes with version check, audit log, undo and trash.

pub mod app;
pub mod chart;
pub mod door_settings;
pub mod module;
pub mod prefs;
pub mod query;
pub mod schema;
pub mod views;
pub mod wiki;
pub mod wiki_docs;
pub mod wiki_i18n;
pub mod write;

use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub use schema::{Entity, Field, Kind, registry};

/// One schema migration of a module: applied once, recorded in `_migrations(module, name)`.
/// Module crates ship their own `migrations/` dir and list it with `include_str!`; the runner is shared.
#[derive(Clone, Copy, Debug)]
pub struct Migration {
    pub name: &'static str,
    pub sql: &'static str,
}

/// Module id of the kernel's own migrations (`_migrations.module`). Never a registered module's id.
pub const TOWER: &str = "tower";

/// The kernel baseline: its tables in their final shape, `CREATE … IF NOT EXISTS`. Runs AFTER the modules'
/// migrations, so on a DB whose domain migrations already created these tables it is a no-op.
pub const MIGRATIONS: &[Migration] = &[
    Migration { name: "001_kernel", sql: include_str!("../migrations/tower/001_kernel.sql") },
    Migration { name: "002_door_settings", sql: include_str!("../migrations/tower/002_door_settings.sql") },
    Migration { name: "003_view_tip_field", sql: include_str!("../migrations/tower/003_view_tip_field.sql") },
    Migration { name: "004_user_role", sql: include_str!("../migrations/tower/004_user_role.sql") },
];

/// The tables the kernel migrations create.
pub const KERNEL_TABLES: &[&str] = &["meta", "users", "sessions", "login_failures", "files", "views", "batches", "audit_log", "user_prefs", "documents", "prop_options", "door_settings"];

/// `_migrations.module` of the domain migrations before the domain left the kernel (until 0.11.17).
const LEGACY_CORE: &str = "core";

/// Local wall-clock timestamp, ISO without offset (the app is single-timezone: Europe/Berlin).
pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub struct Db {
    pub path: PathBuf,
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

fn tune(c: &Connection) -> Result<()> {
    c.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY;
         PRAGMA cache_size=-64000; PRAGMA mmap_size=268435456; PRAGMA busy_timeout=5000;",
    )?;
    Ok(())
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut w = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        tune(&w)?;
        // Two processes write this file (the app's server + its MCP binary). A deferred transaction that reads
        // first and then writes cannot wait for the other writer (SQLITE_BUSY at once, busy_timeout
        // does not apply); BEGIN IMMEDIATE takes the write lock up front and waits up to 5 s.
        w.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        migrate(&w)?;
        let mut readers = Vec::new();
        for _ in 0..4 {
            let r = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            r.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA cache_size=-64000; PRAGMA mmap_size=268435456; PRAGMA busy_timeout=5000;")?;
            readers.push(Mutex::new(r));
        }
        Ok(Db { path: path.to_path_buf(), writer: Mutex::new(w), readers, next: AtomicUsize::new(0) })
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let i = self.next.fetch_add(1, Ordering::Relaxed) % self.readers.len();
        let c = self.readers[i].lock().unwrap_or_else(|e| e.into_inner());
        f(&c)
    }

    pub fn write<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut c = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut c)
    }
}

/// The whole schema of this binary: namespaced `_migrations` → the legacy `core` rows renamed to the first
/// module with migrations → every registered module's migrations (module order) → the kernel baseline
/// (`tower/001_kernel`) → every module's `seed`. The modules come from `module::init_registry`; without
/// registered modules (a bare kernel) only the baseline runs.
pub fn migrate(c: &Connection) -> Result<()> {
    let mods = module::registered_or_empty();
    ensure_migrations_table(c)?;
    if let Some(first) = mods.iter().find(|m| !m.migrations().is_empty()) {
        rename_legacy_core(c, first.id())?;
    }
    for m in mods {
        migrate_module(c, m.id(), m.migrations())?;
    }
    migrate_module(c, TOWER, MIGRATIONS)?;
    ensure_edit_count(c)?;
    for m in mods {
        m.seed(c).with_context(|| format!("seed of module {}", m.id()))?;
    }
    Ok(())
}

/// Kernel record-keeping: every entity table carries `edit_count` — how many times the row's fields
/// were edited (incremented in `write::update_cells`). The matching read-only field is injected by
/// `module::init_registry`. Added once per table; idempotent via pragma_table_info.
fn ensure_edit_count(c: &Connection) -> Result<()> {
    for e in module::registered_or_empty().iter().flat_map(|m| m.entities()) {
        let has: bool = c.query_row(
            &format!("SELECT COUNT(*) > 0 FROM pragma_table_info('{}') WHERE name = 'edit_count'", e.table),
            [],
            |r| r.get(0),
        )?;
        if !has {
            c.execute(&format!("ALTER TABLE {} ADD COLUMN edit_count INTEGER NOT NULL DEFAULT 0", e.table), [])?;
        }
    }
    Ok(())
}

/// One-time rename (ADR 0016 step 2): the domain migrations recorded as module `core` belong to `module`
/// now. Only when `module` has no rows yet — idempotent, and never touches a DB already renamed.
pub fn rename_legacy_core(c: &Connection, module: &str) -> Result<()> {
    c.execute(
        "UPDATE _migrations SET module = ?1 WHERE module = ?2 AND NOT EXISTS (SELECT 1 FROM _migrations WHERE module = ?1)",
        [module, LEGACY_CORE],
    )
    .with_context(|| format!("rename _migrations module '{LEGACY_CORE}' → '{module}'"))?;
    Ok(())
}

/// Create `_migrations(module, name, applied_at)`, or — on a DB from before namespacing
/// (`_migrations(name, applied_at)`) — rename it in one transaction: every existing row becomes module `core`.
/// Idempotent: a table that already has `module` is left alone.
pub fn ensure_migrations_table(c: &Connection) -> Result<()> {
    let exists: bool = c.query_row("SELECT COUNT(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = '_migrations'", [], |r| r.get(0))?;
    let create = "CREATE TABLE _migrations (module TEXT NOT NULL, name TEXT NOT NULL, applied_at TEXT NOT NULL, PRIMARY KEY (module, name))";
    if !exists {
        c.execute_batch(create)?;
        return Ok(());
    }
    let namespaced: bool = c.query_row("SELECT COUNT(*) > 0 FROM pragma_table_info('_migrations') WHERE name = 'module'", [], |r| r.get(0))?;
    if namespaced {
        return Ok(());
    }
    c.execute_batch(&format!(
        "BEGIN IMMEDIATE;
         ALTER TABLE _migrations RENAME TO _migrations_old;
         {create};
         INSERT INTO _migrations (module, name, applied_at) SELECT '{LEGACY_CORE}', name, applied_at FROM _migrations_old;
         DROP TABLE _migrations_old;
         COMMIT;"
    ))
    .context("namespace _migrations (pure rename to module 'core')")?;
    Ok(())
}

/// Apply `list` for `module` in order; each migration runs in its own transaction with its `_migrations` row.
pub fn migrate_module(c: &Connection, module: &str, list: &[Migration]) -> Result<()> {
    for m in list {
        let done: bool = c.query_row("SELECT COUNT(*) > 0 FROM _migrations WHERE module = ? AND name = ?", [module, m.name], |r| r.get(0))?;
        if !done {
            c.execute_batch(&format!("BEGIN; {}\nINSERT INTO _migrations (module, name, applied_at) VALUES ('{module}', '{}', '{}'); COMMIT;", m.sql, m.name, now()))
                .with_context(|| format!("migration {module}/{}", m.name))?;
        }
    }
    Ok(())
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct OptionDef {
    pub name: String,
    pub color: String,
    pub group: Option<String>,
}

/// All select/status options: "entity.field" -> ordered options.
pub fn load_options(c: &Connection) -> Result<std::collections::BTreeMap<String, Vec<OptionDef>>> {
    let mut st = c.prepare("SELECT entity, field, name, color, grp FROM prop_options ORDER BY entity, field, position, name")?;
    let mut out: std::collections::BTreeMap<String, Vec<OptionDef>> = Default::default();
    let rows = st.query_map([], |r| {
        Ok((
            format!("{}.{}", r.get::<_, String>(0)?, r.get::<_, String>(1)?),
            OptionDef { name: r.get(2)?, color: r.get(3)?, group: r.get(4)? },
        ))
    })?;
    for r in rows {
        let (k, o) = r?;
        out.entry(k).or_default().push(o);
    }
    Ok(out)
}

/// Ensure an option exists (new select values typed in the UI or imported) with the default colour; returns true when added.
pub fn ensure_option(c: &Connection, entity: &str, field: &str, name: &str) -> Result<bool> {
    let pos: i64 = c.query_row(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM prop_options WHERE entity = ? AND field = ?",
        [entity, field],
        |r| r.get(0),
    )?;
    // new options start uncoloured (Notion's grey "default"); the user picks a colour in the ⋯ option menu if needed
    let color = "default";
    let n = c.execute(
        "INSERT OR IGNORE INTO prop_options (entity, field, name, color, position) VALUES (?,?,?,?,?)",
        rusqlite::params![entity, field, name, color, pos],
    )?;
    Ok(n > 0)
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A small generic entity for kernel tests (the real entities live in the domain crates).
    use crate::module::{Module, init_registry};
    use crate::schema::{Entity, Kind, Target, col, formula, rel_fk, rel_join};
    use crate::Migration;
    use std::sync::{Arc, OnceLock};

    pub struct Things;
    const MIG: &[Migration] = &[Migration {
        name: "001_things",
        sql: "CREATE TABLE things (id INTEGER PRIMARY KEY, version INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
              deleted_at TEXT, name TEXT NOT NULL DEFAULT '', price REAL, tags TEXT NOT NULL DEFAULT '[]', note_md TEXT NOT NULL DEFAULT '', parent_id INTEGER, phone TEXT);
              CREATE TABLE thing_links (a INTEGER NOT NULL, b INTEGER NOT NULL, PRIMARY KEY (a, b));",
    }];
    const T: Target = Target { key: "things", table: "things", title_tpl: "{a}.name" };
    fn ents() -> &'static [Entity] {
        static E: OnceLock<Vec<Entity>> = OnceLock::new();
        E.get_or_init(|| {
            vec![Entity {
                key: "things", label: "Things", singular: "Thing", table: "things", title_tpl: "{a}.name", title_field: "name", icon: "",
                fields: vec![col("name", "Name", Kind::Title), col("price", "Price", Kind::Money), col("tags", "Tags", Kind::Multi), col("phone", "Phone", Kind::Phone),
                    formula("double", "Double", Kind::Money, "t.price * 2"), col("created", "Created", Kind::Created),
                    rel_fk("parent", "Parent", "parent_id", T), rel_join("links", "Links", T, ("thing_links", "a", "b"))],
                has_images: false, image_table: None, searchable: true, tool_args: &[], tip_fields: &[],
            }]
        })
    }
    impl Module for Things {
        fn id(&self) -> &'static str {
            "things"
        }
        fn label(&self) -> &'static str {
            "Things"
        }
        fn entities(&self) -> &'static [Entity] {
            ents()
        }
        fn migrations(&self) -> &'static [Migration] {
            MIG
        }
    }
    /// Register the test module (idempotent, any thread).
    pub fn init() {
        let mods: Vec<Arc<dyn Module>> = vec![Arc::new(Things)];
        init_registry(&mods).unwrap();
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    fn rows(c: &Connection) -> Vec<(String, String)> {
        c.prepare("SELECT module, name FROM _migrations ORDER BY module, name").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
            .collect::<rusqlite::Result<_>>().unwrap()
    }

    #[test]
    fn legacy_migrations_table_is_renamed_to_core_idempotently() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE _migrations (name TEXT PRIMARY KEY, applied_at TEXT NOT NULL);
            INSERT INTO _migrations VALUES ('001_init', '2026-11-04T13:40:41'), ('002_x', '2026-11-04T13:40:42');").unwrap();
        for _ in 0..2 {
            ensure_migrations_table(&c).unwrap();
        }
        let rows: Vec<(String, String, String)> = c
            .prepare("SELECT module, name, applied_at FROM _migrations ORDER BY name").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
            .collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(rows, vec![
            ("core".into(), "001_init".into(), "2026-11-04T13:40:41".into()),
            ("core".into(), "002_x".into(), "2026-11-04T13:40:42".into()),
        ]);
        let old: i64 = c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = '_migrations_old'", [], |r| r.get(0)).unwrap();
        assert_eq!(old, 0);
    }

    #[test]
    fn legacy_core_rows_move_to_the_domain_module_once() {
        let c = Connection::open_in_memory().unwrap();
        ensure_migrations_table(&c).unwrap();
        c.execute_batch("INSERT INTO _migrations VALUES ('core', '001_init', 'x'), ('core', '002_y', 'x'), ('lab', '001_lab', 'x');").unwrap();
        for _ in 0..2 {
            rename_legacy_core(&c, "dom").unwrap();
        }
        assert_eq!(rows(&c), vec![("dom".into(), "001_init".into()), ("dom".into(), "002_y".into()), ("lab".into(), "001_lab".into())]);
        // already renamed: a stray 'core' row is never merged into an existing namespace
        c.execute("INSERT INTO _migrations VALUES ('core', '009_z', 'x')", []).unwrap();
        rename_legacy_core(&c, "dom").unwrap();
        assert!(rows(&c).contains(&("core".into(), "009_z".into())));
        // the renamed rows count as done: a module listing the same names runs nothing again
        let m = [Migration { name: "001_init", sql: "CREATE TABLE must_not_run (x);" }];
        migrate_module(&c, "dom", &m).unwrap();
        let ran: i64 = c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'must_not_run'", [], |r| r.get(0)).unwrap();
        assert_eq!(ran, 0);
    }

    #[test]
    fn same_name_in_two_modules_runs_twice() {
        let c = Connection::open_in_memory().unwrap();
        ensure_migrations_table(&c).unwrap();
        let m = [Migration { name: "001_t", sql: "CREATE TABLE IF NOT EXISTS t (x);" }];
        migrate_module(&c, "a", &m).unwrap();
        migrate_module(&c, "b", &m).unwrap();
        migrate_module(&c, "a", &m).unwrap();
        let n: i64 = c.query_row("SELECT COUNT(*) FROM _migrations", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
    }

    /// The kernel baseline alone (no module) creates every kernel table — `tests/kernel_schema.rs` in
    /// the app's domain crate compares their `pragma table_info` with the domain-built tables.
    #[test]
    fn kernel_baseline_alone_and_twice() {
        let c = Connection::open_in_memory().unwrap();
        ensure_migrations_table(&c).unwrap();
        migrate_module(&c, TOWER, MIGRATIONS).unwrap();
        c.execute_batch(MIGRATIONS[0].sql).unwrap(); // IF NOT EXISTS: a second run is a no-op
        for t in KERNEL_TABLES {
            let n: i64 = c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", [t], |r| r.get(0)).unwrap();
            assert_eq!(n, 1, "{t}");
        }
    }

    /// `tip_progress: true` becomes `tip_field: "progress"`; a false flag is dropped; other keys stay.
    #[test]
    fn view_tip_progress_becomes_tip_field() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(MIGRATIONS[0].sql).unwrap();
        c.execute_batch(r#"INSERT INTO views (entity, name, config, created_at, updated_at) VALUES
            ('a', 'on', '{"tip_progress":true,"wrap":true}', '', ''), ('a', 'off', '{"tip_progress":false}', '', ''),
            ('a', 'none', '{"board_by":"status"}', '', '');"#).unwrap();
        let m = MIGRATIONS.iter().find(|m| m.name == "003_view_tip_field").unwrap();
        c.execute_batch(m.sql).unwrap();
        let cfg = |n: &str| c.query_row("SELECT config FROM views WHERE name = ?", [n], |r| r.get::<_, String>(0)).unwrap();
        assert_eq!(cfg("on"), r#"{"wrap":true,"tip_field":"progress"}"#);
        assert_eq!(cfg("off"), "{}");
        assert_eq!(cfg("none"), r#"{"board_by":"status"}"#);
    }
}
