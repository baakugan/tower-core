//! The Wiki (ADR 0014, Parts 1–2): an in-app encyclopedia whose facts are GENERATED from the registry
//! (`schema::registry()`) and a walk over the linked modules (`Module`: row actions, job kinds, MCP tools,
//! migrations, UI script). Nothing here is hand-written description: if the code changes, the page changes.
//!
//! Two products:
//! - [`Wiki::index`] — every entry `{key, name, icon, category, subgroup}` + the category list (grid + search).
//! - [`Wiki::page`] — one entry as JSON: header, `stats` (Kenndaten) and `sections` (§3 template, each only
//!   when non-empty). Opened from a record (`record = Some(id)`), the page carries that record's live values
//!   and copyable MCP calls with the real id.
//!
//! Entry keys (ADR 0014 §2): `entity:<ek>` · `field:<ek>.<fk>` · `rel:<ek>.<fk>` · `module:<id>` ·
//! `action:<module>.<id>` (row + selection scope of one id = one merged page) · `job:<module>.<kind>` ·
//! `mcp:<tool>`. Part 3 adds `ui:` / `platform:` / `adr:` / `term:` / guides: add a [`Category`] (already
//! listed, empty until then), an arm in [`Wiki::page`] and the entries in [`Wiki::index`].
//!
//! Page JSON:
//! ```text
//! {key, kind, kinds: [..merged kinds..], name, icon, category,
//!  stats: [{label, value, deep?}],
//!  sections: [{id, title, items: [{ref?, name, icon?, note?, value?, code?, deep?}]}],
//!  record?: {entity, id, title}}
//! ```
//! `ref` = another entry key (rendered as a clickable slot); `code` = copyable monospace text (MCP calls,
//! SQL, schemas); `deep` = architecture detail, hidden while the user's Tiefe toggle is off.

use crate::module::{ActionKind, ActionScope, JobKind, McpTool, Module, RowAction, permits};
use crate::schema::{Entity, Field, Kind, registry};
use crate::wiki_docs::{self, Docs};
use crate::wiki_i18n::{fill, tr_soft, Lang, tr};
use std::collections::HashMap;
use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// A tab of the wiki page. `ready = false` tabs are reserved for Part 3 (prose, guides) and stay empty.
#[derive(Serialize, Clone, Copy, Debug)]
pub struct Category {
    pub id: &'static str,
    pub label: &'static str,
    pub ready: bool,
}

/// The category tabs, in UI order (ADR 0014 §4). Anleitungen leads once Part 3b fills it.
pub const CATEGORIES: &[Category] = &[
    Category { id: "guides", label: "Guides", ready: true },
    Category { id: "data", label: "Data", ready: true },
    Category { id: "fields", label: "Fields", ready: true },
    Category { id: "actions", label: "Actions & jobs", ready: true },
    Category { id: "mcp", label: "MCP", ready: true },
    Category { id: "modules", label: "Modules", ready: true },
    Category { id: "ui", label: "UI", ready: true },
    Category { id: "platform", label: "Platform", ready: true },
    Category { id: "adr", label: "Decisions", ready: true },
    Category { id: "terms", label: "Glossary", ready: true },
];

/// One MCP tool as data: its real definition (`def()` = `{name, description, inputSchema}`).
#[derive(Clone, Debug)]
pub struct ToolInfo {
    pub name: &'static str,
    pub writer: bool,
    pub module: &'static str,
    /// A kernel tool (`tower_mcp::core_tools()`, attached to the domain module), not one of the module's own.
    pub kernel: bool,
    pub def: Value,
}

/// What the wiki knows about one linked module (taken from its `Module` impl once, at build time).
#[derive(Clone, Debug)]
pub struct ModInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub permission: Option<&'static str>,
    pub actions: Vec<RowAction>,
    pub jobs: Vec<JobKind>,
    pub tools: Vec<ToolInfo>,
    pub migrations: Vec<&'static str>,
    pub has_ui: bool,
    pub entities: Vec<&'static str>,
    /// The module's own crate dir ([`Module::crate_dir`]); None = the workspace convention.
    pub crate_dir: Option<&'static str>,
}

/// The category tabs with labels in `lang` (source = English).
pub fn categories(lang: Lang) -> Vec<Category> {
    CATEGORIES.iter().map(|c| Category { label: tr(lang, c.label), ..*c }).collect()
}

/// The wiki of one viewer: modules + actions filtered by `permits()` like `/api/meta`.
pub struct Wiki {
    pub mods: Vec<ModInfo>,
    /// Id of the app's domain module (the first module passed to [`Wiki::new`]): owns the core REST API,
    /// the app's own MCP tools and every entity no other module declares.
    pub domain: &'static str,
    /// The prose layer (the app's doc dir, read at runtime); [`Docs::empty`] = facts only.
    pub docs: Docs,
    /// Language of the generated text (personal pref `wiki_lang`; source text = English).
    pub lang: Lang,
    /// The modules' own wiki entries ([`Module::wiki_source`]): (module id, source), in module order.
    pub sources: Vec<(&'static str, Arc<dyn WikiSource>)>,
}

/// A module's own wiki key family (e.g. `repo:<name>`): entries for the index and the pages behind them.
/// A source page runs through the same tail as a kernel page — key, category, place in the system, glossary,
/// Architecture/Background prose (`<!-- wiki:<key> -->` markers), "Mentioned in" — and the staleness guard
/// ([`Wiki::dead_links`]) and the "every index key renders" test cover it like any kernel key.
pub trait WikiSource: Send + Sync {
    /// Index entries. Called on every index build (several times per page): no I/O, and never `w.index()`.
    fn entries(&self, w: &Wiki) -> Vec<IndexEntry>;
    /// One page as kernel page JSON (`kind, kinds, name, icon, stats, sections`); None = not this source's key.
    /// Keys without a `:` reach a source too (`repos`). May do I/O (it runs once per page request). A page about
    /// a repo itself sets `"repo": "<dir>"` and is placed in that repo instead of in the source's module.
    fn page(&self, w: &Wiki, key: &str) -> Option<Value>;
}

#[derive(Serialize)]
pub struct IndexEntry {
    pub key: String,
    pub name: String,
    pub icon: String,
    pub category: &'static str,
    pub subgroup: String,
}

fn kind_name(k: Kind, lang: Lang) -> &'static str {
    match k {
        Kind::Title => tr(lang, "Title"),
        Kind::Text => tr(lang, "Text"),
        Kind::Number => tr(lang, "Number"),
        Kind::Money => tr(lang, "Amount (€)"),
        Kind::Select => tr(lang, "Select"),
        Kind::Multi => tr(lang, "Multi-select"),
        Kind::Status => tr(lang, "Status"),
        Kind::Checkbox => tr(lang, "Checkbox"),
        Kind::Date => tr(lang, "Date"),
        Kind::Email => tr(lang, "Email"),
        Kind::Phone => tr(lang, "Phone"),
        Kind::Url => tr(lang, "URL"),
        Kind::AutoId => tr(lang, "Running no."),
        Kind::Created => tr(lang, "Created (automatic)"),
        Kind::Edited => tr(lang, "Edited (automatic)"),
        Kind::Relation => tr(lang, "Relation"),
        Kind::Image => tr(lang, "Image"),
    }
}

fn kind_key(k: Kind) -> String {
    serde_json::to_value(k).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn kind_icon(k: Kind) -> &'static str {
    match k {
        Kind::Title => "🏷",
        Kind::Text => "¶",
        Kind::Number => "#",
        Kind::Money => "€",
        Kind::Select | Kind::Status => "◉",
        Kind::Multi => "☷",
        Kind::Checkbox => "☑",
        Kind::Date | Kind::Created | Kind::Edited => "📅",
        Kind::Email => "✉",
        Kind::Phone => "☎",
        Kind::Url => "🔗",
        Kind::AutoId => "№",
        Kind::Relation => "⇄",
        Kind::Image => "🖼",
    }
}

fn field_icon(f: &Field) -> &'static str {
    f.icon.unwrap_or_else(|| kind_icon(f.kind))
}

fn action_name(a: &RowAction) -> String {
    a.label.replace("({n})", "").replace("{n}", "").replace("  ", " ").trim().trim_end_matches('…').trim().to_string()
}

/// Default crate dir of a module when it does not name its own ([`Module::crate_dir`]): workspace convention
/// `crates/<App::bin>-<id>`; the app's domain module = `crates/<id>-domain`.
fn crate_of(module: &str, domain: &str) -> String {
    if module == domain { format!("crates/{module}-domain") } else { format!("crates/{}-{module}", crate::app::get().bin) }
}

/// Plain display text of a field value (what the UI shows, minus chips).
pub fn value_text(f: &Field, v: &Value, lang: Lang) -> String {
    match v {
        Value::Null => "—".into(),
        Value::Bool(b) => (if *b { tr(lang, "Yes") } else { tr(lang, "No") }).into(),
        Value::Array(a) if f.kind == Kind::Relation => {
            if a.is_empty() {
                "—".into()
            } else {
                a.iter().map(|r| r["t"].as_str().map(str::to_string).unwrap_or_else(|| format!("#{}", r["id"]))).collect::<Vec<_>>().join(", ")
            }
        }
        Value::Array(a) => {
            if a.is_empty() {
                "—".into()
            } else {
                a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join(", ")
            }
        }
        Value::Number(n) if f.kind == Kind::Checkbox => (if n.as_i64() == Some(0) { tr(lang, "No") } else { tr(lang, "Yes") }).into(),
        Value::Number(n) => match (f.kind, f.prefix) {
            (Kind::AutoId, Some(p)) => format!("{p}{n}"),
            (Kind::Money, _) => format!("{n} €"),
            _ => n.to_string(),
        },
        Value::String(s) => {
            let one: String = s.chars().take(240).collect();
            if one.len() < s.len() { format!("{one}…") } else { one }
        }
        o => o.to_string(),
    }
}

/// Every string of a generated page with the app placeholders (`{ENV}`, `{DOC_HOME}`) filled in (see
/// [`crate::app::fill`]) — the kernel's texts name env vars by the running app's prefix.
fn fill_app(v: &mut Value) {
    match v {
        Value::String(s) if s.contains('{') => *s = crate::app::fill(s),
        Value::Array(a) => a.iter_mut().for_each(fill_app),
        Value::Object(m) => m.values_mut().for_each(fill_app),
        _ => {}
    }
}

fn stat(label: &str, value: impl Into<Value>) -> Value {
    json!({"label": label, "value": value.into()})
}
fn deep_stat(label: &str, value: impl Into<Value>) -> Value {
    json!({"label": label, "value": value.into(), "deep": true})
}
fn slot(key: impl Into<String>, name: impl Into<String>, icon: &str, note: Option<String>) -> Value {
    let mut v = json!({"ref": key.into(), "name": name.into(), "icon": icon});
    if let Some(n) = note {
        v["note"] = json!(n);
    }
    v
}
fn line(name: impl Into<String>, note: Option<String>) -> Value {
    let mut v = json!({"name": name.into()});
    if let Some(n) = note {
        v["note"] = json!(n);
    }
    v
}
fn code(name: impl Into<String>, code: impl Into<String>) -> Value {
    json!({"name": name.into(), "code": code.into()})
}
fn deep(mut v: Value) -> Value {
    v["deep"] = json!(true);
    v
}

/// Sections in template order; empty ones are dropped.
struct Sections(Vec<(&'static str, &'static str, Vec<Value>)>, Lang);
impl Sections {
    fn new() -> Self {
        Sections(
            [
                ("anleitung", "Guide"),
                ("bestandteile", "Components"),
                ("ergebnis", "Result"),
                ("gebaut_in", "Built in"),
                ("verwendet_in", "Used in"),
                ("andere_wege", "Other ways"),
                ("rueckgaengig", "Undo"),
                ("voraussetzungen", "Prerequisites"),
                ("mcp", "MCP"),
                ("architektur", "Architecture"),
                ("hintergrund", "Background"),
                ("erwaehnt_in", "Mentioned in"),
            ]
            .into_iter()
            .map(|(i, t)| (i, t, vec![]))
            .collect(),
            Lang::En,
        )
    }
    fn add(&mut self, id: &str, v: Value) {
        if let Some(s) = self.0.iter_mut().find(|s| s.0 == id) {
            s.2.push(v);
        }
    }
    fn json(self) -> Value {
        let lang = self.1;
        json!(self.0.into_iter().filter(|s| !s.2.is_empty()).map(|(id, title, items)| json!({"id": id, "title": tr(lang, title), "items": items})).collect::<Vec<_>>())
    }
}

/// One MCP call as copyable text: `tool {json args}`.
fn call(tool: &str, args: Value) -> String {
    format!("{tool} {args}")
}

impl Wiki {
    /// Walk the linked modules (the app's domain module first). `core_tools` = the kernel's MCP tools
    /// (`tower_mcp::core_tools()`), optionally merged with the domain module's in the app's `tools/list` order;
    /// they attach to the first module. Every module's own `mcp_tools()` is taken from the walk (a domain tool
    /// already in `core_tools` is not added twice).
    pub fn new(mods: &[Arc<dyn Module>], core_tools: &[McpTool], c: &Connection, user: &str) -> Wiki {
        let domain = mods.first().map(|m| m.id()).unwrap_or_default();
        let mut out = vec![];
        let mut sources = vec![];
        for m in mods.iter().filter(|m| permits(c, user, m.permission())) {
            let id = m.id();
            let mut tools: Vec<ToolInfo> = vec![];
            if id == domain {
                // `core_tools` = the kernel's tools, optionally merged with the domain module's own
                let own: Vec<&str> = m.mcp_tools().iter().map(|t| t.name).collect();
                tools.extend(core_tools.iter().map(|t| ToolInfo { name: t.name, writer: t.writer, module: id, kernel: !own.contains(&t.name), def: (t.def)() }));
            }
            // the domain module's own tools may already be in `core_tools` (the app's full tools/list order)
            let own: Vec<McpTool> = m.mcp_tools().into_iter().filter(|t| !tools.iter().any(|x| x.name == t.name)).collect();
            tools.extend(own.iter().map(|t| ToolInfo { name: t.name, writer: t.writer, module: id, kernel: false, def: (t.def)() }));
            if let Some(s) = m.wiki_source() {
                sources.push((id, s));
            }
            out.push(ModInfo {
                id,
                label: m.label(),
                permission: m.permission(),
                actions: m.row_actions().iter().filter(|a| permits(c, user, a.permission)).copied().collect(),
                jobs: m.job_kinds().to_vec(),
                tools,
                migrations: m.migrations().iter().map(|x| x.name).collect(),
                has_ui: m.ui_js().is_some(),
                entities: m.entities().iter().map(|e| e.key).collect(),
                crate_dir: m.crate_dir(),
            });
        }
        Wiki { mods: out, domain, docs: Docs::empty(), lang: Lang::En, sources }
    }

    /// Attach the prose layer (`Docs::load(&wiki_docs::default_root())` on the server).
    pub fn with_docs(mut self, docs: Docs) -> Wiki {
        self.docs = docs;
        self
    }

    /// Generated text in `lang` (and guides from `guides/de/` when the docs were loaded with it).
    pub fn with_lang(mut self, lang: Lang) -> Wiki {
        self.lang = lang;
        self
    }

    /// A linked module the viewer sees.
    pub fn module(&self, id: &str) -> Option<&ModInfo> {
        self.mods.iter().find(|m| m.id == id)
    }
    fn tools(&self) -> impl Iterator<Item = &ToolInfo> {
        self.mods.iter().flat_map(|m| m.tools.iter())
    }
    fn tool(&self, name: &str) -> Option<&ToolInfo> {
        self.tools().find(|t| t.name == name)
    }
    /// Owning module of an entity (the module that declares it; else the domain module).
    fn entity_module(&self, ek: &str) -> &'static str {
        self.mods.iter().find(|m| m.entities.contains(&ek)).map(|m| m.id).unwrap_or(self.domain)
    }
    /// The module's crate dir as declared ([`Module::crate_dir`]) or by convention.
    pub fn crate_of(&self, module: &str) -> String {
        match self.module(module).and_then(|m| m.crate_dir) {
            Some(d) => d.to_string(),
            None => crate_of(module, self.domain),
        }
    }
    /// Display name of a module id (its label; the id when the viewer does not see the module).
    fn module_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.module(id).map(|m| m.label).unwrap_or(id)
    }
    /// Nav hover card (ADR 0020 §3d): a module id or entity key → `{head, body}` for the nav tooltip —
    /// head = the name (an entity nav names its own door; a page nav the module; the client puts the door's icon
    /// in front, from its one icon path), body = the plain-text excerpt of the module's lead in the docs dir
    /// (`modules/<id>.md`, runtime-read like all prose).
    /// None = the viewer does not see the module, or the docs carry no lead for it.
    pub fn lead_of(&self, id: &str) -> Option<Value> {
        // a wiki-style token ("entity:cases", "module:files") names the same door as the bare id
        let id = match id.split_once(':') {
            Some((p, rest)) if p == "entity" || p == "module" => rest,
            None => id,
            _ => return None,
        };
        let (name, mid) = match registry().get(id) {
            Some(e) => (e.label, self.entity_module(id)),
            None => {
                let m = self.module(id)?;
                (m.label, m.id)
            }
        };
        let lead = self.docs.module_leads.get(mid).cloned().or_else(|| {
            self.docs.prose_of(&format!("module:{mid}")).into_iter().next().map(|(_, md)| md)
        })?;
        let body = wiki_docs::lead_excerpt(&lead, 300);
        if body.is_empty() {
            return None;
        }
        Some(json!({"head": name, "body": body}))
    }
    /// Actions of one module, merged by id (row + selection scope of the same id = one page), in declared order.
    fn action_groups<'a>(&self, m: &'a ModInfo) -> Vec<(&'static str, Vec<&'a RowAction>)> {
        let mut g: Vec<(&'static str, Vec<&RowAction>)> = vec![];
        for a in &m.actions {
            match g.iter_mut().find(|x| x.0 == a.id) {
                Some(x) => x.1.push(a),
                None => g.push((a.id, vec![a])),
            }
        }
        g
    }
    /// MCP tools whose inputSchema takes `database` with this entity in its enum (real schema read).
    fn tools_for_entity(&self, ek: &str) -> Vec<&ToolInfo> {
        self.tools()
            .filter(|t| {
                let p = &t.def["inputSchema"]["properties"];
                p["database"]["enum"].as_array().is_some_and(|a| a.iter().any(|x| x == ek))
                    || registry().get(ek).is_some_and(|e| e.tool_args.iter().any(|k| !p[*k].is_null()))
            })
            .collect()
    }

    // ── index ───────────────────────────────────────────────────────────────

    pub fn index(&self) -> Vec<IndexEntry> {
        let reg = registry();
        let mut v = vec![];
        let e = |key: String, name: String, icon: &str, category, subgroup: String| IndexEntry { key, name, icon: icon.to_string(), category, subgroup };
        for ent in &reg.entities {
            let m = self.entity_module(ent.key);
            v.push(e(format!("entity:{}", ent.key), ent.label.to_string(), ent.icon, "data", self.module(m).map(|x| x.label).unwrap_or(m).to_string()));
        }
        for ent in &reg.entities {
            for f in ent.fields.iter().filter(|f| f.rel.is_some()) {
                let t = reg.get(f.rel.as_ref().unwrap().target).map(|x| x.label).unwrap_or("?");
                v.push(e(format!("rel:{}.{}", ent.key, f.key), format!("{} → {}", ent.singular, t), "⇄", "data", tr(self.lang, "Relations").into()));
            }
        }
        for ent in &reg.entities {
            for f in &ent.fields {
                v.push(e(format!("field:{}.{}", ent.key, f.key), f.label.to_string(), field_icon(f), "fields", format!("{} {}", ent.icon, ent.label)));
            }
        }
        for m in &self.mods {
            for (id, acts) in self.action_groups(m) {
                let a = acts[0];
                v.push(e(format!("action:{}.{id}", m.id), action_name(a), if a.icon.is_empty() { "⚡" } else { a.icon }, "actions", m.label.to_string()));
            }
            for j in &m.jobs {
                v.push(e(format!("job:{}.{}", m.id, j.kind), j.label.to_string(), "⚙", "actions", m.label.to_string()));
            }
        }
        for t in self.tools() {
            let ml = self.module(t.module).map(|m| m.label).unwrap_or(t.module);
            v.push(e(format!("mcp:{}", t.name), t.name.to_string(), if t.writer { "✎" } else { "🔌" }, "mcp", ml.to_string()));
        }
        for m in &self.mods {
            v.push(e(format!("module:{}", m.id), m.label.to_string(), "🧩", "modules", tr(self.lang, "Modules").into()));
        }
        for c in CONCEPTS {
            let cat = if c.key.starts_with("ui:") { "ui" } else { "platform" };
            v.push(e(c.key.to_string(), crate::app::fill(c.name), c.icon, cat, c.group.to_string()));
        }
        for a in &self.docs.adrs {
            v.push(e(format!("adr:{}", a.num), format!("{} · {}", a.num, a.title), "⚖", "adr", if a.archived { tr(self.lang, "Implemented (archive)").into() } else { tr(self.lang, "Open / in progress").into() }));
        }
        for t in &self.docs.terms {
            v.push(e(format!("term:{}", t.slug), t.name.replace('`', ""), "📖", "terms", t.group.clone()));
        }
        for (_, s) in &self.sources {
            v.extend(s.entries(self));
        }
        // guides lead the index (first tab), in their numbered order, grouped by their frontmatter `group`
        let mut g: Vec<IndexEntry> = self
            .docs
            .guides
            .iter()
            .map(|x| {
                let group = if x.group.is_empty() { tr(self.lang, "General").to_string() } else { x.group.clone() };
                e(format!("guide:{}", x.slug), x.title.clone(), "📘", "guides", group)
            })
            .collect();
        g.append(&mut v);
        g
    }

    /// Every key of [`Wiki::index`] (the test walks them all).
    pub fn keys(&self) -> Vec<String> {
        self.index().into_iter().map(|e| e.key).collect()
    }

    // ── pages ───────────────────────────────────────────────────────────────

    /// One page; `c` reads live data (select options, the record's values); `record` = a row id of the
    /// page's entity. `Ok(None)` = unknown key.
    pub fn page(&self, c: Option<&Connection>, key: &str, record: Option<i64>) -> Result<Option<Value>> {
        // a key without `:` (`repos`) can only be a module source's
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let mut source = None;
        let reg = registry();
        let mut page = match kind {
            "entity" => match reg.get(rest) {
                Some(e) => self.entity_page(c, e, record)?,
                None => return Ok(None),
            },
            "field" | "rel" => {
                let Some((ek, fk)) = rest.split_once('.') else { return Ok(None) };
                let Some(e) = reg.get(ek) else { return Ok(None) };
                let Some(f) = e.field(fk) else { return Ok(None) };
                if kind == "rel" {
                    if f.rel.is_none() {
                        return Ok(None);
                    }
                    self.rel_page(e, f)
                } else {
                    self.field_page(c, e, f, record)?
                }
            }
            "module" => match self.module(rest) {
                Some(m) => self.module_page(m),
                None => return Ok(None),
            },
            "action" => {
                let Some((mid, aid)) = rest.split_once('.') else { return Ok(None) };
                let Some(m) = self.module(mid) else { return Ok(None) };
                let acts: Vec<&RowAction> = m.actions.iter().filter(|a| a.id == aid).collect();
                if acts.is_empty() {
                    return Ok(None);
                }
                self.action_page(m, &acts, record)
            }
            "job" => {
                let Some((mid, jk)) = rest.split_once('.') else { return Ok(None) };
                let Some(m) = self.module(mid) else { return Ok(None) };
                let Some(j) = m.jobs.iter().find(|j| j.kind == jk) else { return Ok(None) };
                self.job_page(m, j)
            }
            "mcp" => match self.tool(rest) {
                Some(t) => self.mcp_page(t, record),
                None => return Ok(None),
            },
            "ui" | "platform" => match concept(key) {
                Some(cn) => self.concept_page(cn),
                None => return Ok(None),
            },
            "adr" => match self.docs.adr(rest) {
                Some(a) => self.adr_page(a),
                None => return Ok(None),
            },
            "term" => match self.docs.term(rest) {
                Some(t) => self.term_page(t),
                None => return Ok(None),
            },
            "guide" => match self.docs.guide(rest) {
                Some(g) => self.guide_page(g),
                None => return Ok(None),
            },
            _ => match self.sources.iter().find_map(|(mid, s)| s.page(self, key).map(|p| (*mid, p))) {
                Some((mid, p)) => {
                    source = Some(mid);
                    p
                }
                None => return Ok(None),
            },
        };
        page["key"] = json!(key);
        let index = self.index();
        if let Some(e) = index.iter().find(|e| e.key == key) {
            page["category"] = json!(e.category);
            page["subgroup"] = json!(e.subgroup);
        }
        // Part 3 sections, always last in template order: Architektur (Tiefe only), Hintergrund, Erwähnt in
        let names: HashMap<&str, (&str, &str)> = index.iter().map(|e| (e.key.as_str(), (e.icon.as_str(), e.name.as_str()))).collect();
        let name_of = |k: &str| names.get(k).map(|(i, n)| (i.to_string(), n.to_string()));
        // the head block: where this lives (layer › repo › crate › module) and what the glossary calls it; a source
        // page about a repo itself (`"repo": "<dir>"`) is placed in that repo, not in its module's
        let own_repo = source.and(page["repo"].as_str()).map(|r| Place { layer: self.layer_of(r), repo: r.to_string(), unit: String::new(), module: None });
        if let Some(pl) = own_repo.or_else(|| self.place(kind, rest, source)) {
            let pj = self.place_json(&pl, kind, rest, &page, &|k| names.contains_key(k));
            page["place"] = pj;
        }
        let mut extra = vec![];
        let arch = self.architektur(key, kind, rest);
        if !arch.is_empty() {
            extra.push(json!({"id": "architektur", "title": tr(self.lang, "Architecture"), "items": arch}));
        }
        let bg = self.hintergrund(key, kind, &name_of);
        if !bg.is_empty() {
            extra.push(json!({"id": "hintergrund", "title": tr(self.lang, "Background"), "items": bg}));
        }
        if kind != "guide" {
            let mut seen = vec![];
            let mut ein = vec![];
            for l in self.docs.guide_links().into_iter().filter(|l| l.kind == "wiki" && l.target == key) {
                if seen.contains(&(l.guide.clone(), l.step.clone())) {
                    continue;
                }
                seen.push((l.guide.clone(), l.step.clone()));
                let g = self.docs.guide(&l.guide).map(|g| format!("{}. {}", g.n, g.title)).unwrap_or(l.guide.clone());
                ein.push(slot(format!("guide:{}", l.guide), g, "📘", Some(l.step)));
            }
            if !ein.is_empty() {
                extra.push(json!({"id": "erwaehnt_in", "title": tr(self.lang, "Mentioned in"), "items": ein}));
            }
        }
        if let Some(a) = page["sections"].as_array_mut() {
            a.extend(extra);
        }
        fill_app(&mut page);
        Ok(Some(page))
    }

    /// Staleness guard (ADR 0014 §3a): every `[[wiki:…]]` / `[[open:…]]` in guides and marker prose that does
    /// not resolve, plus markers for unknown keys. The app's test runs it over its real docs and FAILS.
    pub fn dead_links(&self) -> Vec<String> {
        let mut dead = vec![];
        let ok = |kind: &str, t: &str| if kind == "wiki" { self.page(None, t, None).ok().flatten().is_some() } else { self.address_ok(t) };
        for l in self.docs.guide_links() {
            if !ok(l.kind, &l.target) {
                dead.push(format!("guide {} › {}: [[{}:{}]]", l.guide, l.step, l.kind, l.target));
            }
        }
        let mut keys: Vec<&String> = self.docs.prose.keys().collect();
        keys.sort();
        for k in keys {
            for (src, md) in &self.docs.prose[k] {
                for (kind, t, _) in wiki_docs::links_in(md) {
                    if !ok(kind, &t) {
                        dead.push(format!("{src} ({k}): [[{kind}:{t}]]"));
                    }
                }
            }
            // module leads are automatic (modules/<id>.md): a doc for a module this build does not link is fine
            let auto = k.strip_prefix("module:").is_some_and(|id| self.docs.prose[k].iter().all(|(src, _)| *src == format!("modules/{id}.md")));
            // the docs root is shared by several apps: a marker inside `modules/<id>.md` of a module this build does
            // not link belongs to another app's build — not dead here
            let foreign = self.docs.prose[k].iter().all(|(src, _)| {
                src.strip_prefix("modules/").and_then(|f| f.strip_suffix(".md")).is_some_and(|id| self.module(id).is_none())
            });
            if !auto && !foreign && self.page(None, k, None).ok().flatten().is_none() {
                dead.push(format!("marker for unknown key {k} ({})", self.docs.prose[k][0].0));
            }
        }
        dead
    }

    /// Report (never an error): index keys without authored prose, per category.
    pub fn prose_missing(&self) -> Vec<(&'static str, Vec<String>)> {
        let mut miss: Vec<(&'static str, Vec<String>)> = vec![];
        for e in self.index() {
            let has = matches!(e.key.split(':').next(), Some("guide" | "adr" | "term")) || !self.docs.prose_of(&e.key).is_empty();
            if !has {
                match miss.iter_mut().find(|m| m.0 == e.category) {
                    Some(m) => m.1.push(e.key),
                    None => miss.push((e.category, vec![e.key])),
                }
            }
        }
        miss
    }

    /// The guard both apps assert empty: every `entity:` / `module:` index key of the real build without
    /// authored prose. (Actions / jobs fall back to their module's prose, so they need none of their own.)
    pub fn prose_required_missing(&self) -> Vec<String> {
        self.prose_missing()
            .into_iter()
            .flat_map(|(_, keys)| keys)
            .filter(|k| k.starts_with("entity:") || k.starts_with("module:"))
            .collect()
    }

    /// Is `addr` an app address the UI can open (`[[open:…]]` targets)? Same grammar as app.js' hash router:
    /// `start` · `history` · `review` · `e=<entity>[&v=<view id>][&row=<id>&re=<entity>]` · `wiki=<key>`.
    pub fn address_ok(&self, addr: &str) -> bool {
        let a = addr.trim_start_matches('#');
        if a.is_empty() {
            return false;
        }
        let reg = registry();
        let mut any = false;
        for part in a.split('&') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            let ok = match k {
                "start" | "history" | "review" => v.is_empty(),
                "e" | "re" => reg.get(v).is_some(),
                "v" | "row" => v.is_empty() || v.parse::<i64>().is_ok(),
                "wiki" => self.page(None, v, None).ok().flatten().is_some(),
                _ => false,
            };
            if !ok {
                return false;
            }
            any = any || matches!(k, "start" | "history" | "review" | "e" | "wiki");
        }
        any
    }

    fn record_of(&self, c: Option<&Connection>, e: &Entity, record: Option<i64>) -> Result<Option<serde_json::Map<String, Value>>> {
        match (c, record) {
            (Some(c), Some(id)) => crate::query::get_row(c, e, id),
            _ => Ok(None),
        }
    }

    fn entity_page(&self, c: Option<&Connection>, e: &Entity, record: Option<i64>) -> Result<Value> {
        let reg = registry();
        let mid = self.entity_module(e.key);
        let row = self.record_of(c, e, record)?;
        let vals = row.as_ref().and_then(|r| r.get("values")).cloned().unwrap_or(Value::Null);
        let n_comp = e.fields.iter().filter(|f| f.computed).count();
        let mut stats = vec![
            stat(tr(self.lang, "Key"), e.key),
            stat(tr(self.lang, "Singular"), e.singular),
            stat(tr(self.lang, "Fields"), fill(tr(self.lang, "{0} ({1} computed)"), &[&e.fields.len(), &n_comp])),
            stat(tr(self.lang, "Title field"), e.title_field),
            stat(tr(self.lang, "Module"), self.module_name(mid)),
            deep_stat(tr(self.lang, "Table"), e.table),
        ];
        if let Some((it, own)) = e.image_table.filter(|_| e.has_images) {
            stats.push(stat(tr(self.lang, "Images"), tr(self.lang, "yes (image strip)")));
            stats.push(deep_stat(tr(self.lang, "Image table"), format!("{it}.{own}")));
        }
        let mut s = Sections::new();
        s.1 = self.lang;
        for f in &e.fields {
            let mut it = slot(format!("field:{}.{}", e.key, f.key), f.label, field_icon(f), Some(format!("{}{}", kind_name(f.kind, self.lang), if f.computed { tr(self.lang, " · computed") } else { "" })));
            if row.is_some() {
                it["value"] = json!(value_text(f, &vals[f.key], self.lang));
            }
            s.add("bestandteile", it);
        }
        s.add("gebaut_in", slot(format!("module:{mid}"), self.module(mid).map(|m| m.label).unwrap_or(mid), "🧩", None));
        s.add("gebaut_in", deep(line(format!("{}/src/schema.rs", self.crate_of(mid)), Some(tr(self.lang, "Registry: entity + fields").into()))));
        // incoming relations: fields of any entity that point here
        for o in &reg.entities {
            for f in o.fields.iter().filter(|f| f.rel.as_ref().is_some_and(|r| r.target == e.key)) {
                s.add("verwendet_in", slot(format!("rel:{}.{}", o.key, f.key), format!("{} · {}", o.label, f.label), "⇄", Some(tr(self.lang, "relation to here").into())));
            }
        }
        for m in &self.mods {
            for (id, acts) in self.action_groups(m) {
                if acts.iter().any(|a| a.entity == e.key) {
                    let a = acts[0];
                    s.add("verwendet_in", slot(format!("action:{}.{id}", m.id), action_name(a), if a.icon.is_empty() { "⚡" } else { a.icon }, Some(fill(tr(self.lang, "Action · {0}"), &[&m.label]))));
                }
            }
        }
        let tools = self.tools_for_entity(e.key);
        for t in &tools {
            s.add("verwendet_in", slot(format!("mcp:{}", t.name), t.name, if t.writer { "✎" } else { "🔌" }, Some(tr(self.lang, if t.writer { "MCP · writing" } else { "MCP · reading" }).into())));
        }
        s.add("andere_wege", line(tr(self.lang, "UI"), Some(fill(tr(self.lang, "Sidebar → {0} {1} (table, gallery, list, board, chart) · detail page per record"), &[&e.icon, &e.label]))));
        if !tools.is_empty() {
            s.add("andere_wege", line(tr(self.lang, "MCP (Hermes)"), Some(tools.iter().map(|t| t.name).collect::<Vec<_>>().join(", "))));
        }
        s.add("rueckgaengig", line(tr(self.lang, "Every change = one audit batch"), Some(tr(self.lang, "Undo (Ctrl/⌘+Z) reverts the last batch (tower_core::write::undo)").into())));
        s.add("rueckgaengig", line(tr(self.lang, "Delete = trash"), Some(tr(self.lang, "deleted_at is set; restore from the trash (write::set_trashed)").into())));
        let id_ex = record.unwrap_or(1);
        if self.tool("get").is_some() {
            s.add("mcp", code(tr(self.lang, if record.is_some() { "Read this record" } else { "Read a record (example id)" }), call("get", json!({"database": e.key, "id": id_ex}))));
        }
        if self.tool("find").is_some() {
            s.add("mcp", code(tr(self.lang, "Search"), call("find", json!({"database": e.key, "query": "…", "limit": 10}))));
        }
        if let (Some(r), Some(_)) = (&row, self.tool("history")) {
            let _ = r;
            s.add("mcp", code(tr(self.lang, "History of this record"), call("history", json!({"database": e.key, "id": id_ex, "limit": 10}))));
        }
        Ok(self.wrap("entity", vec![tr(self.lang, "Entity"), tr(self.lang, "Table"), "MCP"], e.label, e.icon, stats, s, e, row))
    }

    fn wrap(&self, kind: &str, kinds: Vec<&str>, name: &str, icon: &str, stats: Vec<Value>, s: Sections, e: &Entity, row: Option<serde_json::Map<String, Value>>) -> Value {
        let mut p = json!({"kind": kind, "kinds": kinds, "name": name, "icon": icon, "stats": stats, "sections": s.json()});
        if let Some(r) = row {
            p["record"] = json!({"entity": e.key, "id": r["id"], "title": r["title"], "version": r["version"]});
        }
        p
    }

    fn field_page(&self, c: Option<&Connection>, e: &Entity, f: &Field, record: Option<i64>) -> Result<Value> {
        let mid = self.entity_module(e.key);
        let row = self.record_of(c, e, record)?;
        let mut stats = vec![
            stat(tr(self.lang, "Key"), format!("{}.{}", e.key, f.key)),
            stat(tr(self.lang, "Type"), kind_name(f.kind, self.lang)),
            stat(tr(self.lang, "Editable"), tr(self.lang, if f.editable { "yes" } else { "no" })),
            stat(tr(self.lang, "Origin"), tr(self.lang, if f.computed { "computed (formula)" } else if f.col.is_some() { "stored (column)" } else { "automatic" })),
        ];
        if let Some(g) = f.group {
            stats.push(stat(tr(self.lang, "Section"), g));
        }
        if let Some(p) = f.prefix {
            stats.push(stat(tr(self.lang, "Prefix"), p));
        }
        stats.push(deep_stat("Kind (API)", kind_key(f.kind)));
        if let Some(cl) = f.col {
            stats.push(deep_stat(tr(self.lang, "Column"), format!("{}.{}", e.table, cl)));
        }
        if let Some(r) = &row {
            let v = &r["values"][f.key];
            stats.insert(0, stat(tr(self.lang, "Value (this record)"), value_text(f, v, self.lang)));
        }
        let mut s = Sections::new();
        s.1 = self.lang;
        s.add("bestandteile", slot(format!("entity:{}", e.key), e.label, e.icon, Some(tr(self.lang, "Entity").into())));
        if let Some(rel) = &f.rel {
            if let Some(t) = registry().get(rel.target) {
                s.add("bestandteile", slot(format!("entity:{}", t.key), t.label, t.icon, Some(tr(self.lang, if rel.many { "Target · many" } else { "Target · one" }).into())));
            }
            s.add("bestandteile", slot(format!("rel:{}.{}", e.key, f.key), format!("{} → {}", e.singular, rel.target), "⇄", Some(tr(self.lang, "Relation").into())));
        }
        if let Some((se, sf)) = f.options_from {
            s.add("bestandteile", slot(format!("field:{se}.{sf}"), format!("{se}.{sf}"), "◉", Some(tr(self.lang, "Options come from there").into())));
        }
        if matches!(f.kind, Kind::Select | Kind::Status | Kind::Multi) {
            if let Some(c) = c {
                let opts = crate::load_options(c)?;
                let k = f.options_from.map(|(a, b)| format!("{a}.{b}")).unwrap_or_else(|| format!("{}.{}", e.key, f.key));
                if let Some(list) = opts.get(&k) {
                    let names: Vec<&str> = list.iter().map(|o| o.name.as_str()).collect();
                    s.add("bestandteile", line(fill(tr(self.lang, "Options ({0})"), &[&names.len()]), Some(names.join(" · "))));
                }
            }
        }
        if f.computed {
            s.add("bestandteile", deep(code(tr(self.lang, "Formula (SQL over row t)"), f.expr.clone())));
        }
        s.add("gebaut_in", slot(format!("module:{mid}"), self.module(mid).map(|m| m.label).unwrap_or(mid), "🧩", None));
        s.add("gebaut_in", deep(line(format!("{}/src/schema.rs", self.crate_of(mid)), Some(fill(tr(self.lang, "Entity {0} · field {1}"), &[&e.key, &f.key])))));
        if f.kind == Kind::Relation {
            // reverse direction: fields on the target that point back
            if let Some(t) = f.rel.as_ref().and_then(|r| registry().get(r.target)) {
                for b in t.fields.iter().filter(|b| b.rel.as_ref().is_some_and(|r| r.target == e.key)) {
                    s.add("verwendet_in", slot(format!("field:{}.{}", t.key, b.key), format!("{} · {}", t.label, b.label), "⇄", Some(tr(self.lang, "reverse direction").into())));
                }
            }
        }
        for o in &registry().entities {
            for x in o.fields.iter().filter(|x| x.options_from == Some((e.key, f.key))) {
                s.add("verwendet_in", slot(format!("field:{}.{}", o.key, x.key), format!("{} · {}", o.label, x.label), field_icon(x), Some(tr(self.lang, "takes over the options").into())));
            }
        }
        if f.editable {
            s.add("andere_wege", line(tr(self.lang, "UI"), Some(tr(self.lang, "Click the cell in the table or the property on the detail page").into())));
            if self.tool("update").is_some() {
                s.add("andere_wege", slot("mcp:update", "update", "✎", Some(tr(self.lang, "MCP, writer role").into())));
            }
            s.add("rueckgaengig", line(tr(self.lang, "Change = audit entry"), Some(tr(self.lang, "Ctrl/⌘+Z reverts the batch (write::undo); the old value is in the history entry").into())));
        } else {
            s.add("rueckgaengig", line(tr(self.lang, if f.computed { "Computed — never written" } else { "Set automatically — not editable" }), None));
        }
        let id_ex = record.unwrap_or(1);
        if self.tool("get").is_some() {
            s.add("mcp", code(tr(self.lang, if record.is_some() { "Read this record" } else { "Read (example id)" }), call("get", json!({"database": e.key, "id": id_ex}))));
        }
        if self.tool("find").is_some() {
            s.add("mcp", code(tr(self.lang, "Field in a list"), call("find", json!({"database": e.key, "fields": [e.title_field, f.key], "limit": 10}))));
        }
        if f.editable && self.tool("update").is_some() {
            let cur = row.as_ref().map(|r| r["values"][f.key].clone()).unwrap_or(Value::Null);
            let mut args = json!({"database": e.key, "id": id_ex, "changes": {f.key: cur}});
            if let Some(r) = &row {
                args["version"] = r["version"].clone();
            }
            s.add("mcp", code(tr(self.lang, "Change (writer; version from get)"), call("update", args)));
        }
        Ok(self.wrap("field", vec![tr(self.lang, "Field"), tr(self.lang, if f.computed { "Formula" } else { "Column" })], f.label, field_icon(f), stats, s, e, row))
    }

    fn rel_page(&self, e: &Entity, f: &Field) -> Value {
        let rel = f.rel.as_ref().expect("relation");
        let reg = registry();
        let t = reg.get(rel.target);
        let mut stats = vec![
            stat(tr(self.lang, "From"), format!("{} · {}", e.label, f.label)),
            stat(tr(self.lang, "To"), t.map(|t| t.label).unwrap_or(rel.target)),
            stat(tr(self.lang, "Count"), tr(self.lang, if rel.many { "many" } else { "one" })),
            stat(tr(self.lang, "Editable"), tr(self.lang, if f.editable { "yes" } else { "no (derived)" })),
        ];
        if let Some(fk) = rel.fk_col {
            stats.push(deep_stat(tr(self.lang, "Storage"), fill(tr(self.lang, "Foreign key {0}"), &[&format!("{}.{fk}", e.table)])));
        } else if let Some((jt, a, b)) = rel.join {
            stats.push(deep_stat(tr(self.lang, "Storage"), fill(tr(self.lang, "Join table {0}"), &[&format!("{jt}({a}, {b})")])));
        } else {
            stats.push(deep_stat(tr(self.lang, "Storage"), tr(self.lang, "none — computed from other tables")));
        }
        let mut s = Sections::new();
        s.1 = self.lang;
        s.add("bestandteile", slot(format!("entity:{}", e.key), e.label, e.icon, Some(tr(self.lang, "Source").into())));
        s.add("bestandteile", slot(format!("field:{}.{}", e.key, f.key), f.label, "⇄", Some(tr(self.lang, "Field").into())));
        if let Some(t) = t {
            s.add("bestandteile", slot(format!("entity:{}", t.key), t.label, t.icon, Some(tr(self.lang, "Target").into())));
            for b in t.fields.iter().filter(|b| b.rel.as_ref().is_some_and(|r| r.target == e.key)) {
                s.add("verwendet_in", slot(format!("rel:{}.{}", t.key, b.key), format!("{} · {}", t.label, b.label), "⇄", Some(tr(self.lang, "reverse direction").into())));
            }
        }
        s.add("bestandteile", deep(code(tr(self.lang, "ids SQL"), rel.ids_sql.clone())));
        s.add("gebaut_in", deep(line(format!("{}/src/schema.rs", self.crate_of(self.entity_module(e.key))), Some(fill(tr(self.lang, "{0}(…) in entity {1}"), &[&(if rel.fk_col.is_some() { "rel_fk" } else if rel.join.is_some() { "rel_join" } else { "rel_ro" }), &e.key])))));
        if f.editable {
            s.add("rueckgaengig", line(tr(self.lang, "Link/unlink = audit entry"), Some(tr(self.lang, "Ctrl/⌘+Z (write::undo)").into())));
        }
        if f.editable && self.tool("update").is_some() {
            s.add("mcp", code(tr(self.lang, "Link (writer; ids)"), call("update", json!({"database": e.key, "id": 1, "changes": {f.key: if rel.many { json!([2, 3]) } else { json!(2) }}}))));
        }
        let mut p = json!({"kind": "rel", "kinds": [tr(self.lang, "Relation")], "name": format!("{} → {}", e.singular, t.map(|t| t.label).unwrap_or(rel.target)), "icon": "⇄", "stats": stats, "sections": s.json()});
        p["entity"] = json!(e.key);
        p
    }

    fn module_page(&self, m: &ModInfo) -> Value {
        let n_tools = m.tools.len();
        let stats = vec![
            stat("Id", m.id),
            stat(tr(self.lang, "Name"), m.label),
            stat(tr(self.lang, "Permission"), m.permission.unwrap_or(tr(self.lang, "all signed-in users"))),
            stat(tr(self.lang, "Actions"), self.action_groups(m).len() as i64),
            stat(tr(self.lang, "Jobs"), m.jobs.len() as i64),
            stat(tr(self.lang, "MCP tools"), n_tools as i64),
            deep_stat(tr(self.lang, "Crate"), self.crate_of(m.id)),
            deep_stat(tr(self.lang, "Migrations"), m.migrations.len() as i64),
            deep_stat(tr(self.lang, "Routes"), if m.id == self.domain { tr(self.lang, "Core REST /api/…").to_string() } else { format!("/api/m/{}/…", m.id) }),
            deep_stat(tr(self.lang, "UI script"), if m.has_ui { format!("{}/ui/{}.js (in /modules.js)", self.crate_of(m.id), m.id) } else { "—".into() }),
        ];
        let mut s = Sections::new();
        s.1 = self.lang;
        for ek in &m.entities {
            if let Some(e) = registry().get(ek) {
                s.add("bestandteile", slot(format!("entity:{ek}"), e.label, e.icon, Some(tr(self.lang, "Entity").into())));
            }
        }
        for (id, acts) in self.action_groups(m) {
            let a = acts[0];
            s.add("bestandteile", slot(format!("action:{}.{id}", m.id), action_name(a), if a.icon.is_empty() { "⚡" } else { a.icon }, Some(tr(self.lang, "Action").into())));
        }
        for j in &m.jobs {
            s.add("bestandteile", slot(format!("job:{}.{}", m.id, j.kind), j.label, "⚙", Some(tr(self.lang, "Job").into())));
        }
        for t in &m.tools {
            s.add("bestandteile", slot(format!("mcp:{}", t.name), t.name, if t.writer { "✎" } else { "🔌" }, Some("MCP".into())));
        }
        if !m.migrations.is_empty() {
            s.add("bestandteile", deep(line(fill(tr(self.lang, "Migrations ({0})"), &[&m.migrations.len()]), Some(m.migrations.join(" · ")))));
        }
        s.add("gebaut_in", deep(line(format!("{}/", self.crate_of(m.id)), Some("impl Module (tower_core::module::Module)".to_string()))));
        s.add("gebaut_in", deep(line("crates/{APP_BIN}-server/src/main.rs", Some(tr(self.lang, "modules(): a Cargo feature switches the module on").into()))));
        if let Some(p) = m.permission {
            s.add("voraussetzungen", line(fill(tr(self.lang, "Permission {0}"), &[&p]), None));
        }
        json!({"kind": "module", "kinds": [tr(self.lang, "Module"), tr(self.lang, "Crate")], "name": m.label, "icon": "🧩", "stats": stats, "sections": s.json()})
    }

    fn action_page(&self, m: &ModInfo, acts: &[&RowAction], record: Option<i64>) -> Value {
        let a = acts[0];
        let scope = |x: &RowAction| tr(self.lang, if x.scope == ActionScope::Row { "Detail page (one row)" } else { "Selection (several rows)" });
        let kind = |x: &RowAction| match x.kind {
            ActionKind::Job => "Job",
            ActionKind::Route => "Route",
            ActionKind::Ui => tr(self.lang, "UI only"),
        };
        let ent = registry().get(a.entity);
        let mut stats = vec![
            stat(tr(self.lang, "Key"), format!("{}.{}", m.id, a.id)),
            stat(tr(self.lang, "Module"), m.label),
            stat(tr(self.lang, "Entity"), ent.map(|e| e.label).unwrap_or(a.entity)),
            stat(tr(self.lang, "Where"), acts.iter().map(|x| scope(x)).collect::<Vec<_>>().join(" · ")),
            stat(tr(self.lang, "Kind"), kind(a)),
            stat(tr(self.lang, "Permission"), a.permission.unwrap_or(tr(self.lang, "everyone who sees the entity"))),
        ];
        if a.hidden {
            stats.push(stat(tr(self.lang, "Visible"), tr(self.lang, "no (hidden; still callable via MCP/job)")));
        }
        stats.push(deep_stat("target", a.target));
        let mut s = Sections::new();
        s.1 = self.lang;
        for x in acts {
            s.add("bestandteile", line(format!("{} {}", x.icon, x.label).trim().to_string(), Some(format!("{} — {}", scope(x), x.title))));
        }
        for x in acts {
            match x.kind {
                ActionKind::Job => {
                    if m.jobs.iter().any(|j| j.kind == x.target) {
                        let j = m.jobs.iter().find(|j| j.kind == x.target).unwrap();
                        s.add("ergebnis", slot(format!("job:{}.{}", m.id, j.kind), j.label, "⚙", Some(format!("Job {}", j.kind))));
                    } else {
                        s.add("ergebnis", line(format!("Job {}", x.target), None));
                    }
                }
                ActionKind::Route => s.add("ergebnis", deep(line(format!("POST /api/m/{}/{}", m.id, x.target.trim_start_matches('/')), None))),
                ActionKind::Ui => s.add("ergebnis", line(fill(tr(self.lang, "UI handler {0}"), &[&x.target]), Some(tr(self.lang, "opens a UI of the module").into()))),
            }
        }
        s.add("gebaut_in", slot(format!("module:{}", m.id), m.label, "🧩", None));
        s.add("gebaut_in", deep(line(format!("{}/src", self.crate_of(m.id)), Some(tr(self.lang, "ROW_ACTIONS (Rust, as data)").into()))));
        if m.has_ui {
            s.add("gebaut_in", deep(line(format!("{}/ui/{}.js", self.crate_of(m.id), m.id), Some(format!("Handler zw.registerModule → actions['{}']", a.id)))));
        }
        if let Some(e) = ent {
            s.add("verwendet_in", slot(format!("entity:{}", e.key), e.label, e.icon, None));
        }
        if a.visible_if == Some("live") {
            s.add("voraussetzungen", line(tr(self.lang, "Record not in the trash"), Some("visible_if = live".into())));
        }
        if let Some(p) = a.permission {
            s.add("voraussetzungen", line(fill(tr(self.lang, "Permission {0}"), &[&p]), None));
        }
        if a.kind == ActionKind::Job && m.tools.iter().any(|t| t.name.contains(a.target)) {
            for t in m.tools.iter().filter(|t| t.name.contains(a.target)) {
                s.add("andere_wege", slot(format!("mcp:{}", t.name), t.name, "🔌", None));
            }
        }
        if let Some(id) = record {
            s.add("mcp", line(fill(tr(self.lang, "Opened from record #{0}"), &[&id]), None));
        }
        json!({"kind": "action", "kinds": [tr(self.lang, "Action"), kind(a)], "name": action_name(a), "icon": if a.icon.is_empty() { "⚡" } else { a.icon }, "stats": stats, "sections": s.json()})
    }

    fn job_page(&self, m: &ModInfo, j: &JobKind) -> Value {
        let stats = vec![stat(tr(self.lang, "Kind"), j.kind), stat(tr(self.lang, "Name"), j.label), stat(tr(self.lang, "Module"), m.label), deep_stat(tr(self.lang, "Start"), format!("POST /api/m/{}/jobs {{kind: \"{}\", ids}}", m.id, j.kind))];
        let mut s = Sections::new();
        s.1 = self.lang;
        s.add("gebaut_in", slot(format!("module:{}", m.id), m.label, "🧩", None));
        s.add("gebaut_in", deep(line(format!("{}/src", self.crate_of(m.id)), Some(tr(self.lang, "JOB_KINDS + worker").into()))));
        for (id, acts) in self.action_groups(m) {
            if acts.iter().any(|a| a.kind == ActionKind::Job && a.target == j.kind) {
                let a = acts[0];
                s.add("verwendet_in", slot(format!("action:{}.{id}", m.id), action_name(a), if a.icon.is_empty() { "⚡" } else { a.icon }, Some(tr(self.lang, "starts this job").into())));
            }
        }
        s.add("ergebnis", deep(line(tr(self.lang, "Status file data/jobs/<id>.json"), Some("\"status\": running → done/error".into()))));
        json!({"kind": "job", "kinds": ["Job"], "name": j.label, "icon": "⚙", "stats": stats, "sections": s.json()})
    }

    fn mcp_page(&self, t: &ToolInfo, record: Option<i64>) -> Value {
        let schema = &t.def["inputSchema"];
        let req: Vec<&str> = schema["required"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
        let ml = self.module(t.module).map(|m| m.label).unwrap_or(t.module);
        let stats = vec![
            stat(tr(self.lang, "Name"), t.name),
            stat(tr(self.lang, "Role"), tr(self.lang, if t.writer { "writing ({ENV}_MCP_ROLE=writer)" } else { "reading (reader)" })),
            stat(tr(self.lang, "Module"), ml),
            stat(tr(self.lang, "Required fields"), if req.is_empty() { "—".to_string() } else { req.join(", ") }),
        ];
        let mut s = Sections::new();
        s.1 = self.lang;
        if let Some(props) = schema["properties"].as_object() {
            for (k, p) in props {
                let ty = p["type"].as_str().map(str::to_string).or_else(|| p["anyOf"].as_array().map(|a| a.iter().filter_map(|x| x["type"].as_str()).collect::<Vec<_>>().join(" | "))).unwrap_or_else(|| "?".into());
                let mut note = ty;
                if req.contains(&k.as_str()) {
                    note.push_str(tr(self.lang, " · required"));
                }
                if let Some(en) = p["enum"].as_array() {
                    note.push_str(&format!(" · {}", en.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("/")));
                }
                if let Some(d) = p["description"].as_str() {
                    note.push_str(&format!(" — {d}"));
                }
                s.add("bestandteile", line(k.clone(), Some(note)));
            }
        }
        s.add("bestandteile", deep(code("inputSchema", serde_json::to_string_pretty(schema).unwrap_or_default())));
        if let Some(d) = t.def["description"].as_str() {
            s.add("ergebnis", line(d, None));
        }
        s.add("gebaut_in", slot(format!("module:{}", t.module), ml, "🧩", None));
        s.add("gebaut_in", deep(line(if t.module == self.domain { "crates/{APP_BIN}-mcp/src/lib.rs".to_string() } else { format!("{}/src", self.crate_of(t.module)) }, Some(if t.module == self.domain { "core_tools()" } else { "Module::mcp_tools()" }.into()))));
        // which entities it touches (from the real `database` enum)
        if let Some(en) = schema["properties"]["database"]["enum"].as_array() {
            for ek in en.iter().filter_map(|x| x.as_str()) {
                if let Some(e) = registry().get(ek) {
                    s.add("verwendet_in", slot(format!("entity:{ek}"), e.label, e.icon, None));
                }
            }
        }
        if t.writer {
            s.add("rueckgaengig", line(tr(self.lang, "Writes via tower_core::write"), Some(tr(self.lang, "Audit batch under the MCP actor; undo in the web UI (history)").into())));
            s.add("voraussetzungen", line("{ENV}_MCP_ROLE=writer", Some(tr(self.lang, "otherwise not listed and not callable").into())));
        }
        // example call: required args with placeholders (database / id filled sensibly)
        let mut args = serde_json::Map::new();
        if let Some(props) = schema["properties"].as_object() {
            for k in &req {
                let p = &props[*k];
                let v = match (*k, p["type"].as_str()) {
                    ("database", _) => p["enum"].get(0).cloned().unwrap_or_else(|| json!(registry().entities.first().map(|e| e.key).unwrap_or_default())),
                    ("id", _) | ("product_id", _) | ("run_id", _) => json!(record.unwrap_or(1)),
                    (_, Some("integer")) | (_, Some("number")) => json!(1),
                    (_, Some("boolean")) => json!(false),
                    (_, Some("array")) => json!([]),
                    (_, Some("object")) => json!({}),
                    _ => json!("…"),
                };
                args.insert(k.to_string(), v);
            }
        }
        s.add("mcp", code(tr(self.lang, "Call"), call(t.name, Value::Object(args))));
        s.add("mcp", line(tr(self.lang, "From Hermes"), Some(fill(tr(self.lang, "Tool mcp__{APP_NAME}__{0}"), &[&t.name]))));
        json!({"kind": "mcp", "kinds": ["MCP", tr(self.lang, if t.writer { "Writing" } else { "Reading" })], "name": t.name, "icon": if t.writer { "✎" } else { "🔌" }, "stats": stats, "sections": s.json()})
    }
}

// ── UI concepts + platform (Part 3) ─────────────────────────────────────────

/// One UI concept (`ui:`) or platform piece (`platform:`). These are not in the registry, so they are a small
/// table here — every claim names the code that does it (file + function), and a test checks the refs.
/// Prose comes from the app docs' markers `<!-- wiki:<key> -->` (see `wiki_docs`).
pub struct Concept {
    pub key: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub group: &'static str,
    pub kinds: &'static [&'static str],
    /// Shaping decisions (`adr:<nnnn>` pages, shown when the app's docs are present).
    pub adrs: &'static [&'static str],
    pub stats: &'static [(&'static str, &'static str)],
    /// How to use it (Anleitung section): (what, how).
    pub how: &'static [(&'static str, &'static str)],
    /// Request path / mechanics (Architektur section, Tiefe only): (slot, what happens).
    pub chain: &'static [(&'static str, &'static str)],
    /// Source files (Gebaut in, Tiefe only).
    pub src: &'static [(&'static str, &'static str)],
    /// Related entries (Verwendet in / Gehört zu); dropped when the key does not exist for this viewer.
    pub refs: &'static [&'static str],
}

pub const CONCEPTS: &[Concept] = &[
    Concept {
        key: "ui:alt-view", name: "Alt-View", icon: "🔍", group: "View", kinds: &["UI", "Insight"], adrs: &["0008"],
        stats: &[("Key (keyboard)","Tap Alt/Opt briefly (on/off)"), ("Code name","xray")],
        how: &[("Switch on/off","Press Alt (Mac: Opt) alone briefly and release; again = off"), ("Read","Field keys, versions, origin and marks appear; cells/properties are tinted"), ("To the wiki","Detail page: „→ Wiki“ next to a field key")],
        chain: &[("app.js xrayKeys()","Alt tap without another key in between → xraySet() toggles body.xray"), ("POST /api/insight/{entity}","Core origin + Module::insights() of every module → marks {row, field, state, group, note}"), ("app.js XR.cache","Marks per entity:id; SSE rows clears the entry"), ("CSS .xr-only","Elements that are only visible in the Alt-View")],
        src: &[("crates/tower-web/ui/app.js","xrayKeys · xraySet · xrayPaint"), ("crates/tower-core/src/module.rs","Module::insights · Mark")],
        refs: &["ui:wiki", "platform:modules"],
    },
    Concept {
        key: "ui:wiki", name: "Wiki", icon: "📖", group: "View", kinds: &["UI", "Reference"], adrs: &["0014", "0045"],
        stats: &[("Open","📖 at the top · Ctrl/⌘ + middle click on something · Ctrl/⌘+K · right click „Im Wiki erklären“ — each opens its own window"), ("Address","#wiki=<key>")],
        how: &[("Explain something","Hold Ctrl (Mac: ⌘) and click a cell, property or action with the middle mouse button"), ("Browse","← in the page header · Alt+←/→ (Mac ⌘[ ⌘]) · mouse back/forward"), ("Depth","on = tables, source files, schemas, architecture chain; off = usage only")],
        chain: &[("resolve.js wikiRef(el)","Element → entry: data-wiki › data-act › data-q › relation chip › data-f/.pk[data-fk] › data-href"), ("resolve.js wikiTrace(el)","Nothing on the ladder → the page around it (module page, entity view), else its frame area (main header, sub header, …); the element itself rides along as the card on top (selector path, Copy for prompt)"), ("GET /api/wiki/{key}?record=","api.rs wiki_page → tower_core::wiki::Wiki::page"), ("tower_core::wiki","Facts from registry() + module walk (actions, jobs, MCP tools, Module::wiki_source); every page gets its place: layer › repo › crate › module + glossary names"), ("tower_core::wiki_docs","Prose at runtime from {ENV}_DOC (changeable without a deploy)")],
        src: &[("crates/tower-core/src/wiki.rs","Page building · place · WikiSource"), ("crates/tower-core/src/wiki_docs.rs","Prose + guides"), ("crates/tower-web/ui/wiki.js","Window + click verb + element card"), ("crates/tower-core/ui/resolve.js","wikiRef · wikiTrace · qRef")],
        refs: &["platform:docs", "ui:alt-view", "ui:search"],
    },
    Concept {
        key: "ui:search", name: "Quick search (Ctrl/⌘+K)", icon: "⌕", group: "Navigate", kinds: &["UI"], adrs: &[],
        stats: &[("Key (keyboard)","Ctrl+K / ⌘K")],
        how: &[("Search","Ctrl/⌘+K, type: records, databases, views and wiki entries in groups"), ("Open","↑/↓ and Enter, or click")],
        chain: &[("app.js openQS() / qsSearch()","Databases + views from /api/meta, module pages (zw.pages) + module tools (hook commands()), records from GET /api/search?q="), ("tower_core::query::search","Full text over the title/search fields"), ("zw.wiki.search","Wiki index as the group „Wiki“")],
        src: &[("crates/tower-web/ui/app.js","openQS · qsSearch · drawQS")],
        refs: &["ui:wiki", "ui:detail"],
    },
    Concept {
        key: "ui:views", name: "Views", icon: "▦", group: "View", kinds: &["UI", "Data"], adrs: &["0009", "0010"],
        stats: &[("Table","views"), ("Layouts","Table · gallery · list · board · chart")],
        how: &[("Switch","Tabs at the top; 1–9 jumps to the n-th view"), ("Configure","⚙: filter, sort, groups, columns, layout — saves itself"), ("Only for me","private view (owner = you), „Nur für mich“")],
        chain: &[("app.js load()","POST /api/query {entity, config, trash}"), ("tower_core::query::Query::build","ViewConfig → one SELECT with bound values"), ("tower_core::views","the only write door of the views table; create/delete/reorder audited (pseudo-entity _views)"), ("SSE views","other tabs reload /api/meta")],
        src: &[("crates/tower-core/src/views.rs","create · update · delete · reorder"), ("crates/tower-core/src/query.rs","ViewConfig · Query::build"), ("crates/tower-web/ui/views.js","⚙ view settings"), ("crates/tower-core/src/chart.rs","chart buckets · span time"), ("crates/tower-web/ui/chart.js","chart layout (SVG)")],
        refs: &["ui:start", "platform:write-path"],
    },
    Concept {
        key: "ui:detail", name: "Detail page", icon: "🗎", group: "View", kinds: &["UI"], adrs: &[],
        stats: &[("Open as","Side (right) · centre · full screen — per view")],
        how: &[("Open","Click a row/card"), ("Edit","Click a property; page content (note) below"), ("Actions","Module buttons at the top (RowAction, scope row)")],
        chain: &[("app.js openDetail(ek, id)","GET /api/rows/{entity}/{id} → values, images, documents, note_html"), ("SSE rows","if someone else changes the record, the page reloads (notice)")],
        src: &[("crates/tower-web/ui/app.js","openDetail · saveField")],
        refs: &["platform:write-path", "ui:context-menu"],
    },
    Concept {
        key: "ui:worktabs", name: "Work tabs & windows", icon: "🗂", group: "Navigate", kinds: &["UI"], adrs: &["0012"],
        stats: &[("New tab","Ctrl+click (Mac app ⌘+click) · middle click"), ("New window","⌘+click (Mac app ⌘⇧+click)")],
        how: &[("Open","Click anything that has an address (data-href) with a modifier"), ("Desktop keys","Ctrl/⌘+T new · +W close · +Tab next · +1…9 jump"), ("Remembered","a window's tabs survive a reload (sessionStorage, user_prefs worktabs)")],
        chain: &[("app.js openIn(href, target)","one bottleneck: here · tab · window · system"), ("app.js wtAdd / wtActivate","Tab = one {APP_NAME} address (#e=…, #doc=…, #wiki=…)"), ("Desktop on_new_window","new window with &wt=new")],
        src: &[("crates/tower-web/ui/app.js","openIn · wtInit · wtAdd · wtRender")],
        refs: &["ui:context-menu", "ui:wiki"],
    },
    Concept {
        key: "ui:breadcrumbs", name: "Breadcrumbs", icon: "›", group: "Navigate", kinds: &["UI"], adrs: &["0015"],
        stats: &[("Where","after the page title at the top · after the record kind in the detail head")],
        how: &[("Jump back","Click a crumb: that level opens, Back returns to the deeper record"), ("Record chain","Relation chips and linked rows inside a record extend the chain; at most 6 shown, older ones behind „…“"), ("Elsewhere","Ctrl/⌘/middle/right click on a crumb as on any link")],
        chain: &[("app.js crumbsPage() / renderCrumbs()","Page trail derived from the open page (view, document → record)"), ("app.js nextTrail() → history.state.trail","Walked record chain, kept per history entry (Back/Forward/reload)"), ("app.js crumbsEl()","Each crumb carries data-href + data-title → openIn() / openDetail()")],
        src: &[("crates/tower-web/ui/app.js","crumbsEl · crumbsPage · renderCrumbs · nextTrail · crumbsRec")],
        refs: &["ui:worktabs", "ui:context-menu", "ui:detail"],
    },
    Concept {
        key: "ui:context-menu", name: "Right-click menu", icon: "☰", group: "Navigate", kinds: &["UI"], adrs: &["0013"],
        stats: &[("Where","every element with data-href")],
        how: &[("Open","Right-click a row, card, link, document"), ("Page","Right-click the page title"), ("Module","Right-click a module in the nav or Start's Modules row → its settings dialog (icon upload) instead of this menu"), ("Entries","„In neuem Tab / Fenster öffnen“ · „Link kopieren“ · „Mit Programm öffnen“ / „Herunterladen“ · „Im Wiki erklären“ · „An Seitenleiste anheften“ / „Von Seitenleiste lösen“ (any record, view, database, module page, document, wiki page — not Start or a front door) · „Löschen“ (last; a record in the live view → trash, undo toast)")],
        chain: &[("app.js ctxMenu(el, x, y)","one capture contextmenu listener on [data-href]"), ("app.js slotOfHref(href)","the one rule of what can be pinned to the sidebar"), ("openIn(…, 'system')","Desktop: open_system (Tauri) · browser: download")],
        src: &[("crates/tower-web/ui/app.js","ctxMenu · ctxHints · openSystem · slotOfHref")],
        refs: &["ui:worktabs", "ui:wiki"],
    },
    Concept {
        key: "ui:start", name: "Start page", icon: "⌂", group: "Navigate", kinds: &["UI"], adrs: &["0010"],
        stats: &[("Address","#start"), ("Storage","user_prefs dashboard (per user)")],
        how: &[("Pin","View ⚙ → „Auf Startseite“ · „An Seitenleiste anheften“ (each on its own); to the sidebar also by right-click on anything with an address or the page title, and 📍 in a record's head"), ("Arrange","Drag cards; ⚙ on a card: „Inline anzeigen“, „An Seitenleiste anheften“; drag sidebar pins to reorder")],
        chain: &[("app.js showStart()","Cards from user_prefs dashboard"), ("PUT /api/prefs/{key}","tower_core::prefs::set (fixed key list prefs::KEYS)")],
        src: &[("crates/tower-core/src/prefs.rs","KEYS · set"), ("crates/tower-web/ui/app.js","showStart")],
        refs: &["ui:views"],
    },
    Concept {
        key: "ui:undo", name: "Undo", icon: "↶", group: "Edit", kinds: &["UI", "Audit"], adrs: &[],
        stats: &[("Key (keyboard)","Strg/⌘+Z"), ("Unit","one batch (one write transaction)")],
        how: &[("Last change","Ctrl/⌘+Z or „Rückgängig“ in the notice"), ("Older ones","History (#history) — every batch on its own")],
        chain: &[("app.js doUndo(batch)","POST /api/undo {batch}"), ("tower_core::write::undo","replays the batch's audit_log rows backwards — as a new batch"), ("SSE rows","affected entities reload")],
        src: &[("crates/tower-core/src/write.rs","undo"), ("crates/tower-web/src/lib.rs","undo")],
        refs: &["platform:write-path"],
    },
    Concept {
        key: "ui:quickbar", name: "Quick bar", icon: "▭", group: "Navigate", kinds: &["UI"], adrs: &["0011"],
        stats: &[("Shape","8 slots bottom-right, desktop only"), ("Slot","view · record · module · action · create"), ("Stored","per user in user_prefs key quickbar")],
        how: &[("Bind","Q over something, then click a slot"), ("Use","click a slot or press 1–8 (an action slot arms the pipette)"), ("Clear","Cmd/Ctrl + right-click on the slot")],
        chain: &[("quickbar.js","strip + slots from me.prefs.quickbar"), ("PUT /api/prefs/quickbar","tower_core::prefs::set"), ("zw.keys qbar.slot1…8","keys 1–8 run the slot like a click")],
        src: &[("crates/tower-web/ui/quickbar.js","quickbar strip · slots · keys 1–8"), ("crates/tower-web/ui/quickbar.css","strip layout")],
        refs: &["ui:pipette", "ui:start"],
    },
    Concept {
        key: "ui:pipette", name: "Pipette (Q)", icon: "💧", group: "Navigate", kinds: &["UI"], adrs: &["0011", "0021"],
        stats: &[("Key (keyboard)","Q"), ("Token","@{APP_NAME}/<entity>:<id> \"title\" · @{APP_NAME}/file:<sha> · @{APP_NAME}/view:<id> · @{APP_NAME}/<entity> · @{APP_NAME}/page:<id> · @{APP_NAME}/wiki:<key> — on the clipboard")],
        how: &[("Grab","Q over a row, value, file, view, module, action or wiki entry"), ("Drop","click a target: bind a slot, link, copy the value, run the action; Cmd/Ctrl+click keeps it armed"), ("Hand to an agent","paste the token into Hermes — MCP get (record) or find (view, entity) resolves it"), ("Clear","Esc or right-click")],
        chain: &[("quickbar.js under()","element under the pointer → payload (nearest data-q, else its data-href address)"), ("quickbar.js token()","payload → clipboard token (grammar v2)"), ("drop resolver","bind · link · copy · run action · zw.registerDrop of a module")],
        src: &[("crates/tower-web/ui/quickbar.js","grab · ghost · token · drop · address fallback"), ("crates/tower-web/ui/app.js","payload helpers qRec · qCell · wikiPay")],
        refs: &["ui:quickbar", "ui:wiki"],
    },
    Concept {
        key: "platform:write-path", name: "Write path", icon: "✎", group: "Data", kinds: &["Platform", "Architecture"], adrs: &["0001", "0009"],
        stats: &[("Door","tower_core::write (the only one)"), ("Unit","Batch = transaction = one undo step"), ("Conflict","stale version → Conflict → HTTP 409")],
        how: &[("Rule","Never change business data directly via SQL — always through tower_core::write (or a domain action built on it)")],
        chain: &[("UI","app.js saveField() → PATCH /api/rows/{entity}/{id} {version, changes}"), ("Route","api.rs patch_row (auth_mw: cookie zw + header x-csrf)"), ("Write door","tower_core::write::update → new_batch + update_in (check version, normalise values)"), ("Audit","audit_log: one row per changed field (old/new, actor, batch_id)"), ("SSE","emit → {kind:\"rows\", entity, ids, actor, batch} an /api/events (+ related_emit)"), ("Other tabs","app.js sse() → load(true) of the open view"), ("Undo","POST /api/undo {batch} → write::undo")],
        src: &[("crates/tower-core/src/write.rs","new_batch · update_in · create_in · set_trashed · undo"), ("crates/tower-web/src/lib.rs","patch_row · create_row · trash · undo · emit")],
        refs: &["platform:sse", "platform:database", "ui:undo", "platform:mcp"],
    },
    Concept {
        key: "platform:sse", name: "Live update (SSE)", icon: "📡", group: "Data", kinds: &["Platform"], adrs: &[],
        stats: &[("Endpoint","GET /api/events"), ("Events","rows · views")],
        how: &[("Effect","a change in one tab shows in all other open tabs/windows")],
        chain: &[("tower_core::module::emit","broadcast channel in the server process (AppState.events)"), ("api.rs events()","Server-sent events per connected tab"), ("app.js sse()","rows → reload the view (150 ms debounced), reload an open detail page of another author"), ("Limit","{APP_BIN}-mcp is a separate process without broadcast: MCP writes trigger NO SSE — open tabs show them only on the next load")],
        src: &[("crates/tower-core/src/module.rs","emit"), ("crates/tower-web/src/lib.rs","events · related_emit")],
        refs: &["platform:write-path", "platform:mcp"],
    },
    Concept {
        key: "platform:database", name: "Database", icon: "🗄", group: "Data", kinds: &["Platform"], adrs: &["0001"],
        stats: &[("Engine","SQLite, WAL"), ("File","data/{APP_DB}"), ("Connections","1 writer (BEGIN IMMEDIATE, busy_timeout 5 s) + 4 readers")],
        how: &[("Backup","never copy {APP_DB} without -wal; use the backup API (operations)")],
        chain: &[("tower_core::Db::write","Writer behind a mutex — the server and {APP_BIN}-mcp both write"), ("tower_core::Db::read","4 read connections in turn"), ("Migrations","embedded SQL, _migrations(module, name); modules bring their own")],
        src: &[("crates/tower-core/src/lib.rs","Db · migrate · migrate_module")],
        refs: &["platform:write-path", "platform:deploy"],
    },
    Concept {
        key: "platform:mcp", name: "MCP server ({APP_BIN}-mcp)", icon: "🔌", group: "Access", kinds: &["Platform", "MCP"], adrs: &["0006"],
        stats: &[("Transport","stdio, JSON-RPC 2.0 (no network)"), ("Roles","reader (default) · writer"), ("Env","{ENV}_MCP_ROLE · {ENV}_MCP_ACTOR · {ENV}_DATA · {ENV}_DB")],
        how: &[("From Hermes","tools are named mcp__{APP_NAME}__<name>"), ("Read first","list_databases shows fields and options")],
        chain: &[("Hermes","starts {APP_BIN}-mcp as a child process"), ("tools/list","core_tools() + mcp_tools() of the linked modules; writer tools only with role writer"), ("tools/call → Server::call","check the role, run the tool"), ("tower_core::write","same version check, audit, batches as the UI"), ("no SSE","own process without broadcast — open tabs see MCP changes only after a reload")],
        src: &[("crates/tower-mcp/src/lib.rs","core_tools · Server::handle · run"), ("crates/{APP_BIN}-mcp/src/lib.rs","all_tools · modules")],
        refs: &["platform:write-path", "platform:sse"],
    },
    Concept {
        key: "platform:modules", name: "Modules", icon: "🧩", group: "Build", kinds: &["Platform", "Contract"], adrs: &["0006"],
        stats: &[("Contract","tower_core::module::Module"), ("Switch on/off","Cargo feature in {APP_BIN}-server (+ {APP_BIN}-mcp for tools)")],
        how: &[("New module","copy templates/module/; wire it in 3 places (Cargo.toml, {APP_BIN}-server/Cargo.toml, main.rs modules())")],
        chain: &[("main.rs modules()","list from Cargo features"), ("init_modules","migrations per module (_migrations)"), ("Module::routes","nested under /api/m/<id>, same auth/CSRF"), ("/api/meta","row_actions + job_kinds as data to the UI"), ("/modules.js","ui_js() of all modules, joined"), ("{APP_BIN}-mcp all_tools()","mcp_tools() of the modules linked there")],
        src: &[("crates/tower-core/src/module.rs","Module · RowAction · JobKind · McpTool"), ("crates/{APP_BIN}-server/src/main.rs","modules · init_modules")],
        refs: &["platform:mcp", "platform:jobs"],
    },
    Concept {
        key: "platform:jobs", name: "Jobs", icon: "⚙", group: "Build", kinds: &["Platform"], adrs: &["0006"],
        stats: &[("Start","action of kind Job, or MCP"), ("Restart","ends running jobs")],
        how: &[("Before every restart","grep -l '\"status\":\"running\"' data/jobs/*.json — Treffer = warten")],
        chain: &[("RowAction kind Job","button → module UI handler → module route"), ("Module worker","runs in the server process, writes via tower_core::write"), ("Status","Mapping: data/jobs/<id>.json; on server start, stuck „running“ jobs are marked interrupted")],
        src: &[("crates/tower-core/src/module.rs","JobKind")],
        refs: &["platform:modules", "platform:deploy"],
    },
    Concept {
        key: "platform:auth", name: "Sign-in & security", icon: "🔐", group: "Access", kinds: &["Platform"], adrs: &["0004", "0003"],
        stats: &[("Password","argon2id"), ("Session","cookie zw (HttpOnly, SameSite=Lax), only SHA-256 stored"), ("CSRF","header x-csrf on every non-GET"), ("Network","127.0.0.1; from outside only via tailscale serve")],
        how: &[("Create a user","{APP_BIN}-server user <name> --password …")],
        chain: &[("api.rs auth_mw","public paths (/health, /login, /app.js, /wiki.js …) open; otherwise cookie + CSRF"), ("security_headers","CSP script-src 'self' (no inline JS), nosniff, X-Frame-Options")],
        src: &[("crates/tower-web/src/lib.rs","auth_mw · security_headers · login")],
        refs: &["platform:deploy"],
    },
    Concept {
        key: "platform:docs", name: "Documentation ({ENV}_DOC)", icon: "📚", group: "Build", kinds: &["Platform", "Wiki"], adrs: &["0014"],
        stats: &[("Location","{ENV}_DOC, else ~/{DOC_HOME}"), ("Gelesen","at runtime, per request — no deploy")],
        how: &[("Attach prose to an entry","line <!-- wiki:<key> --> above a heading in a doc file"), ("Module","lead of modules/<id>.md"), ("Guide","guides/<nn>-<slug>.md mit verified: <Version>")],
        chain: &[("Docs::load","liest modules/, platform/, {APP_NAME}/, decisions/, glossary.md, guides/"), ("wiki_docs::render","Markdown → sanitised HTML; [[wiki:…]] → slot, [[open:…]] → try-it button")],
        src: &[("crates/tower-core/src/wiki_docs.rs","Docs · render · plain")],
        refs: &["ui:wiki"],
    },
    Concept {
        key: "platform:deploy", name: "Deploy & operations", icon: "🚀", group: "Operations", kinds: &["Platform", "Operations"], adrs: &[],
        stats: &[("Service","systemd --user {APP_NAME}.service, port {APP_PORT}"), ("Binary","data/bin/{APP_BIN}-server (copy)"), ("Check","curl -s 127.0.0.1:{APP_PORT}/health")],
        how: &[("Build","cargo build --release"), ("Swap","target/release/{APP_BIN}-server → data/bin/{APP_BIN}-server (cp + mv), {APP_BIN}-mcp likewise"), ("Restart","first check running jobs, then systemctl --user restart {APP_NAME}.service"), ("Test first","sandbox on :8899 with a DB copy")],
        chain: &[("cargo build --release","default-members: server crates, never the desktop app"), ("data/bin/","the running service uses a copy — building swaps nothing under it"), ("/health","{ok, app, version}")],
        src: &[],
        refs: &["platform:jobs", "platform:database", "platform:dev"],
    },
    Concept {
        key: "platform:repos", name: "Repositories & crates", icon: "🗂", group: "Build", kinds: &["Platform", "Architecture"], adrs: &["0016", "0022", "0036"],
        stats: &[("Kernel","~/projects/tower-core — crates tower-core · tower-web · tower-auth · tower-files · tower-mcp · tower-queue"), ("Shared modules","~/projects/tower-modules — mod-mail · mod-lab · mod-repos · mod-dossier"), ("This app","~/projects/{APP_NAME} — {APP_BIN}-server · {APP_BIN}-mcp · the app's own module crates"), ("Docs","~/{DOC_HOME} — own git repo, the prose of this wiki ({ENV}_DOC)"), ("Consumed by","path = \"../tower-core/crates/<crate>\" — the kernel's master checkout is a build input (ADR 0036); tags v<version> are version markers only")],
        how: &[("Live versions","version badge in the header: hover = every repo's version, click = Repositories; each repo page lists its crates, the modules built from them, what it depends on and its git history"), ("Where a change goes","domain-free → tower-core · used by two apps → tower-modules · one app only → the app's crates/"), ("Dependency direction","server → modules → helpers → tower-core; never sideways")],
        chain: &[("app Cargo.toml","[workspace.dependencies]: tower-* and mod-* by path to the kernel master checkouts"), ("deploy.py <kernel repo>","runs cargo test --workspace in every consumer before the kernel merge stands"), ("tests/purity.rs","kernel crates name no app and no business word"), ("/health","{ok, app, version} of the running binary")],
        src: &[("Cargo.toml","[workspace.dependencies] — the kernel path deps"), ("crates/tower-core/tests/purity.rs","kernel purity guard")],
        refs: &["platform:dev", "platform:modules", "platform:queue", "platform:deploy"],
    },
    Concept {
        key: "platform:dev", name: "Development workflow", icon: "🛠", group: "Build", kinds: &["Platform", "Operations"], adrs: &["0016"],
        stats: &[("Branch","git worktree add -b <br> ../<repo>-<br> master — main checkouts stay on master"), ("Sandbox","DB copy (SQLite backup API) + {APP_BIN}-server serve --port 8899 --insecure-cookie"), ("Ship","/deploy: deploy.py <repo> <branch> — merge + deploy only on Philip's go")],
        how: &[("Start","one worktree per repo you touch"), ("Prove","cargo test --workspace · cargo build --release · own HTTP check on the sandbox"), ("Change the kernel","deploy tower-core (then tower-modules); each app picks the change up on its next deploy — no tag bumps"), ("Try an unmerged kernel","point the app worktree's path deps at ../tower-core-<br>/crates/<crate>, test, then revert that edit before committing"), ("Versioning","+0.0.1 per change; a minor step only when Philip says so; never move a tag"), ("Docs","doc set + changelog updated in the same session as the code")],
        chain: &[("deploy.py <repo> <branch>","flock · merge-tree conflict precheck · --no-ff merge · version = max(master, live, tags) + 0.0.1"), ("CI","the repo's ci command; failure resets master (exit 3)"), ("swap","DB backup · target/release → data/bin (old copy kept as <bin>-<oldversion>)"), ("restart + /health","version must match, else full rollback (exit 4)"), ("kernel repos","tagged v<version>; tower-queued redeploys only when crates/tower-queue/ changed")],
        src: &[("~/cmd-center/projects/hermes/skills/devops/deploy/scripts/deploy.py","the deploy pipeline"), ("~/cmd-center/projects/hermes/skills/devops/deploy/scripts/repos.toml","per-repo CI, services, health URLs")],
        refs: &["platform:repos", "platform:deploy", "platform:docs", "platform:modules"],
    },
    Concept {
        key: "platform:queue", name: "Job queue (tower-queued)", icon: "🚦", group: "Queue", kinds: &["Platform", "Daemon"], adrs: &["0016"],
        stats: &[("Daemon","tower-queued on 127.0.0.1:8799 — systemd --user tower-queue.service"), ("Binary","~/projects/tower-core/data/bin/tower-queued (crate crates/tower-queue)"), ("Resources","~/.config/tower-queue/resources.toml — devices gpu0 · gpu1 · ram, lanes llm · gpu · net (exclusive locks: llm = one turn at a time on the local model, gpu = whose weights sit in VRAM)"), ("Store","~/.local/share/tower-queue/queue.db (SQLite)"), ("Check","curl -s 127.0.0.1:8799/health · tower-queued status")],
        how: &[("What it does","admits jobs and leases against GPU, RAM and lane budgets; it never runs app code — the caller runs each step"), ("Ranking","one line: priority (higher first), then enqueue position, per resource — an item waits behind earlier items that need one of its lanes or devices and passes the rest; every waiter reserves all its needs; no preemption"), ("Priority","1 = a human is waiting · 0 = batched automation (Kanban, crons, scripts)"), ("Lease","a holder outside the job lifecycle (a loaded model server) holding resources with a TTL; its release hook frees them on demand"), ("Reality check","every 5 s nvidia-smi + MemAvailable — untracked processes block admission instead of causing an OOM"), ("Daemon down","every caller proceeds exactly as before the queue existed (fallback rule)"), ("See it","Queue page of the cockpit module · MCP queue_list · queue_cancel · machine_status")],
        chain: &[("POST /jobs","enqueue {name, holder, priority, steps: [needs…]} → queued"), ("POST /jobs/{id}/wait","long-poll → grant; granted → running"), ("caller runs the step","POST /jobs/{id}/renew while it runs"), ("POST /jobs/{id}/step-done","next step queued again (keeps its position) or done"), ("Sched::tick","expiry (idle, ttl, grant not picked up) · admit per resource · release hooks for each front item")],
        src: &[("crates/tower-queue/src/sched.rs","Sched — pure scheduler: ledger, per-resource admission, leases, hooks"), ("crates/tower-queue/src/daemon/mod.rs","axum routes · tick loop"), ("crates/tower-queue/src/daemon/poll.rs","nvidia-smi / meminfo reality check"), ("crates/tower-queue/src/daemon/config.rs","resources.toml parser"), ("crates/tower-queue/src/types.rs","wire types — the contract's source of truth")],
        refs: &["platform:queue-api", "platform:queue-callers", "module:queue", "platform:repos"],
    },
    Concept {
        key: "platform:queue-api", name: "Queue HTTP API", icon: "🔗", group: "Queue", kinds: &["Platform", "Contract"], adrs: &["0016"],
        stats: &[("Base URL","TOWER_QUEUE_URL, default http://127.0.0.1:8799"), ("Wire rule","add fields and endpoints, never rename or remove; unknown fields are ignored"), ("Errors","{error: {code, message}} — bad_request · not_found · wrong_state · wrong_kind · unknown_resource · exceeds_total · internal")],
        how: &[("Jobs","POST /jobs · GET /jobs?kind=&state= · GET /jobs/{id} · POST /jobs/{id}/wait · renew · step-done · cancel · move"), ("Leases","POST /leases · GET /leases · GET + DELETE /leases/{id} · POST /leases/{id}/wait · renew"), ("Status","GET /status (devices, lanes, counts, head, poll) · GET /health"), ("Needs","{\"gpu0\": 12000, \"ram\": 8000, \"lanes\": [\"gpu\"]} — MiB per device + exclusive lanes")],
        chain: &[("job states","queued → granted → running → (next step queued) … → done | failed | cancelled"), ("lease states","queued → running → done (released) | failed (expired) | cancelled"), ("daemon restart","non-terminal items reload from SQLite with grant_ttl_s of grace")],
        src: &[("crates/tower-queue/src/types.rs","Item · Needs · Grant · NewJob · NewLease"), ("crates/tower-queue/src/daemon/mod.rs","routes")],
        refs: &["platform:queue", "platform:queue-callers"],
    },
    Concept {
        key: "platform:queue-callers", name: "Queue callers", icon: "📞", group: "Queue", kinds: &["Platform"], adrs: &[],
        stats: &[("Rust","tower-queue lib, features blocking / async; default-features = false keeps the daemon out of app binaries"), ("Python","~/cmd-center/projects/hermes/shared/tower_queue.py — job(…) / lease(…) context managers"), ("Shell","tower-queued run --needs gpu0=12000,lane=gpu [--origin O] -- <cmd>"), ("Hermes","hq -- <command> (lane llm, priority 1)")],
        how: &[("Wrap a command","tower-queued run --needs … [--priority 1] -- <cmd>; exits with the command's code"), ("Hold a lease","tower-queued lease acquire --holder H --needs … [--hook-url U --drop-on-hook]"), ("Inspect","tower-queued status · tower-queued jobs"), ("Unreachable","ClientError::Unreachable / QueueUnavailable → run without the queue")],
        chain: &[("Image Lab Graph runs","{ENV}_LAB_QUEUE=on → one job gpu0 14000 + ram 32768 + lanes gpu + llm; a model proxy lease unloads the local model through the gate (POST /_gate/unload) on the hook"), ("Local chat model","lease on lane gpu (meta origin llm) taken by the gate's before_load hook (hermes shared/gpu_before_load.py)"), ("Hermes sessions","hq.py: one-step job on lane llm; only profiles with a local provider queue")],
        src: &[("crates/tower-queue/src/http_client.rs","blocking::Client · nonblocking::Client"), ("crates/tower-queue/src/main.rs","CLI: serve · run · lease · status · jobs")],
        refs: &["platform:queue", "platform:queue-api"],
    },
    Concept {
        key: "platform:files", name: "File store (tower-files)", icon: "🗃", group: "Data", kinds: &["Platform"], adrs: &[],
        stats: &[("Layout","data/files/<sha:0:2>/<sha>.<ext> + data/thumbs/<sha>_<w>.jpg"), ("Key","SHA-256 of the bytes — stored once"), ("Thumbnails","160 + 640 px JPEG; HEIC/RAW → JPEG"), ("Token","@{APP_NAME}/file:<sha>")],
        how: &[("Attach to a record","documents strip on the record page, or MCP attach {database, id, path, name?}"), ("Find on disk","ls data/files/<first two hex>/<sha>.*")],
        chain: &[("Store::put / put_document","hash → write once → make_thumbs → files row"), ("Store::resolve","name + size → original or thumbnail path"), ("repair_unviewable / repair_orientation","maintenance runs")],
        src: &[("crates/tower-files/src/lib.rs","Store · put · put_document · resolve · normalize")],
        refs: &["platform:database", "platform:mcp"],
    },
];

pub fn concept(key: &str) -> Option<&'static Concept> {
    CONCEPTS.iter().find(|c| c.key == key)
}

/// `ADR 0011` / `ADR-0011` / `adr:0011` mentions in a text → the numbers, in order, once each.
fn adr_mentions(md: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let b = md.as_bytes();
    for (i, _) in md.match_indices("ADR") {
        let j = i + 3;
        let k = if b.get(j).is_some_and(|c| *c == b' ' || *c == b'-') { j + 1 } else { continue };
        if k + 4 <= b.len() && b[k..k + 4].iter().all(u8::is_ascii_digit) && !b.get(k + 4).is_some_and(u8::is_ascii_digit) {
            let n = md[k..k + 4].to_string();
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

fn prose_item(src: &str, html: String, md: &str, lang: crate::wiki_i18n::Lang) -> Value {
    json!({"name": src, "html": html, "md": wiki_docs::plain(md, lang)})
}

impl Wiki {
    fn has(&self, key: &str) -> bool {
        self.index().iter().any(|e| e.key == key)
    }

    fn concept_page(&self, c: &Concept) -> Value {
        let mut stats: Vec<Value> = c.stats.iter().map(|(l, v)| stat(l, *v)).collect();
        if !c.adrs.is_empty() {
            stats.push(stat(tr(self.lang, "Decisions"), c.adrs.iter().map(|a| format!("ADR {a}")).collect::<Vec<_>>().join(", ")));
        }
        let mut s = Sections::new();
        s.1 = self.lang;
        for (w, h) in c.how {
            s.add("anleitung", line(tr(self.lang, w), Some(tr_soft(self.lang, h).to_string())));
        }
        for (f, w) in c.src {
            s.add("gebaut_in", deep(line(tr_soft(self.lang, f), Some(tr_soft(self.lang, w).to_string()))));
        }
        for r in c.refs.iter().filter(|r| self.has(r)) {
            let (icon, name) = self.index().into_iter().find(|e| e.key == *r).map(|e| (e.icon, e.name)).unwrap_or_default();
            s.add("verwendet_in", slot(*r, name, &icon, None));
        }
        json!({"kind": c.key.split(':').next().unwrap_or("ui"), "kinds": c.kinds, "name": c.name, "icon": c.icon, "stats": stats, "sections": s.json()})
    }

    fn adr_page(&self, a: &wiki_docs::Adr) -> Value {
        let stats = vec![stat(tr(self.lang, "ADR number"), a.num.as_str()), stat(tr(self.lang, "Status"), a.status.as_str()), stat(tr(self.lang, "State"), tr(self.lang, if a.archived { "implemented (archive)" } else { "open / in progress" })), deep_stat(tr(self.lang, "File"), a.file.as_str())];
        let mut s = Sections::new();
        s.1 = self.lang;
        for c in CONCEPTS.iter().filter(|c| c.adrs.contains(&a.num.as_str())) {
            s.add("verwendet_in", slot(c.key, tr(self.lang, c.name), c.icon, Some(tr(self.lang, "shaped by this decision").into())));
        }
        json!({"kind": "adr", "kinds": [tr(self.lang, "Decision")], "name": format!("ADR {} — {}", a.num, a.title), "icon": "⚖", "stats": stats, "sections": s.json()})
    }

    fn term_page(&self, t: &wiki_docs::Term) -> Value {
        let mut s = Sections::new();
        s.1 = self.lang;
        // a term that names a registry entity or a concept links there
        // the term's name words + every `code` span of its meaning that is an entity key
        let low = t.name.to_lowercase().replace('`', "");
        let mut words: Vec<String> = low.split(|c: char| !c.is_alphanumeric() && c != '_').map(str::to_string).collect();
        words.extend(t.md.split('`').skip(1).step_by(2).flat_map(|c| c.split([',', ' ']).map(|w| w.trim().to_string()).collect::<Vec<_>>()));
        let mut linked: Vec<String> = vec![];
        for e in &registry().entities {
            if words.iter().any(|w| w == e.key) {
                linked.push(format!("entity:{}", e.key));
                s.add("verwendet_in", slot(format!("entity:{}", e.key), e.label, e.icon, None));
            }
        }
        // every entry this term names (same matching as the glossary line on those pages): the term → the things
        let names = term_names(t);
        for e in self.index().into_iter().filter(|e| !e.key.starts_with("term:")) {
            if linked.contains(&e.key) {
                continue;
            }
            let tail = e.key.split_once(':').map(|(_, r)| r.rsplit('.').next().unwrap_or(r)).unwrap_or(&e.key);
            if names.contains(&norm(&e.name)) || names.contains(&norm(tail)) {
                s.add("verwendet_in", slot(e.key.clone(), e.name, &e.icon, Some(e.subgroup)));
                linked.push(e.key);
                if linked.len() >= 16 {
                    break;
                }
            }
        }
        let stats = vec![stat(tr(self.lang, "Term"), t.name.replace('`', "")), stat(tr(self.lang, "Group"), crate::wiki_i18n::de(t.group.as_str()).map(String::from).unwrap_or_else(|| t.group.as_str().to_string()))];
        json!({"kind": "term", "kinds": [tr(self.lang, "Term")], "name": t.name.replace('`', ""), "icon": "📖", "stats": stats, "sections": s.json()})
    }

    fn guide_page(&self, g: &wiki_docs::Guide) -> Value {
        let peers: Vec<&wiki_docs::Guide> = self.docs.guides.iter().filter(|x| x.group == g.group).collect();
        let pos = peers.iter().position(|x| x.slug == g.slug).unwrap_or(0);
        let mut stats = vec![stat(tr(self.lang, "Guide"), fill(tr(self.lang, "{0} of {1}"), &[&(pos + 1), &peers.len()]))];
        if !g.group.is_empty() {
            stats.push(stat(tr(self.lang, "Group"), g.group.clone()));
        }
        if !g.verified.is_empty() {
            stats.push(stat(tr(self.lang, "Verified with"), format!("{{APP_NAME}} {}", g.verified)));
        }
        stats.push(deep_stat(tr(self.lang, "File"), g.file.as_str()));
        let mut s = Sections::new();
        s.1 = self.lang;
        let idx = self.index();
        let names: HashMap<&str, (&str, &str)> = idx.iter().map(|e| (e.key.as_str(), (e.icon.as_str(), e.name.as_str()))).collect();
        let name_of = |k: &str| names.get(k).map(|(i, n)| (i.to_string(), n.to_string()));
        s.add("anleitung", prose_item(&g.file, wiki_docs::render(&g.md, &name_of, self.lang), &g.md, self.lang));
        // neighbours: previous / next guide inside the same group
        if let Some(p) = peers[..pos].iter().rev().find(|x| x.n < g.n) {
            s.add("andere_wege", slot(format!("guide:{}", p.slug), format!("{}. {}", p.n, p.title), "📘", Some(tr(self.lang, "previous").into())));
        }
        if let Some(n) = peers.get(pos + 1..).and_then(|rest| rest.iter().find(|x| x.n > g.n)) {
            s.add("andere_wege", slot(format!("guide:{}", n.slug), format!("{}. {}", n.n, n.title), "📘", Some(tr(self.lang, "next").into())));
        }
        json!({"kind": "guide", "kinds": [tr(self.lang, "Guide")], "name": format!("{}. {}", g.n, g.title), "icon": "📘", "stats": stats, "sections": s.json(), "verified": g.verified})
    }

    /// Hintergrund: the authored prose of a key + slots to the ADRs it names (or that shaped a concept).
    fn hintergrund(&self, key: &str, kind: &str, name_of: &dyn Fn(&str) -> Option<(String, String)>) -> Vec<Value> {
        let mut items = vec![];
        let mut text = String::new();
        let mut push = |src: &str, md: &str, items: &mut Vec<Value>| {
            if !md.trim().is_empty() {
                text.push_str(md);
                text.push('\n');
                items.push(prose_item(src, wiki_docs::render(md, name_of, self.lang), md, self.lang));
            }
        };
        match kind {
            "adr" => {
                if let Some(a) = self.docs.adr(key.trim_start_matches("adr:")) {
                    push(&a.file, &a.md, &mut items);
                }
            }
            "term" => {
                if let Some(t) = self.docs.term(key.trim_start_matches("term:")) {
                    push("glossary.md", &t.md, &mut items);
                }
            }
            "guide" => {}
            _ => {
                let own = self.docs.prose_of(key);
                let had_own = own.iter().any(|(_, md)| !md.trim().is_empty());
                for (src, md) in own {
                    push(&src, &md, &mut items);
                }
                // an action / job without its own prose shows its module's text (`module:<mid>` from the key),
                // labelled as the module's, so MOD+middle-click on a module's button still explains the module
                if !had_own && matches!(kind, "action" | "job") {
                    if let Some((mid, _)) = key.split_once(':').and_then(|(_, rest)| rest.split_once('.')) {
                        let label = self.module(mid).map(|m| m.label).unwrap_or(mid);
                        for (src, md) in self.docs.prose_of(&format!("module:{mid}")) {
                            push(&fill(tr(self.lang, "Module {0} — {1}"), &[&label, &src]), &md, &mut items);
                        }
                    }
                }
            }
        }
        let mut adrs: Vec<String> = concept(key).map(|c| c.adrs.iter().map(|a| a.to_string()).collect()).unwrap_or_default();
        for n in adr_mentions(&text) {
            if !adrs.contains(&n) {
                adrs.push(n);
            }
        }
        for n in adrs {
            if kind == "adr" && key == format!("adr:{n}") {
                continue;
            }
            if let Some(a) = self.docs.adr(&n) {
                items.push(slot(format!("adr:{n}"), format!("ADR {n} — {}", a.title), "⚖", Some(tr(self.lang, "Decision").into())));
            }
        }
        items
    }

    /// Architektur (Tiefe only): the request path of this entry as a chain of slots.
    fn architektur(&self, key: &str, kind: &str, rest: &str) -> Vec<Value> {
        let step = |n: usize, at: &str, what: String| deep(line(format!("{n} · {at}"), Some(what)));
        let mut v = vec![];
        let reg = registry();
        match kind {
            "field" | "rel" => {
                let Some((ek, fk)) = rest.split_once('.') else { return v };
                let Some(f) = reg.get(ek).and_then(|e| e.field(fk)) else { return v };
                if f.editable {
                    v.push(step(1, tr(self.lang, "UI"), format!("app.js saveField() → PATCH /api/rows/{ek}/<id> {{version, changes: {{{fk}: …}}}}")));
                    v.push(step(2, tr(self.lang, "Route"), tr(self.lang, "api.rs patch_row (cookie zw + header x-csrf)").into()));
                    v.push(step(3, tr(self.lang, "Write door"), fill(tr(self.lang, "tower_core::write::update → update_in normalises „{0}“ and checks version"), &[&kind_name(f.kind, self.lang)])));
                    v.push(step(4, tr(self.lang, "Audit"), format!("audit_log (entity {ek}, field {fk}, old/new, batch_id)")));
                    v.push(step(5, "SSE", format!("emit → {{kind:\"rows\", entity:\"{ek}\", ids, actor, batch}}")));
                    v.push(step(6, tr(self.lang, "Other tabs"), "app.js sse() → load(true)".into()));
                    v.push(deep(slot("platform:write-path", tr(self.lang, "Write path"), "✎", Some(tr(self.lang, "whole chain").into()))));
                } else {
                    v.push(step(1, tr(self.lang, "UI"), "app.js load() → POST /api/query".into()));
                    v.push(step(2, tr(self.lang, "Query"), if f.computed { format!("query.rs Query::build: SELECT … ({}) AS {fk}", f.expr) } else { fill(tr(self.lang, "query.rs Query::build reads {0}"), &[&f.col.unwrap_or(fk)]) }));
                    v.push(step(3, tr(self.lang, "Write"), tr(self.lang, if f.computed { "never — computed on every read" } else { "only automatically (tower_core::write)" }).into()));
                }
            }
            "entity" => {
                let Some(e) = reg.get(rest) else { return v };
                v.push(step(1, tr(self.lang, "Read"), format!("app.js load() → POST /api/query {{entity:\"{}\", config}} → Query::build → SELECT … FROM {} t", e.key, e.table)));
                v.push(step(2, tr(self.lang, "Create"), format!("POST /api/rows/{} → api.rs create_row → write::create", e.key)));
                v.push(step(3, tr(self.lang, "Change"), format!("PATCH /api/rows/{}/<id> → write::update", e.key)));
                v.push(step(4, tr(self.lang, "Delete"), format!("POST /api/trash/{} → write::set_trashed (deleted_at)", e.key)));
                v.push(step(5, tr(self.lang, "Live"), tr(self.lang, "every change: audit_log + SSE rows").into()));
                v.push(deep(slot("platform:write-path", tr(self.lang, "Write path"), "✎", None)));
            }
            "action" => {
                let Some((mid, aid)) = rest.split_once('.') else { return v };
                let Some(a) = self.module(mid).and_then(|m| m.actions.iter().find(|a| a.id == aid)) else { return v };
                v.push(step(1, tr(self.lang, "Data"), fill(tr(self.lang, "/api/meta delivers the RowAction {0}.{1} (Rust, module {0})"), &[&mid, &aid])));
                v.push(step(2, tr(self.lang, "Button"), format!("app.js actionButtons() → <button data-act=\"{mid}.{aid}\">")));
                v.push(step(3, tr(self.lang, "Handler"), fill(tr(self.lang, "zw.modules['{0}'].actions['{1}'] in the module script (/modules.js)"), &[&mid, &aid])));
                v.push(step(4, tr(self.lang, "Target"), match a.kind {
                    ActionKind::Job => fill(tr(self.lang, "Job {0} of the module (module route under /api/m/{1}/…)"), &[&a.target, &mid]),
                    ActionKind::Route => format!("POST /api/m/{mid}/{}", a.target.trim_start_matches('/')),
                    ActionKind::Ui => fill(tr(self.lang, "UI only ({0})"), &[&a.target]),
                }));
                v.push(deep(slot("platform:modules", tr(self.lang, "Modules"), "🧩", None)));
            }
            "job" => {
                let Some((mid, jk)) = rest.split_once('.') else { return v };
                v.push(step(1, tr(self.lang, "Start"), fill(tr(self.lang, "POST /api/m/{0}/jobs {kind:\"{1}\", ids} (action or MCP)"), &[&mid, &jk])));
                v.push(step(2, tr(self.lang, "Worker"), tr(self.lang, "in the server process; writes via tower_core::write").into()));
                v.push(deep(slot("platform:jobs", tr(self.lang, "Jobs"), "⚙", None)));
            }
            "mcp" => {
                let Some(t) = self.tool(rest) else { return v };
                v.push(step(1, tr(self.lang, "Hermes"), format!("mcp__{{APP_NAME}}__{} → {{APP_BIN}}-mcp (stdio JSON-RPC tools/call)", t.name)));
                v.push(step(2, tr(self.lang, "Role"), tr(self.lang, if t.writer { "Server::call: only with {ENV}_MCP_ROLE=writer" } else { "Server::call: reader is enough" }).into()));
                v.push(step(3, tr(self.lang, "Handler"), if t.module == self.domain { format!("{{APP_BIN}}-mcp core_tools() → {}", t.name) } else { fill(tr(self.lang, "Module::mcp_tools() of {0}"), &[&t.module]) }));
                if t.writer {
                    v.push(step(4, tr(self.lang, "Write"), tr(self.lang, "tower_core::write → audit_log under the MCP actor").into()));
                    v.push(step(5, tr(self.lang, "No SSE"), tr(self.lang, "own process without broadcast: open tabs see it on the next load").into()));
                }
                v.push(deep(slot("platform:mcp", tr(self.lang, "MCP server ({APP_BIN}-mcp)"), "🔌", None)));
            }
            "module" => {
                v.push(step(1, tr(self.lang, "Switch on"), tr(self.lang, "{APP_BIN}-server main.rs modules() (Cargo feature)").into()));
                v.push(step(2, tr(self.lang, "Migrations"), format!("init_modules → _migrations(module = \"{rest}\")")));
                v.push(step(3, tr(self.lang, "Routes"), if rest == self.domain { tr(self.lang, "Core REST /api/…").into() } else { fill(tr(self.lang, "/api/m/{0}/… (same auth/CSRF)"), &[&rest]) }));
                v.push(step(4, tr(self.lang, "UI"), tr(self.lang, "/api/meta (actions, jobs) + /modules.js").into()));
                v.push(deep(slot("platform:modules", tr(self.lang, "Modules"), "🧩", None)));
            }
            "ui" | "platform" => {
                if let Some(c) = concept(key) {
                    for (i, (at, what)) in c.chain.iter().enumerate() {
                        v.push(step(i + 1, at, what.to_string()));
                    }
                }
            }
            _ => {}
        }
        v
    }
}

// ── place in the system + glossary names ────────────────────────────────────

/// The platform's own repos (not an app's): the kernel and the shared modules.
const KERNEL_REPO: &str = "tower-core";
const SHARED_REPO: &str = "tower-modules";

/// Where an entry lives: its layer (`kernel` · `shared` · `app` · `docs`), its repo (dir under `~/projects`),
/// the crate dir or doc file inside that repo, and the module that owns it.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub layer: &'static str,
    pub repo: String,
    pub unit: String,
    pub module: Option<&'static str>,
}

/// A name as the glossary matcher compares it: lower case, alphanumerics only, `(…)` parts dropped —
/// „Quick bar“ = „quickbar“, „Image Lab (🎨)“ = „imagelab“, `tower-core` = „towercore“.
pub fn norm(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            c if c.is_alphanumeric() => out.extend(c.to_lowercase()),
            _ => {}
        }
    }
    out
}

/// The names a glossary term goes by: its name split at `/`, each [`norm`]ed, at least 3 characters.
fn term_names(t: &wiki_docs::Term) -> Vec<String> {
    t.name.split('/').map(norm).filter(|n| n.chars().count() >= 3).collect()
}

impl Wiki {
    /// The app's own repo dir under `~/projects`: the app name in lower case.
    pub fn app_repo() -> String {
        crate::app::get().name.to_lowercase()
    }
    /// The docs repo: the doc root's dir name (None without docs).
    pub fn docs_repo(&self) -> Option<String> {
        self.docs.root.as_ref().and_then(|r| r.file_name()).map(|n| n.to_string_lossy().into_owned())
    }
    /// The layer of a repo: `kernel` (tower-core) · `shared` (tower-modules) · `docs` (the doc root) · `app`.
    pub fn layer_of(&self, repo: &str) -> &'static str {
        if repo == KERNEL_REPO {
            "kernel"
        } else if repo == SHARED_REPO {
            "shared"
        } else if self.docs_repo().as_deref() == Some(repo) {
            "docs"
        } else {
            "app"
        }
    }
    /// Repo + crate dir of a module: `~/projects/<repo>/<dir>` → (repo, dir); a relative dir is the app's repo.
    pub fn module_home(&self, mid: &str) -> (String, String) {
        let d = self.crate_of(mid);
        match d.split_once("projects/").and_then(|(_, r)| r.split_once('/')) {
            Some((repo, dir)) => (repo.to_string(), dir.to_string()),
            None => (Self::app_repo(), d),
        }
    }
    fn module_place(&self, mid: &'static str) -> Place {
        let (repo, unit) = self.module_home(mid);
        Place { layer: self.layer_of(&repo), repo, unit, module: Some(mid) }
    }

    /// Where the entry `<kind>:<rest>` lives; `source` = the module whose [`WikiSource`] answered the key.
    /// None = nothing to place (an unknown key).
    pub fn place(&self, kind: &str, rest: &str, source: Option<&'static str>) -> Option<Place> {
        let kernel = |unit: String| Place { layer: "kernel", repo: KERNEL_REPO.into(), unit, module: None };
        let docs = |file: &str| self.docs_repo().map(|repo| Place { layer: "docs", repo, unit: file.to_string(), module: None });
        let ent = |ek: &str| registry().get(ek).map(|e| self.module_place(self.entity_module(e.key)));
        match kind {
            "entity" => ent(rest),
            "field" | "rel" => ent(rest.split_once('.')?.0),
            "module" => self.module(rest).map(|m| self.module_place(m.id)),
            "action" | "job" => self.module(rest.split_once('.')?.0).map(|m| self.module_place(m.id)),
            "mcp" => self.tool(rest).map(|t| if t.kernel { kernel("crates/tower-mcp".into()) } else { self.module_place(t.module) }),
            "ui" | "platform" => {
                // the first kernel crate among the concept's source files
                let c = concept(&format!("{kind}:{rest}"))?;
                let unit = c.src.iter().find_map(|(f, _)| f.strip_prefix("crates/").and_then(|r| r.split('/').next()).filter(|cr| cr.starts_with("tower-")));
                Some(kernel(unit.map(|cr| format!("crates/{cr}")).unwrap_or_default()))
            }
            "adr" => docs(&self.docs.adr(rest)?.file),
            "term" => docs("glossary.md"),
            "guide" => docs(&self.docs.guide(rest)?.file),
            _ => source.map(|m| self.module_place(m)),
        }
    }

    /// The first glossary term going by the [`norm`]ed name `n`.
    fn term_by_name(&self, n: &str) -> Option<&wiki_docs::Term> {
        self.docs.terms.iter().find(|t| term_names(t).iter().any(|x| x == n))
    }

    /// The head block of a page (`place`): crumbs layer › repo › crate › module (each a wiki link when that page
    /// exists — `has`), one sentence on how the layer relates to the rest, and the glossary terms that name this
    /// very thing, then the term for its kind (an entity, a module, …).
    fn place_json(&self, p: &Place, kind: &str, rest: &str, page: &Value, has: &dyn Fn(&str) -> bool) -> Value {
        let app = crate::app::get().name;
        let (lname, licon, lterm, note) = match p.layer {
            "kernel" => (tr(self.lang, "Kernel"), "⚙", norm("kernel"), tr(self.lang, "Kernel: domain-free, compiled into every app on the platform and naming none of them (ADR 0016).")),
            "shared" => (tr(self.lang, "Shared modules"), "🧩", norm(SHARED_REPO), tr(self.lang, "Shared module: one crate in tower-modules that each app compiles as its own instance (ADR 0022).")),
            "docs" => (tr(self.lang, "Docs"), "📚", String::new(), tr(self.lang, "Docs: prose read at runtime from {ENV}_DOC, so an edit shows without a deploy.")),
            _ => (tr(self.lang, "App"), "▣", norm(app), tr(self.lang, "App: lives only in the repo of {APP_NAME} and meets the kernel through the module contract.")),
        };
        let term_key = |t: &wiki_docs::Term| format!("term:{}", t.slug);
        let mut crumbs = vec![json!({"ref": self.term_by_name(&lterm).map(term_key), "name": lname, "icon": licon, "title": note})];
        let repo_key = format!("repo:{}", p.repo);
        crumbs.push(json!({"ref": has(&repo_key).then_some(repo_key), "name": p.repo, "icon": "🗂", "title": format!("~/projects/{}", p.repo)}));
        if !p.unit.is_empty() {
            let icon = if p.layer == "docs" { "📄" } else { "📦" };
            crumbs.push(json!({"name": p.unit.rsplit('/').next().unwrap_or(&p.unit), "icon": icon, "title": p.unit}));
        }
        if let Some(m) = p.module.filter(|_| kind != "module") {
            crumbs.push(json!({"ref": format!("module:{m}"), "name": self.module_name(m), "icon": "🧩"}));
        }
        // the glossary: names of this very thing (page name, key tail, entity singular, module label) …
        let mut cands = vec![norm(page["name"].as_str().unwrap_or("")), norm(rest.rsplit('.').next().unwrap_or(rest))];
        if let Some(e) = matches!(kind, "entity").then(|| registry().get(rest)).flatten() {
            cands.push(norm(e.singular));
        }
        if let Some(m) = p.module.filter(|_| kind == "module").and_then(|m| self.module(m)) {
            cands.push(norm(m.label));
        }
        let mut terms: Vec<Value> = vec![];
        let mut seen: Vec<&str> = vec![];
        if !matches!(kind, "term" | "adr" | "guide") {
            for t in self.docs.terms.iter().filter(|t| term_names(t).iter().any(|n| cands.contains(n))).take(3) {
                seen.push(&t.slug);
                terms.push(json!({"ref": term_key(t), "name": t.name.replace('`', ""), "note": wiki_docs::lead_excerpt(&t.md, 180)}));
            }
        }
        // … then what the glossary calls this kind of thing
        let kind_term = match kind {
            "entity" => "entity",
            "field" => "prop",
            "module" => "module",
            "action" => "rowaction",
            "job" => "jobkind",
            _ => "",
        };
        if let Some(t) = self.term_by_name(kind_term).filter(|t| !seen.contains(&t.slug.as_str())) {
            terms.push(json!({"ref": term_key(t), "name": t.name.replace('`', ""), "note": wiki_docs::lead_excerpt(&t.md, 180), "kind": true}));
        }
        json!({"layer": p.layer, "crumbs": crumbs, "note": note, "terms": terms})
    }
}

/// The page key a UI element resolves to (one resolver for the click verb and, later, the pipette — ADR 0011).
/// Mirrors `wikiKeyOf()` in `ui/wiki.js`; kept here so tests pin the grammar.
pub fn key_for(entity: Option<&str>, field: Option<&str>, action: Option<(&str, &str)>) -> Option<String> {
    if let Some((m, a)) = action {
        return Some(format!("action:{m}.{a}"));
    }
    let e = registry().get(entity?)?;
    match field {
        Some(f) if e.field(f).is_some() => Some(format!("field:{}.{f}", e.key)),
        _ => Some(format!("entity:{}", e.key)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::{ActionKind, ActionScope, JobKind, Module, RowAction};
    use crate::schema::Entity;

    struct Paint;
    const ACTS: &[RowAction] = &[RowAction {
        id: "paint", module: "paint", entity: "things", scope: ActionScope::Row, icon: "🎨", label: "Paint", title: "Paint it",
        kind: ActionKind::Job, target: "paint", permission: None, visible_if: None, group: false, hidden: false, params: &[],
    }, RowAction {
        id: "own", module: "paint", entity: "things", scope: ActionScope::Row, icon: "", label: "Own", title: "Own prose",
        kind: ActionKind::Ui, target: "own", permission: None, visible_if: None, group: false, hidden: false, params: &[],
    }];
    const JOBS: &[JobKind] = &[JobKind { kind: "paint", label: "Painting" }];
    impl Module for Paint {
        fn id(&self) -> &'static str {
            "paint"
        }
        fn label(&self) -> &'static str {
            "Paint shop"
        }
        fn entities(&self) -> &'static [Entity] {
            &[]
        }
        fn row_actions(&self) -> &'static [RowAction] {
            ACTS
        }
        fn job_kinds(&self) -> &'static [JobKind] {
            JOBS
        }
    }

    fn bg(page: &Value) -> Vec<Value> {
        page["sections"].as_array().unwrap().iter().find(|s| s["id"] == "hintergrund").map(|s| s["items"].as_array().unwrap().clone()).unwrap_or_default()
    }

    /// An action / job page without prose of its own carries the owning module's prose, labelled as the
    /// module's (ADR slots still follow); one with its own prose shows only that.
    #[test]
    fn action_and_job_pages_fall_back_to_module_prose() {
        crate::test_support::init();
        let dir = std::env::temp_dir().join(format!("towerwiki-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("modules")).unwrap();
        std::fs::create_dir_all(dir.join("decisions")).unwrap();
        std::fs::write(dir.join("modules/paint.md"), "# Module `paint`\n\n## What it does\nPaints things (ADR 0042).\n\n<!-- wiki:action:paint.own -->\n### Own\nOwn words.\n").unwrap();
        std::fs::write(dir.join("decisions/0042-paint.md"), "# ADR 0042 — Paint\n\nStatus: accepted\n\nBody\n").unwrap();
        let mods: Vec<Arc<dyn Module>> = vec![Arc::new(crate::test_support::Things), Arc::new(Paint)];
        let w = Wiki::new(&mods, &[], &rusqlite::Connection::open_in_memory().unwrap(), "philip").with_docs(Docs::load(&dir));
        for key in ["action:paint.paint", "job:paint.paint"] {
            let items = bg(&w.page(None, key, None).unwrap().unwrap());
            assert_eq!(items[0]["name"], "Module Paint shop — modules/paint.md", "{key}: {items:?}");
            assert!(items[0]["md"].as_str().unwrap().contains("Paints things"), "{key}");
            assert!(items.iter().any(|i| i["ref"] == "adr:0042"), "{key}: ADR slot kept: {items:?}");
        }
        let own = bg(&w.page(None, "action:paint.own", None).unwrap().unwrap());
        assert_eq!(own.len(), 1, "{own:?}");
        assert_eq!(own[0]["name"], "modules/paint.md");
        assert!(own[0]["md"].as_str().unwrap().contains("Own words"));
        // German label
        let wd = Wiki::new(&mods, &[], &rusqlite::Connection::open_in_memory().unwrap(), "philip").with_docs(Docs::load(&dir)).with_lang(Lang::De);
        assert_eq!(bg(&wd.page(None, "action:paint.paint", None).unwrap().unwrap())[0]["name"], "Modul Paint shop — modules/paint.md");
        // the guard helper: module:paint has prose, entity:things / module:things have none
        let miss = w.prose_required_missing();
        assert!(miss.contains(&"entity:things".to_string()) && miss.contains(&"module:things".to_string()), "{miss:?}");
        assert!(!miss.iter().any(|k| k == "module:paint" || !(k.starts_with("entity:") || k.starts_with("module:"))), "{miss:?}");
        // shared docs root: a marker in another app's module doc (`modules/<id>.md`, module not linked here) is
        // not dead in this build; an unknown marker anywhere else still is
        std::fs::write(dir.join("modules/elsewhere.md"), "# Module `elsewhere`\n\nThere.\n\n<!-- wiki:entity:ghosts -->\n### Ghosts\nBoo.\n").unwrap();
        std::fs::create_dir_all(dir.join("platform")).unwrap();
        std::fs::write(dir.join("platform/x.md"), "# X\n<!-- wiki:entity:typo -->\n## T\nt\n").unwrap();
        let dead = Wiki::new(&mods, &[], &rusqlite::Connection::open_in_memory().unwrap(), "philip").with_docs(Docs::load(&dir)).dead_links();
        assert!(!dead.iter().any(|d| d.contains("entity:ghosts")), "{dead:?}");
        assert!(dead.iter().any(|d| d.contains("entity:typo")), "{dead:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A module of another repo with its own wiki key family.
    struct Shelf;
    struct ShelfSource;
    impl WikiSource for ShelfSource {
        fn entries(&self, _w: &Wiki) -> Vec<IndexEntry> {
            ["tower-modules", "app"].iter().map(|r| IndexEntry { key: format!("repo:{r}"), name: r.to_string(), icon: "🗂".into(), category: "platform", subgroup: "Repositories".into() }).collect()
        }
        fn page(&self, _w: &Wiki, key: &str) -> Option<Value> {
            let r = key.strip_prefix("repo:").filter(|r| ["tower-modules", "app"].contains(r))?;
            Some(json!({"kind": "repo", "kinds": ["Repository"], "name": r, "icon": "🗂", "stats": [], "sections": [], "repo": r}))
        }
    }
    impl Module for Shelf {
        fn id(&self) -> &'static str {
            "shelf"
        }
        fn label(&self) -> &'static str {
            "Shelf"
        }
        fn crate_dir(&self) -> Option<&'static str> {
            Some("~/projects/tower-modules/crates/mod-shelf")
        }
        fn wiki_source(&self) -> Option<Arc<dyn WikiSource>> {
            Some(Arc::new(ShelfSource))
        }
    }

    /// Every page says where it lives (layer › repo › crate › module, linking the repo page a module source
    /// provides) and what the glossary calls it; a module source's keys are indexed and rendered through the
    /// kernel tail; a term page lists the entries it names.
    #[test]
    fn pages_carry_their_place_and_glossary_names() {
        crate::test_support::init();
        let dir = std::env::temp_dir().join(format!("towerwiki-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("glossary.md"), "# Glossary\n\n## Platform\n\n| Term | Meaning |\n|---|---|\n\
            | **core / kernel** | The domain-free heart. More. |\n| **tower-modules** | The repo of shared modules. |\n\
            | **module / brick** | A feature in its own crate. |\n| **entity** | A table with the view engine. |\n\
            | **Shelf (📚)** | Where things are kept. |\n").unwrap();
        let tool = McpTool { name: "get", writer: false, def: || json!({"name": "get", "inputSchema": {}}), call: |_, _| Ok(Value::Null) };
        let mods: Vec<Arc<dyn Module>> = vec![Arc::new(crate::test_support::Things), Arc::new(Shelf)];
        let w = Wiki::new(&mods, &[tool], &rusqlite::Connection::open_in_memory().unwrap(), "philip").with_docs(Docs::load(&dir));
        let place = |k: &str| w.page(None, k, None).unwrap().unwrap()["place"].clone();
        let crumbs = |p: &Value| p["crumbs"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();

        // a shared module: layer › repo (linked: the source has the page) › crate; its glossary names
        let m = place("module:shelf");
        assert_eq!(m["layer"], "shared");
        assert_eq!(crumbs(&m), ["Shared modules", "tower-modules", "mod-shelf"]);
        assert_eq!(m["crumbs"][0]["ref"], "term:tower-modules");
        assert_eq!(m["crumbs"][1]["ref"], "repo:tower-modules");
        let terms: Vec<&str> = m["terms"].as_array().unwrap().iter().map(|t| t["ref"].as_str().unwrap()).collect();
        assert_eq!(terms, ["term:shelf", "term:module-brick"], "{m}");
        assert_eq!(m["terms"][1]["kind"], true);
        assert_eq!(m["terms"][0]["note"], "Where things are kept.");

        // an app entity: the app's repo, the owning module last; "entity" is its kind term
        let e = place("entity:things");
        assert_eq!(e["layer"], "app");
        assert_eq!(crumbs(&e), ["App", "app", "things-domain", "Things"]);
        assert_eq!(e["crumbs"][3]["ref"], "module:things");
        assert!(e["terms"].as_array().unwrap().iter().any(|t| t["ref"] == "term:entity" && t["kind"] == true), "{e}");

        // a kernel tool and a kernel concept: Kernel › tower-core › its crate (no repo page here → no link)
        let t = place("mcp:get");
        assert_eq!(crumbs(&t), ["Kernel", "tower-core", "tower-mcp"]);
        assert_eq!(t["crumbs"][0]["ref"], "term:core-kernel");
        assert!(t["crumbs"][1]["ref"].is_null());
        assert_eq!(crumbs(&place("ui:wiki"))[2], "tower-core");

        // the source's keys: indexed, rendered through the kernel tail, placed in their module's repo
        assert!(w.keys().contains(&"repo:app".to_string()));
        let r = w.page(None, "repo:tower-modules", None).unwrap().unwrap();
        assert_eq!((r["key"].as_str(), r["category"].as_str()), (Some("repo:tower-modules"), Some("platform")));
        assert_eq!(r["place"]["layer"], "shared");
        // a repo page sits in the repo it is about, not in the module that renders it
        assert_eq!(w.page(None, "repo:app", None).unwrap().unwrap()["place"]["layer"], "app");
        assert!(w.page(None, "repo:nope", None).unwrap().is_none());
        assert!(w.page(None, "nocolon", None).unwrap().is_none());

        // the term page lists what it names
        let tp = w.page(None, "term:tower-modules", None).unwrap().unwrap();
        let used: Vec<&str> = tp["sections"].as_array().unwrap().iter().filter(|s| s["id"] == "verwendet_in").flat_map(|s| s["items"].as_array().unwrap()).filter_map(|i| i["ref"].as_str()).collect();
        assert_eq!(used, ["repo:tower-modules"], "{tp}");
        assert_eq!(tp["place"]["layer"], "docs");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn guides_group_in_the_index_and_step_within_their_group() {
        let dir = std::env::temp_dir().join(format!("towerwiki-groups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("guides")).unwrap();
        std::fs::write(dir.join("guides/01-product.md"), "---\ntitle: Product guide\n---\nBody\n").unwrap();
        std::fs::write(dir.join("guides/01-alpha.md"), "---\ntitle: Alpha\ngroup: Basics\n---\nBody\n").unwrap();
        std::fs::write(dir.join("guides/02-beta.md"), "---\ntitle: Beta\ngroup: Basics\n---\nBody\n").unwrap();
        let w = Wiki::new(&[], &[], &rusqlite::Connection::open_in_memory().unwrap(), "philip").with_docs(Docs::load(&dir));
        let idx = w.index();
        let group = |key: &str| idx.iter().find(|e| e.key == key).map(|e| e.subgroup.as_str()).unwrap();
        assert_eq!(group("guide:product"), "General");
        assert_eq!(group("guide:alpha"), "Basics");
        assert_eq!(group("guide:beta"), "Basics");
        let p = w.page(None, "guide:alpha", None).unwrap().unwrap();
        let stats = p["stats"].as_array().unwrap();
        assert!(stats.iter().any(|s| s["label"] == "Guide" && s["value"] == "1 of 2"), "{stats:?}");
        assert!(stats.iter().any(|s| s["label"] == "Group" && s["value"] == "Basics"), "{stats:?}");
        let next = p["sections"].as_array().unwrap().iter().find(|s| s["id"] == "andere_wege").unwrap();
        let links: Vec<&str> = next["items"].as_array().unwrap().iter().filter_map(|i| i["ref"].as_str()).collect();
        assert_eq!(links, ["guide:beta"], "{next:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
