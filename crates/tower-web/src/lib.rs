//! tower-web — the kernel's HTTP shell (ADR 0016, second-app plan stage A): auth (cookie session + CSRF
//! header), REST over the entity registry, views/prefs/undo/search/history, files + documents, SSE live refresh,
//! the wiki, `/api/m/<id>` module nesting and the embedded UI frame (`ui/`). Each app on the kernel gives
//! an [`AppSpec`] (name, brand, cookie, home entity, nav) and its [`AppHooks`] (domain extras) and merges its
//! own routes into [`router`]. No business vocabulary here (`tower-core/tests/purity.rs`).

pub mod md;

use anyhow::anyhow;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Multipart, Path, Query as Q, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::Stream;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tower_core::query::{self, FilterNode, Query, ViewConfig};
use tower_core::write;
use tower_core::module::{Host, Mark, Module};
use tower_core::{Db, load_options, now, registry};
use tower_files::Store;
use tokio::sync::broadcast;

type S = State<Arc<AppState>>;

/// What an app tells the shell about itself. Text placeholders in the UI frame (`{{APP}}`, `{{THEME}}`) and the
/// manifest / icon are filled from it; `/api/meta.app` hands `name`, `home` and `nav` to `app.js`.
pub struct AppSpec {
    /// App identity (name, version, env prefix, db file, doc dir) — also set in `tower_core::app`.
    pub app: tower_core::app::App,
    /// Session cookie name (cookies are per host, not per port: two apps on one host need two names).
    pub cookie: &'static str,
    /// Theme / background colour of manifest, icon and `<meta name="theme-color">`.
    pub theme_color: &'static str,
    /// Letter and ink colour of the SVG favicon.
    pub icon_letter: &'static str,
    pub icon_ink: &'static str,
    /// 180 px apple-touch-icon (PNG bytes).
    pub touch_icon: &'static [u8],
    /// Entity the UI opens first (None = the registry's first entity). `Some("start")` = the Start page is home for
    /// every user (slots or not) and lists the app's front doors (`nav`) on top as icon + label.
    pub home: Option<&'static str>,
    /// The app's front doors, in this order: the nav (a separator follows; the rest after it), Start's Modules
    /// row and the settings Doors section. A header-layout app with `home: "start"` shows them on Start, not
    /// in the bar — the bar keeps brand + Start + pins.
    pub nav: &'static [&'static str],
    /// UI language (`"de"` | `"en"`, ADR 0018): the string table `tower-web/ui/i18n.js` picks, served as
    /// `/api/meta.lang` and templated into `<html lang>` of index/login (each app passes its own).
    pub lang: &'static str,
    /// The app's theme additions, appended to the kernel's `/app.css` (domain colours, its own pages' rules).
    pub css: &'static str,
    /// Frame layout: the classic left sidebar, or the same entries as one bar above the page (`<body
    /// data-layout>` + `/api/meta.app.layout`; module `side()`/`foot()` hooks render into whichever is used).
    pub layout: Layout,
    /// Corner panel (ADR 0030): the fixed top-right `#corner` with status gauges + tool buttons (📖 / F / ☰ and the
    /// modules' `cornerTools()`), base window only. Off (`false`) = the old homes (header `.htools`, sidebar footer).
    pub corner: bool,
    /// Users who never get the corner panel even when `corner` is on — they keep the old homes (sidebar 📖 +
    /// footer / header ☰), as if the panel did not exist. Sent per user as `/api/meta.app.corner`.
    pub corner_off: &'static [&'static str],
}

/// Where the navigation sits (`AppSpec.layout`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Sidebar,
    Header,
}

impl Layout {
    pub fn as_str(self) -> &'static str {
        match self {
            Layout::Sidebar => "sidebar",
            Layout::Header => "header",
        }
    }
}

/// The app's domain extras inside the generic routes. Every method has a no-op default.
pub trait AppHooks: Send + Sync {
    /// Directory of extra `NN-slug.md` wiki guides (same format as `<DOC>/guides`, with frontmatter `group`),
    /// read per request alongside the app docs. `None` = docs guides only.
    fn wiki_guides(&self) -> Option<PathBuf> {
        None
    }
    /// Extra keys of `/api/meta` (e.g. counters the app's own pages show).
    fn meta(&self, _c: &rusqlite::Connection, _user: &str, _out: &mut Map<String, Value>) -> anyhow::Result<()> {
        Ok(())
    }
    /// Extra keys of one row (`GET /api/rows/{entity}/{id}`), after images / documents / history.
    fn row(&self, _c: &rusqlite::Connection, _entity: &str, _id: i64, _row: &mut Map<String, Value>) -> anyhow::Result<()> {
        Ok(())
    }
    /// Entities whose computed values follow an edit of `entity` (titles, totals): they get a refresh event.
    fn related(&self, _entity: &str) -> &'static [&'static str] {
        &[]
    }
    /// Does an image upload to `entity` change computed values elsewhere (then [`AppHooks::related`] refresh)?
    fn upload_related(&self, _entity: &str) -> bool {
        false
    }
    /// Alt-View origin of a field written by the non-human `actor` (batch `label`) → (mark state, tooltip).
    /// None = the generic `agent` mark.
    fn origin(&self, _actor: &str, _label: &str) -> Option<(&'static str, String)> {
        None
    }
    /// Last word on the Alt-View marks of these rows (after core + every module's `insights`).
    fn insights(&self, _c: &rusqlite::Connection, _entity: &str, _ids: &[i64], _marks: &mut Vec<Mark>) -> anyhow::Result<()> {
        Ok(())
    }
}

/// An app without domain extras.
pub struct NoHooks;
impl AppHooks for NoHooks {}

pub struct AppState {
    pub db: Arc<Db>,
    pub store: Store,
    pub events: broadcast::Sender<String>,
    pub secure_cookie: bool,
    /// The enabled modules (the domain module first), assembled by the app's `modules()`.
    pub modules: Vec<Arc<dyn Module>>,
    /// What module code sees of the app: db, data dir, live-refresh channel (same db/events as above).
    pub host: Arc<Host>,
    pub spec: &'static AppSpec,
    pub hooks: Arc<dyn AppHooks>,
    /// The app's MCP tool list for the wiki (core tools + the domain module's, in `tools/list` order).
    pub wiki_tools: Vec<tower_core::module::McpTool>,
}

const INDEX: &str = include_str!("../ui/index.html");
const LOGIN: &str = include_str!("../ui/login.html");
/// The de/en string table + `t()` (ADR 0018). Served before app.js; the only kernel UI file allowed to
/// contain German literals outside the Rust message table (`tower_core::i18n`).
const I18N_JS: &str = include_str!("../ui/i18n.js");
/// The shortcut registry (ADR 0020 §7): one source that both dispatches every global app-shell key and supplies
/// its display string per platform/language. Served after i18n.js, before app.js — it creates window.zw for app.js.
const KEYS_JS: &str = include_str!("../ui/keys.js");
/// Kernel tooltip (ADR 0020): one styled element replacing the native title tooltip in both apps.
const TOOLTIP_JS: &str = include_str!("../ui/tooltip.js");
const TOOLTIP_CSS: &str = include_str!("../ui/tooltip.css");
const APP_JS: &str = include_str!("../ui/app.js");
const APP_CSS: &str = include_str!("../ui/app.css");
const VIEWS_JS: &str = include_str!("../ui/views.js");
/// Chart layout (view type `chart`): draws the buckets of `/api/chart` as SVG, plus its view-settings part.
const CHART_JS: &str = include_str!("../ui/chart.js");
const WIKI_JS: &str = include_str!("../ui/wiki.js");
/// Pipette (Q), cursor ghost, clipboard token (ADR 0011 C2/C4); its CSS is appended to `/app.css`.
const QUICKBAR_JS: &str = include_str!("../ui/quickbar.js");
const QUICKBAR_CSS: &str = include_str!("../ui/quickbar.css");
/// Provisional payload-kind icons of the pipette ghost (monochrome, `currentColor`, used as CSS masks).
const Q_ICONS: &[(&str, &str)] = &[
    ("record.svg", include_str!("../ui/q-icons/record.svg")),
    ("token.svg", include_str!("../ui/q-icons/token.svg")),
    ("file.svg", include_str!("../ui/q-icons/file.svg")),
    ("value.svg", include_str!("../ui/q-icons/value.svg")),
    ("action.svg", include_str!("../ui/q-icons/action.svg")),
    ("create.svg", include_str!("../ui/q-icons/create.svg")),
    ("any.svg", include_str!("../ui/q-icons/any.svg")),
];
/// The UI-element → wiki-key resolver (`wikiRef`), owned by the kernel; loaded before wiki.js.
const RESOLVE_JS: &str = include_str!("../../tower-core/ui/resolve.js");
/// The kernel's only service worker (ADR 0048): shell precache, offline read cache. `{{BUILD}}` and `{{SHELL}}` are
/// filled per app at router build ([`sw_text`]).
const SW_JS: &str = include_str!("../ui/sw.js");

// ── errors ──────────────────────────────────────────────────────────────────

// ApiError / User live in tower-core's module contract so module crates share them.
pub use tower_core::module::web::{ApiError, User};
type R<T> = Result<T, ApiError>;

pub fn bad(s: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, s.into())
}

/// ADR 0052 §5: may `user` see `entity` — true when no module owns it or its owner is permitted.
fn entity_visible(st: &AppState, user: &str, entity: &str) -> bool {
    st.db.read(|c| Ok(tower_core::module::entity_permitted(c, user, entity))).unwrap_or(true)
}

/// ADR 0052 §5: refuse an entity of a module the user may not see — a hidden door answers exactly like a
/// missing one (404 "not found").
fn gate_entity(st: &AppState, user: &str, entity: &str) -> R<()> {
    if entity_visible(st, user, entity) {
        Ok(())
    } else {
        Err(ApiError(StatusCode::NOT_FOUND, "not found".into()))
    }
}

/// ADR 0052 §5: a nav door shows only if its key is an entity of a permitted module or a page of a permitted
/// module; keys that are neither (the domain door, Start) always show.
fn nav_key_visible(st: &AppState, user: &str, key: &str) -> bool {
    if registry().get(key).is_some() {
        return entity_visible(st, user, key);
    }
    if let Some(m) = st.modules.iter().find(|m| m.pages().contains(&key)) {
        return st.db.read(|c| Ok(tower_core::module::permits(c, user, m.permission()))).unwrap_or(true);
    }
    true
}

// ── auth ────────────────────────────────────────────────────────────────────

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|s| s.split(';')).find_map(|kv| {
        let (k, v) = kv.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

/// Reachable without a session: the login page and everything it and the service worker need before one exists.
fn is_public(path: &str) -> bool {
    path.starts_with("/q-icons/") || matches!(path, "/health" | "/login" | "/api/login" | "/sw.js" | "/app.css" | "/i18n.js" | "/keys.js" | "/tooltip.js" | "/tooltip.css" | "/app.js" | "/views.js" | "/chart.js" | "/resolve.js" | "/wiki.js" | "/quickbar.js" | "/manifest.webmanifest" | "/icon.svg" | "/apple-touch-icon.png")
}

async fn auth_mw(State(st): S, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    if is_public(&path) {
        return next.run(req).await;
    }
    let user = cookie(req.headers(), st.spec.cookie).and_then(|t| st.db.read(|c| tower_auth::session(c, &t)).ok().flatten());
    let Some((name, csrf)) = user else {
        if path.starts_with("/api/") || path.starts_with("/f/") {
            return ApiError(StatusCode::UNAUTHORIZED, "login required".into()).into_response();
        }
        return Redirect::to("/login").into_response();
    };
    if req.method() != Method::GET && req.method() != Method::HEAD {
        let sent = req.headers().get("x-csrf").and_then(|v| v.to_str().ok()).unwrap_or("");
        if sent != csrf {
            return ApiError(StatusCode::FORBIDDEN, "bad csrf token".into()).into_response();
        }
    }
    req.extensions_mut().insert(User { name, csrf });
    next.run(req).await
}

#[derive(Deserialize)]
struct LoginIn {
    user: String,
    password: String,
}

fn client_ip(headers: &HeaderMap, peer: SocketAddr) -> String {
    headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| peer.ip().to_string())
}

async fn login(State(st): S, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(b): Json<LoginIn>) -> R<Response> {
    let ip = client_ip(&headers, peer);
    let db = st.db.clone();
    let res = tokio::task::spawn_blocking(move || db.write(|c| tower_auth::login(c, &b.user, &b.password, &ip)))
        .await
        .map_err(|e| anyhow!("{e}"))??;
    match res {
        Ok(s) => {
            let secure = if st.secure_cookie { "; Secure" } else { "" };
            let ck = format!("{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{secure}", st.spec.cookie, s.token, tower_auth::SESSION_DAYS * 86400);
            let mut r = Json(json!({"ok": true, "user": s.user})).into_response();
            r.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&ck).unwrap());
            Ok(r)
        }
        // message table (ADR 0018): the login page renders before /api/meta, so the error text comes from the server's lang.
        Err(tower_auth::LoginError::RateLimited) => Err(ApiError(StatusCode::TOO_MANY_REQUESTS,
            if st.spec.lang == "en" { "Too many attempts – wait 15 minutes.".into() } else { "Zu viele Fehlversuche – 15 Minuten warten.".into() })),
        Err(tower_auth::LoginError::Bad) => Err(ApiError(StatusCode::UNAUTHORIZED,
            if st.spec.lang == "en" { "Wrong name or password.".into() } else { "Name oder Passwort falsch.".into() })),
    }
}

async fn logout(State(st): S, headers: HeaderMap) -> R<Response> {
    if let Some(t) = cookie(&headers, st.spec.cookie) {
        st.db.write(|c| tower_auth::logout(c, &t))?;
    }
    let mut r = Json(json!({"ok": true})).into_response();
    let ck = format!("{}=; Path=/; Max-Age=0", st.spec.cookie);
    r.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&ck).unwrap());
    Ok(r)
}

// ── static ──────────────────────────────────────────────────────────────────

fn asset(body: &'static str, ctype: &'static str) -> Response {
    ([(header::CONTENT_TYPE, ctype), (header::CACHE_CONTROL, "no-cache")], body).into_response()
}

/// One provisional pipette icon (`/q-icons/<kind>.svg`); unknown names 404.
async fn q_icon(Path(name): Path<String>) -> Response {
    match Q_ICONS.iter().find(|(n, _)| *n == name) {
        Some((_, svg)) => ([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "max-age=86400")], *svg).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The app's text assets, filled from the [`AppSpec`] and the modules once at router build (leaked: they live as long
/// as the process).
struct Texts {
    css: &'static str,
    index: &'static str,
    login: &'static str,
    manifest: &'static str,
    icon: &'static str,
    modules_js: &'static str,
    sw: &'static str,
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn texts(spec: &AppSpec, mods: &[Arc<dyn Module>]) -> Texts {
    let page = |t: &str| leak(t.replace("{{APP}}", spec.app.name).replace("{{THEME}}", spec.theme_color).replace("{{LANG}}", spec.lang).replace("{{LAYOUT}}", spec.layout.as_str()));
    let (n, c) = (spec.app.name, spec.theme_color);
    let css = leak(format!("{APP_CSS}\n{QUICKBAR_CSS}\n{}", spec.css));
    let index = page(INDEX);
    let manifest = leak(format!(
        r##"{{"name":"{n}","short_name":"{n}","start_url":"/","display":"standalone","background_color":"{c}","theme_color":"{c}","icons":[{{"src":"/icon.svg","sizes":"any","type":"image/svg+xml"}},{{"src":"/apple-touch-icon.png","sizes":"180x180","type":"image/png"}}]}}"##
    ));
    let icon = leak(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" fill="{c}"/><text x="32" y="44" font-family="Georgia,serif" font-size="36" fill="{}" text-anchor="middle">{}</text></svg>"##,
        spec.icon_ink, spec.icon_letter
    ));
    let modules_js = leak(modules_bundle(mods));
    // every byte the precache holds: a change to any of them is a new BUILD, so the browser installs the new worker
    let mut shell: Vec<&[u8]> = [APP_JS, I18N_JS, KEYS_JS, TOOLTIP_JS, TOOLTIP_CSS, VIEWS_JS, CHART_JS, RESOLVE_JS, WIKI_JS, QUICKBAR_JS, css, index, manifest, icon, modules_js]
        .iter()
        .map(|s| s.as_bytes())
        .collect();
    shell.extend(Q_ICONS.iter().map(|(_, svg)| svg.as_bytes()));
    shell.push(spec.touch_icon);
    let sw = leak(sw_text(&build_id(n, spec.app.version, &shell)));
    Texts { css, index, login: page(LOGIN), manifest, icon, modules_js, sw }
}

/// The service worker's version tag (ADR 0048): `<app>-<version>-<hash of every shell asset>`. Stable for one binary
/// (std's `DefaultHasher` with its fixed keys); any changed byte — or a new Rust std — yields a new one.
fn build_id(app: &str, version: &str, assets: &[&[u8]]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    for a in assets {
        a.hash(&mut h);
    }
    format!("{app}-{version}-{:016x}", h.finish())
}

/// What the service worker precaches into `zw-shell-<BUILD>`: the page, every script / stylesheet / icon of
/// `index.html` and the pipette icons `quickbar.css` masks with.
fn shell_urls() -> Vec<String> {
    let mut v: Vec<String> = ["/", "/i18n.js", "/keys.js", "/tooltip.js", "/app.css", "/tooltip.css", "/manifest.webmanifest", "/icon.svg", "/apple-touch-icon.png", "/app.js", "/views.js", "/chart.js", "/quickbar.js", "/resolve.js", "/wiki.js", "/modules.js"]
        .into_iter()
        .map(String::from)
        .collect();
    v.extend(Q_ICONS.iter().map(|(n, _)| format!("/q-icons/{n}")));
    v
}

/// `/sw.js` with its BUILD and precache list filled in as JSON literals (the placeholders keep `ui/sw.js` valid JS).
fn sw_text(build: &str) -> String {
    SW_JS.replace("'{{BUILD}}'", &json!(build).to_string()).replace("['{{SHELL}}']", &json!(shell_urls()).to_string())
}

// ── meta ────────────────────────────────────────────────────────────────────

/// The views `viewer` may see (shared + own private, ADR 0010); None = every view (bench).
pub fn views_json(db: &Db, viewer: Option<&str>) -> anyhow::Result<Vec<Value>> {
    db.read(|c| tower_core::views::list(c, viewer))
}

async fn meta(State(st): S, axum::Extension(u): axum::Extension<User>) -> R<Json<Value>> {
    let options = st.db.read(|c| load_options(c))?;
    let entities: Vec<&tower_core::schema::Entity> = registry().entities.iter().filter(|e| entity_visible(&st, &u.name, e.key)).collect();
    let nav: Vec<&'static str> = st.spec.nav.iter().copied().filter(|k| nav_key_visible(&st, &u.name, k)).collect();
    let mut out = json!({
        "user": u.name, "csrf": u.csrf,
        "entities": entities,
        "options": options,
        "views": views_json(&st.db, Some(&u.name))?,
        "me": {"name": u.name, "prefs": st.db.read(|c| tower_core::prefs::all(c, &u.name))?},
        "door_settings": st.db.read(|c| tower_core::door_settings::all(c))?,
        "app": {"name": st.spec.app.name, "home": st.spec.home, "nav": nav, "lang": st.spec.lang, "layout": st.spec.layout.as_str(), "corner": st.spec.corner && !st.spec.corner_off.contains(&u.name.as_str())},
        "lang": st.spec.lang,
        "app_version": st.spec.app.version,
        "modules": modules_json(&st, &u.name),
        "actions": actions_json(&st, &u.name),
        "mcp": MCP_REACH.get_or_init(|| mcp_reach(&st.modules)),
    });
    let m = out.as_object_mut().unwrap();
    st.db.read(|c| st.hooks.meta(c, &u.name, m))?;
    Ok(Json(out))
}

/// `/api/meta.modules`: the enabled modules the user may see (core first), with their job kinds.
fn modules_json(st: &AppState, user: &str) -> Value {
    json!(st.modules.iter().filter(|m| st.db.read(|c| Ok(tower_core::module::permits(c, user, m.permission()))).unwrap_or(true)).map(|m| json!({
        "id": m.id(), "label": m.label(), "permission": m.permission(), "pages": m.pages(), "jobs": m.job_kinds(),
    })).collect::<Vec<_>>())
}

/// [`mcp_reach`] of the app's modules, built on the first `/api/meta` (one `AppState` per process).
static MCP_REACH: std::sync::OnceLock<Value> = std::sync::OnceLock::new();

/// `/api/meta.mcp` (Alt-View tag after the page header): `{entities: {key: lvl}, modules: {id: lvl}}`.
/// `plus` = the module contributes its own MCP tools, `base` = only the kernel's generic tools (find/get/create/update)
/// reach its entities; a module with neither is absent. Read from the server's modules: every module with tools or
/// entities is linked into the app's MCP binary too (a server-only module has neither).
pub fn mcp_reach(mods: &[Arc<dyn Module>]) -> Value {
    let (mut entities, mut modules) = (Map::new(), Map::new());
    for m in mods {
        let ents = m.entities();
        let lvl = if !m.mcp_tools().is_empty() { "plus" } else if !ents.is_empty() { "base" } else { continue };
        modules.insert(m.id().into(), lvl.into());
        for e in ents {
            entities.insert(e.key.into(), lvl.into());
        }
    }
    json!({"entities": entities, "modules": modules})
}

/// `/api/meta.actions`: every registered row action of the visible modules, in module order.
fn actions_json(st: &AppState, user: &str) -> Value {
    json!(st.modules.iter()
        .filter(|m| st.db.read(|c| Ok(tower_core::module::permits(c, user, m.permission()))).unwrap_or(true))
        .flat_map(|m| m.row_actions().iter())
        .filter(|a| st.db.read(|c| Ok(tower_core::module::permits(c, user, a.permission))).unwrap_or(true))
        .collect::<Vec<_>>())
}

/// `/modules.js`: the UI scripts of every enabled module, concatenated (loaded after app.js / views.js). Built once at
/// router build: it is part of the service worker's BUILD.
fn modules_bundle(mods: &[Arc<dyn Module>]) -> String {
    let mut js = String::new();
    for m in mods {
        if let Some(src) = m.ui_js() {
            js.push_str(&format!("/* ── module {} ── */\n", m.id()));
            js.push_str(src);
            js.push('\n');
        }
    }
    js
}

// ── X-ray (ADR 0008) ────────────────────────────────────────────────────────

/// Alt-View origin of a field's last write → (mark state, tooltip). A person = no fill (`info`); any other actor
/// = brown (`agent`) unless the app's [`AppHooks::origin`] names it (e.g. a research job = blue).
fn origin(hooks: &dyn AppHooks, actor: &str, label: &str, human: bool) -> (&'static str, String) {
    if human {
        return ("info", format!("zuletzt {actor}"));
    }
    hooks.origin(actor, label).unwrap_or_else(|| ("agent", format!("zuletzt {actor}")))
}

#[derive(Deserialize)]
struct InsightIn {
    ids: Vec<i64>,
}

/// `POST /api/insight/{entity} {ids}` → `{marks}`: what the X-ray view (hold Opt/Alt) paints. Core contributes
/// field provenance (who wrote each field last; an agent → `agent`) and a technical row line; every module
/// adds its own marks via `Module::insights`. Read-only; capped at 2000 rows (the open table view).
async fn insight(State(st): S, axum::Extension(u): axum::Extension<User>, Path(entity): Path<String>, Json(b): Json<InsightIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let e = registry().get(&entity).ok_or_else(|| bad("unknown entity"))?;
    let ids: Vec<i64> = b.ids.into_iter().take(2000).collect();
    let ids_json = serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into());
    let mods = st.modules.clone();
    let hooks = st.hooks.clone();
    let marks = st.db.read(|c| {
        use tower_core::module::Mark;
        let humans: Vec<String> = c.prepare("SELECT name FROM users")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let mut last: HashMap<(i64, String), (String, String, String)> = HashMap::new();
        let mut s = c.prepare("SELECT a.row_id, a.field, a.actor, a.ts, COALESCE(b.label, '') FROM audit_log a LEFT JOIN batches b ON b.id = a.batch_id WHERE a.entity = ? AND a.action = 'update' AND a.field IS NOT NULL AND a.row_id IN (SELECT value FROM json_each(?)) ORDER BY a.id")?;
        let it = s.query_map(params![e.key, ids_json], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?)))?;
        for x in it {
            let (row, field, actor, ts, label) = x?;
            last.insert((row, field), (actor, ts, label));
        }
        let mut out: Vec<Mark> = last.into_iter().filter(|((_, f), _)| !f.starts_with('_')).map(|((row, field), (actor, ts, label))| {
            let (state, who) = origin(hooks.as_ref(), &actor, &label, humans.contains(&actor));
            Mark::new(row, &field, state, "Herkunft", format!("{who} · {}", ts.replace('T', " ")))
        }).collect();
        for m in &mods {
            match m.insights(c, &entity, &ids) {
                Ok(v) => out.extend(v),
                Err(err) => tracing::warn!("insights {}: {err:#}", m.id()),
            }
        }
        hooks.insights(c, e.key, &ids, &mut out)?;
        Ok(out)
    })?;
    Ok(Json(json!({ "marks": marks })))
}

// ── views + queries ─────────────────────────────────────────────────────────

#[derive(Deserialize)]
pub struct QueryIn {
    pub entity: String,
    #[serde(default)]
    pub config: ViewConfig,
    #[serde(default)]
    pub extra: Option<FilterNode>,
    #[serde(default)]
    pub trash: bool,
}

pub fn run_query(db: &Db, q: &QueryIn) -> R<Value> {
    let e = registry().get(&q.entity).ok_or_else(|| bad("unknown entity"))?;
    let query = Query::new(e, &q.config, q.extra.clone())?;
    let res = db.read(|c| query::run(c, &query, q.trash))?;
    Ok(serde_json::to_value(res).map_err(|e| anyhow!(e))?)
}

async fn query_rows(State(st): S, axum::Extension(u): axum::Extension<User>, Json(q): Json<QueryIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &q.entity)?;
    let db = st.db.clone();
    let v = tokio::task::spawn_blocking(move || run_query(&db, &q)).await.map_err(|e| anyhow!("{e}"))??;
    Ok(Json(v))
}

/// `POST /api/chart` (same body as `/api/query`): the view's rows folded into chart buckets
/// (`tower_core::chart`). 400 when `config.chart` is not a v1 chart.
async fn chart_rows(State(st): S, axum::Extension(u): axum::Extension<User>, Json(q): Json<QueryIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &q.entity)?;
    let e = registry().get(&q.entity).ok_or_else(|| bad("unknown entity"))?;
    if tower_core::chart::ChartCfg::parse(q.config.chart.as_ref()).is_none() {
        return Err(bad("config.chart is not a v1 chart"));
    }
    let db = st.db.clone();
    let v = tokio::task::spawn_blocking(move || db.read(|c| tower_core::chart::chart_now(c, e, &q.config, q.extra.clone(), q.trash)))
        .await
        .map_err(|e| anyhow!("{e}"))??;
    Ok(Json(v))
}

#[derive(Deserialize)]
struct ViewIn {
    entity: Option<String>,
    name: Option<String>,
    #[serde(rename = "type")]
    vtype: Option<String>,
    config: Option<ViewConfig>,
    /// create only: insert at this index (0 = first); absent = last. Reorder via `PUT /api/views/order`.
    position: Option<usize>,
    /// create only: true = private to the creating user („Nur für mich“, ADR 0010); default shared.
    private: Option<bool>,
}

fn views_changed(st: &AppState) {
    let _ = st.events.send(json!({"kind": "views"}).to_string());
}

async fn create_view(State(st): S, axum::Extension(u): axum::Extension<User>, Json(v): Json<ViewIn>) -> R<Json<Value>> {
    let entity = v.entity.ok_or_else(|| bad("entity required"))?;
    let cfg = serde_json::to_value(v.config.unwrap_or_default()).map_err(|e| bad(&e.to_string()))?;
    let name = v.name.unwrap_or_else(|| "Neue Ansicht".into());
    let vtype = v.vtype.unwrap_or_else(|| "table".into());
    let owner = v.private.unwrap_or(false).then_some(u.name.as_str());
    let (id, batch) = st.db.write(|c| tower_core::views::create(c, &u.name, &entity, &name, &vtype, &cfg, v.position, owner))?;
    views_changed(&st);
    Ok(Json(json!({"id": id, "batch": batch})))
}

async fn update_view(State(st): S, axum::Extension(u): axum::Extension<User>, Path(id): Path<i64>, Json(v): Json<ViewIn>) -> R<Json<Value>> {
    let cfg = v.config.map(|c| serde_json::to_value(c)).transpose().map_err(|e| bad(&e.to_string()))?;
    let batch = st.db.write(|c| tower_core::views::update(c, &u.name, id, v.name.as_deref(), v.vtype.as_deref(), cfg.as_ref()))?;
    views_changed(&st);
    Ok(Json(json!({"ok": true, "batch": batch})))
}

async fn delete_view(State(st): S, axum::Extension(u): axum::Extension<User>, Path(id): Path<i64>) -> R<Json<Value>> {
    let (_, batch) = st.db.write(|c| tower_core::views::delete(c, &u.name, id))?;
    views_changed(&st);
    Ok(Json(json!({"ok": true, "batch": batch})))
}

#[derive(Deserialize)]
struct ViewOrderIn {
    entity: String,
    ids: Vec<i64>,
}

/// One entity's view order in one transaction: `ids` first, unlisted views keep their order after them.
async fn order_views(State(st): S, axum::Extension(u): axum::Extension<User>, Json(b): Json<ViewOrderIn>) -> R<Json<Value>> {
    let batch = st.db.write(|c| tower_core::views::reorder(c, &u.name, &b.entity, &b.ids))?;
    views_changed(&st);
    Ok(Json(json!({"ok": true, "batch": batch})))
}

/// One personal pref of the logged-in user (`/api/meta.me.prefs.<key>`); body = the JSON value, null clears.
/// Not audited, no SSE broadcast (only this user's own tabs care; they re-read `/api/meta`).
async fn put_pref(State(st): S, axum::Extension(u): axum::Extension<User>, Path(key): Path<String>, Json(v): Json<Value>) -> R<Json<Value>> {
    st.db.write(|c| tower_core::prefs::set(c, &u.name, &key, &v))?;
    Ok(Json(json!({"ok": true})))
}

// ── door settings ───────────────────────────────────────────────────────────
// The settings overlay of a door (right-click on it in the nav / Start's module row, or the settings hub → Modules)
// and the icon slots of a door (settings hub → Icons). App-wide, not audited; every change is broadcast as
// `{kind: "doors", door_settings}` so every open window repaints its doors and slots.

fn door_changed(st: &AppState) -> R<Json<Value>> {
    let all = st.db.read(|c| tower_core::door_settings::all(c))?;
    let _ = st.events.send(json!({"kind": "doors", "door_settings": all}).to_string());
    Ok(Json(json!({"door_settings": all})))
}

/// The picture of the multipart's first file part becomes door setting `key` (`icon` / `icon:<slot>`) of `door` — a
/// square PNG (`tower_files::icon_png`) in the file store; anything but PNG/JPEG/GIF/WebP is refused with 400.
async fn icon_set(st: &AppState, u: &User, door: &str, key: &str, mut mp: Multipart) -> R<Json<Value>> {
    if !tower_core::door_settings::valid_door(door) || !tower_core::door_settings::valid_key(key) {
        return Err(bad("bad door or slot"));
    }
    let field = mp.next_field().await.map_err(|e| bad(&e.to_string()))?.ok_or_else(|| bad("no file"))?;
    let fname = field.file_name().map(String::from);
    let bytes = field.bytes().await.map_err(|e| bad(&e.to_string()))?;
    let png = tokio::task::spawn_blocking(move || tower_files::icon_png(&bytes)).await.map_err(|e| anyhow!("{e}"))?.map_err(|e| bad(&e.to_string()))?;
    let store = st.store.clone();
    st.db.write(|c| {
        let s = store.put(c, &png, fname.as_deref(), None)?;
        tower_core::door_settings::set(c, door, key, &json!(format!("{}.{}", s.sha, s.ext)), &u.name)
    })?;
    door_changed(st)
}

/// Back to the built-in icon (the uploaded file stays in the store).
fn icon_clear(st: &AppState, u: &User, door: &str, key: &str) -> R<Json<Value>> {
    st.db.write(|c| tower_core::door_settings::set(c, door, key, &Value::Null, &u.name)).map_err(|e| bad(&e.to_string()))?;
    door_changed(st)
}

/// `POST /api/doors/{door}/icon` (multipart): the picture becomes the door's icon (`icon_set`).
async fn door_icon_set(State(st): S, axum::Extension(u): axum::Extension<User>, Path(door): Path<String>, mp: Multipart) -> R<Json<Value>> {
    icon_set(&st, &u, &door, "icon", mp).await
}

/// `DELETE /api/doors/{door}/icon`: back to the door's own icon.
async fn door_icon_clear(State(st): S, axum::Extension(u): axum::Extension<User>, Path(door): Path<String>) -> R<Json<Value>> {
    icon_clear(&st, &u, &door, "icon")
}

/// `POST /api/doors/{door}/icon/{slot}` (multipart): the picture becomes icon slot `slot` of the door (`icon_set`).
async fn slot_icon_set(State(st): S, axum::Extension(u): axum::Extension<User>, Path((door, slot)): Path<(String, String)>, mp: Multipart) -> R<Json<Value>> {
    icon_set(&st, &u, &door, &format!("icon:{slot}"), mp).await
}

/// `DELETE /api/doors/{door}/icon/{slot}`: back to the slot's built-in icon.
async fn slot_icon_clear(State(st): S, axum::Extension(u): axum::Extension<User>, Path((door, slot)): Path<(String, String)>) -> R<Json<Value>> {
    icon_clear(&st, &u, &door, &format!("icon:{slot}"))
}

// ── rows ────────────────────────────────────────────────────────────────────

pub fn emit(st: &AppState, entity: &str, ids: &[i64], actor: &str, batch: Option<i64>) {
    tower_core::module::emit(&st.events, entity, ids, actor, batch);
}

async fn get_row(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, id)): Path<(String, i64)>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let e = registry().get(&entity).ok_or_else(|| bad("unknown entity"))?;
    let mut row = st.db.read(|c| query::get_row(c, e, id))?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "not found".into()))?;
    let note = row.get("note_md").and_then(|v| v.as_str()).unwrap_or("").to_string();
    row.insert("note_html".into(), json!(md::render(&note)));
    if let Some((itab, iown)) = tower_core::schema::image_table(e.key).filter(|_| e.has_images) {
        let imgs = st.db.read(|c| {
            let mut s = c.prepare(&format!(
                "SELECT pi.id, f.sha256 || '.' || f.ext, f.width, f.height, pi.alt, f.bytes, f.mime, f.orig_name, f.created_at FROM {itab} pi JOIN files f ON f.id = pi.file_id WHERE pi.{iown} = ? ORDER BY pi.position, pi.id"
            ))?;
            let v = s
                .query_map([id], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "w": r.get::<_, Option<i64>>(2)?, "h": r.get::<_, Option<i64>>(3)?, "alt": r.get::<_, Option<String>>(4)?,
                    "bytes": r.get::<_, i64>(5)?, "mime": r.get::<_, String>(6)?, "orig_name": r.get::<_, Option<String>>(7)?, "created": r.get::<_, String>(8)?})))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(v)
        })?;
        row.insert("images".into(), json!(imgs));
    }
    let docs = st.db.read(|c| list_documents(c, &entity, id))?;
    row.insert("documents".into(), json!(docs));
    let hist = st.db.read(|c| {
        let mut s = c.prepare("SELECT ts, actor, action, field, old, new, batch_id FROM audit_log WHERE entity = ? AND row_id = ? ORDER BY id DESC LIMIT 60")?;
        let v = s
            .query_map(params![entity, id], |r| {
                Ok(json!({"ts": r.get::<_, String>(0)?, "actor": r.get::<_, String>(1)?, "action": r.get::<_, String>(2)?, "field": r.get::<_, Option<String>>(3)?,
                    "old": serde_json::from_str::<Value>(&r.get::<_, String>(4)?).unwrap_or(Value::Null),
                    "new": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or(Value::Null), "batch": r.get::<_, Option<i64>>(6)?}))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    })?;
    row.insert("history".into(), json!(hist));
    st.db.read(|c| st.hooks.row(c, &entity, id, &mut row))?;
    Ok(Json(Value::Object(row)))
}

/// The record hover tooltip's light read (ADR 0020 §3): title + the entity's `tip_fields`, shaped by the
/// view's tooltip field `?body=<key>` (empty = no body) and closed by the newest change of `?track=<key>`
/// (absent = the entity's first status field) — see [`query::get_tip`]. 404 for an entity without
/// `tip_fields` and without a `body` key, or a missing / trashed row. Same auth as the row read.
async fn get_tip(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, id)): Path<(String, i64)>, req: Request) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let e = registry().get(&entity).ok_or_else(|| bad("unknown entity"))?;
    let param = |name: &str| req.uri().query().and_then(|q| q.split('&').find_map(|p| p.split_once('=').filter(|(k, _)| *k == name).map(|(_, v)| v)));
    let (body, track) = (param("body"), param("track"));
    if e.tip_fields.is_empty() && body.is_none_or(str::is_empty) {
        return Err(ApiError(StatusCode::NOT_FOUND, "no tooltip fields".into()));
    }
    let tip = st.db.read(|c| query::get_tip(c, e, id, body, track))?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "not found".into()))?;
    Ok(Json(tip))
}

#[derive(Deserialize)]
struct PatchIn {
    version: Option<i64>,
    changes: Map<String, Value>,
}

async fn patch_row(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, id)): Path<(String, i64)>, Json(b): Json<PatchIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let actor = u.name.clone();
    let ent = entity.clone();
    let (v, batch) = st.db.write(|c| write::update(c, &actor, &ent, id, b.version, &b.changes))?;
    emit(&st, &entity, &[id], &u.name, Some(batch));
    related_emit(&st, &entity, &b.changes);
    Ok(Json(json!({"version": v, "batch": batch})))
}

#[derive(Deserialize)]
struct RelIn {
    field: String,
    target: i64,
}

/// Pipette drop (ADR 0011 C3): link one record into an editable relation. `{"batch": null}` = already linked.
async fn add_rel(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, id)): Path<(String, i64)>, Json(b): Json<RelIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let actor = u.name.clone();
    let ent = entity.clone();
    let r = st.db.write(|c| write::add_rel(c, &actor, &ent, id, &b.field, b.target))?;
    let Some((v, batch)) = r else { return Ok(Json(json!({"version": null, "batch": null}))) };
    emit(&st, &entity, &[id], &u.name, Some(batch));
    let mut m = Map::new();
    m.insert(b.field.clone(), json!([b.target]));
    related_emit(&st, &entity, &m);
    Ok(Json(json!({"version": v, "batch": batch})))
}

/// Edits that change computed values elsewhere (titles, totals) refresh the related entities ([`AppHooks::related`]).
pub fn related_emit(st: &AppState, entity: &str, changes: &Map<String, Value>) {
    let others = st.hooks.related(entity);
    if changes.is_empty() {
        return;
    }
    for o in others {
        let _ = st.events.send(json!({"kind": "rows", "entity": o, "ids": [], "actor": "", "batch": null}).to_string());
    }
}

#[derive(Deserialize)]
struct CreateIn {
    #[serde(default)]
    values: Map<String, Value>,
}

async fn create_row(State(st): S, axum::Extension(u): axum::Extension<User>, Path(entity): Path<String>, Json(b): Json<CreateIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let actor = u.name.clone();
    let ent = entity.clone();
    let (id, batch) = st.db.write(|c| write::create(c, &actor, &ent, &b.values))?;
    emit(&st, &entity, &[id], &u.name, Some(batch));
    related_emit(&st, &entity, &b.values);
    Ok(Json(json!({"id": id, "batch": batch})))
}

#[derive(Deserialize)]
struct BulkIn {
    ids: Vec<i64>,
    #[serde(default)]
    changes: Map<String, Value>,
    #[serde(default)]
    restore: bool,
}

async fn bulk(State(st): S, axum::Extension(u): axum::Extension<User>, Path(entity): Path<String>, Json(b): Json<BulkIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    if b.ids.is_empty() || b.ids.len() > 5000 {
        return Err(bad("1..5000 ids"));
    }
    let actor = u.name.clone();
    let ent = entity.clone();
    let batch = st.db.write(|c| write::bulk_update(c, &actor, &ent, &b.ids, &b.changes))?;
    emit(&st, &entity, &b.ids, &u.name, Some(batch));
    related_emit(&st, &entity, &b.changes);
    Ok(Json(json!({"batch": batch})))
}

#[derive(Deserialize)]
struct OptDelIn {
    name: String,
    #[serde(default)]
    dry: bool,
}

/// Retire an option: `dry` returns how many rows carry it; otherwise strips it from them (one undo step) and
/// removes it from the option list.
async fn delete_option(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, field)): Path<(String, String)>, Json(b): Json<OptDelIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let actor = u.name.clone();
    let (ent, fld) = (entity.clone(), field.clone());
    let (n, batch) = st.db.write(|c| write::delete_option(c, &actor, &ent, &fld, &b.name, b.dry)).map_err(|e| bad(&e.to_string()))?;
    if !b.dry {
        let _ = st.events.send(json!({"kind": "views"}).to_string());
        emit(&st, &entity, &[], &u.name, batch);
    }
    Ok(Json(json!({"rows": n, "batch": batch})))
}

#[derive(Deserialize)]
struct OptEditIn {
    name: String,
    #[serde(default)]
    new_name: Option<String>,
    #[serde(default)]
    color: Option<String>,
}

/// Edit an option (Notion's option menu): rename — rows + saved views follow, one undo step — and/or recolour.
async fn edit_option(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, field)): Path<(String, String)>, Json(b): Json<OptEditIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let actor = u.name.clone();
    let (ent, fld) = (entity.clone(), field.clone());
    let (n, batch) = st.db.write(|c| write::edit_option(c, &actor, &ent, &fld, &b.name, b.new_name.as_deref(), b.color.as_deref())).map_err(|e| bad(&e.to_string()))?;
    let _ = st.events.send(json!({"kind": "views", "options": true, "actor": u.name}).to_string());
    if batch.is_some() {
        emit(&st, &entity, &[], &u.name, batch);
    }
    Ok(Json(json!({"rows": n, "batch": batch})))
}

#[derive(Deserialize)]
struct OptOrderIn {
    names: Vec<String>,
}

/// New option order (filter value list ↑/↓ / drag); `entity`/`field` is the option source (options_from).
async fn order_options(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, field)): Path<(String, String)>, Json(b): Json<OptOrderIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    st.db.write(|c| write::reorder_options(c, &entity, &field, &b.names)).map_err(|e| bad(&e.to_string()))?;
    // `options` tells other open tabs to redraw (board columns / groups follow the option order)
    let _ = st.events.send(json!({"kind": "views", "options": true, "actor": u.name}).to_string());
    Ok(Json(json!({"ok": true})))
}

async fn trash(State(st): S, axum::Extension(u): axum::Extension<User>, Path(entity): Path<String>, Json(b): Json<BulkIn>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let actor = u.name.clone();
    let ent = entity.clone();
    let batch = st.db.write(|c| write::set_trashed(c, &actor, &ent, &b.ids, !b.restore))?;
    emit(&st, &entity, &b.ids, &u.name, Some(batch));
    related_emit(&st, &entity, &Map::from_iter([("_".to_string(), Value::Null)]));
    Ok(Json(json!({"batch": batch})))
}

#[derive(Deserialize)]
struct UndoIn {
    batch: i64,
}

async fn undo(State(st): S, axum::Extension(u): axum::Extension<User>, Json(b): Json<UndoIn>) -> R<Json<Value>> {
    let actor = u.name.clone();
    let touched = st.db.write(|c| write::undo(c, &actor, b.batch))?;
    let mut by: HashMap<String, Vec<i64>> = HashMap::new();
    for (e, i) in &touched {
        by.entry(e.clone()).or_default().push(*i);
    }
    if by.remove(tower_core::views::VIEWS).is_some() {
        views_changed(&st);
    }
    for (e, ids) in &by {
        emit(&st, e, ids, &u.name, None);
        related_emit(&st, e, &Map::from_iter([("_".to_string(), Value::Null)]));
    }
    Ok(Json(json!({"undone": touched.len()})))
}

#[derive(Deserialize)]
struct TextQ {
    #[serde(default)]
    q: String,
}

// ── wiki (ADR 0014) ─────────────────────────────────────────────────────────

/// The viewer's wiki: registry + module walk, filtered by `permits()` like `/api/meta`.
/// `lang` = `?lang=de|en` (the client sends its `wiki_lang` pref; absent = English).
fn wiki_of(st: &AppState, user: &str, lang: Option<&str>) -> tower_core::wiki::Wiki {
    let lang = tower_core::wiki_i18n::Lang::parse(lang);
    // prose is read per request from <prefix>_DOC (a doc edit shows without a deploy; no docs = facts only);
    // the app hook may add a second, live-read guide directory (e.g. learning guides)
    let mut docs = tower_core::wiki_docs::Docs::load_lang(&tower_core::wiki_docs::default_root(), lang);
    if let Some(dir) = st.hooks.wiki_guides() {
        docs.extend_guides(&dir, lang);
    }
    let w = st.db.read(|c| Ok(tower_core::wiki::Wiki::new(&st.modules, &st.wiki_tools, c, user))).expect("wiki read");
    w.with_docs(docs).with_lang(lang)
}

#[derive(Deserialize)]
struct LangQ {
    lang: Option<String>,
}

async fn wiki_index(State(st): S, axum::Extension(u): axum::Extension<User>, Q(q): Q<LangQ>) -> R<Json<Value>> {
    let w = wiki_of(&st, &u.name, q.lang.as_deref());
    Ok(Json(json!({"categories": tower_core::wiki::categories(w.lang), "lang": w.lang.code(), "entries": w.index()})))
}

#[derive(Deserialize)]
struct WikiQ {
    record: Option<i64>,
    lang: Option<String>,
}

async fn wiki_page(State(st): S, axum::Extension(u): axum::Extension<User>, Path(key): Path<String>, Q(q): Q<WikiQ>) -> R<Json<Value>> {
    let w = wiki_of(&st, &u.name, q.lang.as_deref());
    let p = st.db.read(|c| w.page(Some(c), &key, q.record))?;
    p.map(Json).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("wiki: {key} not found")))
}

/// Nav hover card body (ADR 0020 §3d): `id` = a module id or entity key → `{head, body}` from the module's
/// lead in the docs dir; 404 without a lead (a hover must never be an error path on the client).
async fn wiki_lead(State(st): S, axum::Extension(u): axum::Extension<User>, Path(id): Path<String>, Q(q): Q<LangQ>) -> R<Json<Value>> {
    let w = wiki_of(&st, &u.name, q.lang.as_deref());
    w.lead_of(&id).map(Json).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("lead: {id} has no module lead")))
}

async fn search(State(st): S, axum::Extension(u): axum::Extension<User>, Q(q): Q<TextQ>) -> R<Json<Value>> {
    if q.q.trim().len() < 2 {
        return Ok(Json(json!([])));
    }
    let hits = st.db.read(|c| query::search(c, q.q.trim(), 8))?;
    let hits: Vec<Value> = hits.into_iter().filter(|h| entity_visible(&st, &u.name, h["entity"].as_str().unwrap_or(""))).collect();
    Ok(Json(json!(hits)))
}

async fn candidates(State(st): S, axum::Extension(u): axum::Extension<User>, Path(entity): Path<String>, Q(q): Q<TextQ>) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let e = registry().get(&entity).ok_or_else(|| bad("unknown entity"))?;
    Ok(Json(json!(st.db.read(|c| query::candidates(c, e, q.q.trim(), 30))?)))
}

async fn render_md(Json(b): Json<Value>) -> Json<Value> {
    Json(json!({"html": md::render(b["md"].as_str().unwrap_or(""))}))
}

// ── files ───────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct FileQ {
    w: Option<u32>,
}

async fn file(State(st): S, Path(name): Path<String>, Q(q): Q<FileQ>) -> Response {
    let Some((p, mime)) = st.store.resolve(&name, q.w.unwrap_or(0)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(&p).await {
        Ok(b) => ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=31536000, immutable")], Body::from(b)).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn upload(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, id)): Path<(String, i64)>, mut mp: Multipart) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let e = registry().get(&entity).ok_or_else(|| bad("unknown entity"))?;
    let mut added = Vec::new();
    let mut batches = Vec::new();
    while let Some(field) = mp.next_field().await.map_err(|e| bad(&e.to_string()))? {
        let fname = field.file_name().map(String::from);
        let bytes = field.bytes().await.map_err(|e| bad(&e.to_string()))?;
        if bytes.is_empty() {
            continue;
        }
        let store = st.store.clone();
        let actor = u.name.clone();
        let has_images = e.has_images;
        let db = st.db.clone();
        let ekey = entity.clone();
        let (name, batch) = tokio::task::spawn_blocking(move || -> anyhow::Result<(String, i64)> {
            db.write(|c| {
                let s = store.put(c, &bytes, fname.as_deref(), None)?;
                let name = format!("{}.{}", s.sha, s.ext);
                let tx = c.transaction()?;
                let batch = write::new_batch(&tx, &actor, &format!("upload {ekey} #{id}"))?;
                if has_images {
                    write::add_row_image(&tx, batch, &actor, &ekey, id, s.id, None)?; // undoable
                } else {
                    // no image strip: the documents strip is the row's one image home (ADR 0040); undoable
                    write::add_document(&tx, batch, &actor, &ekey, id, s.id, &clean_name(fname.as_deref(), &s.ext))?;
                }
                tx.commit()?;
                Ok((name, batch))
            })
        })
        .await
        .map_err(|e| anyhow!("{e}"))??;
        added.push(name);
        batches.push(batch);
    }
    emit(&st, &entity, &[id], &u.name, None);
    if st.hooks.upload_related(&entity) {
        related_emit(&st, &entity, &Map::from_iter([("_".to_string(), Value::Null)]));
    }
    Ok(Json(json!({"added": added, "batches": batches})))
}

// ── documents ───────────────────────────────────────────────────────────────
// Files of any type attached to a row ("Dokumente" strip on the detail page). Bytes in `files`, link in `documents`.

fn list_documents(c: &rusqlite::Connection, entity: &str, id: i64) -> anyhow::Result<Vec<Value>> {
    let mut s = c.prepare(
        "SELECT d.id, d.name, f.ext, f.bytes, f.sha256 || '.' || f.ext, f.width IS NOT NULL, d.created_at FROM documents d JOIN files f ON f.id = d.file_id \
         WHERE d.entity = ? AND d.row_id = ? AND d.deleted_at IS NULL ORDER BY d.position, d.id",
    )?;
    let v = s
        .query_map(params![entity, id], |r| {
            let ext = r.get::<_, String>(2)?;
            Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "inline": tower_files::shows_inline(tower_files::mime_for(&ext)), "ext": ext, "bytes": r.get::<_, i64>(3)?,
                "file": r.get::<_, String>(4)?, "thumb": r.get::<_, bool>(5)?, "created": r.get::<_, String>(6)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(v)
}

/// Keep a usable display name: no path parts, no control characters.
fn clean_name(n: Option<&str>, ext: &str) -> String {
    let n: String = n.unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
    let n = n.trim();
    if n.is_empty() { format!("Dokument.{ext}") } else { n.chars().take(200).collect() }
}

async fn doc_upload(State(st): S, axum::Extension(u): axum::Extension<User>, Path((entity, id)): Path<(String, i64)>, mut mp: Multipart) -> R<Json<Value>> {
    gate_entity(&st, &u.name, &entity)?;
    let e = registry().get(&entity).ok_or_else(|| bad("unknown entity"))?;
    let table = e.table;
    let exists = st.db.read(|c| Ok(c.query_row(&format!("SELECT 1 FROM {table} WHERE id = ?"), [id], |_| Ok(())).optional()?.is_some()))?;
    if !exists {
        return Err(ApiError(StatusCode::NOT_FOUND, "not found".into()));
    }
    let mut added = Vec::new();
    let mut batches = Vec::new();
    while let Some(field) = mp.next_field().await.map_err(|e| bad(&e.to_string()))? {
        let fname = field.file_name().map(String::from);
        let bytes = field.bytes().await.map_err(|e| bad(&e.to_string()))?;
        if bytes.is_empty() {
            continue;
        }
        let (store, db, actor, ekey) = (st.store.clone(), st.db.clone(), u.name.clone(), entity.clone());
        let (name, batch) = tokio::task::spawn_blocking(move || -> anyhow::Result<(String, i64)> {
            db.write(|c| {
                let s = store.put_document(c, &bytes, fname.as_deref())?;
                let name = clean_name(fname.as_deref(), &s.ext);
                let tx = c.transaction()?;
                let batch = write::new_batch(&tx, &actor, &format!("document {ekey} #{id}"))?;
                write::add_document(&tx, batch, &actor, &ekey, id, s.id, &name)?;
                tx.commit()?;
                Ok((name, batch))
            })
        })
        .await
        .map_err(|e| anyhow!("{e}"))??;
        added.push(name);
        batches.push(batch);
    }
    emit(&st, &entity, &[id], &u.name, None);
    Ok(Json(json!({"added": added, "batches": batches})))
}

async fn doc_delete(State(st): S, axum::Extension(u): axum::Extension<User>, Path(doc): Path<i64>) -> R<Json<Value>> {
    let (ek0, _) = st.db.read(|c| write::document_owner(c, doc))?;
    gate_entity(&st, &u.name, &ek0)?;
    let (entity, rid, batch) = st.db.write(|c| {
        let tx = c.transaction()?;
        let (entity, rid) = write::document_owner(&tx, doc)?;
        let batch = write::new_batch(&tx, &u.name, &format!("document delete {entity} #{rid}"))?;
        write::trash_document(&tx, batch, &u.name, doc)?;
        tx.commit()?;
        Ok((entity, rid, batch))
    })?;
    emit(&st, &entity, &[rid], &u.name, Some(batch));
    Ok(Json(json!({"ok": true, "batch": batch})))
}

/// `/d/{id}/{name}` — the document under its own file name (the name in the URL is cosmetic: tab title and
/// "save as" name). PDF, images, text, audio/video open inline in the browser; Office files etc. download.
async fn doc_file(State(st): S, Path((doc, _name)): Path<(i64, String)>) -> Response {
    let row = st.db.read(|c| {
        Ok(c.query_row(
            "SELECT d.name, f.sha256, f.ext FROM documents d JOIN files f ON f.id = d.file_id WHERE d.id = ? AND d.deleted_at IS NULL",
            [doc],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
        )
        .optional()?)
    });
    let Ok(Some((name, sha, ext))) = row else { return StatusCode::NOT_FOUND.into_response() };
    let p = st.store.original_path(&sha, &ext);
    let mime = tower_files::mime_for(&ext);
    let inline = tower_files::shows_inline(mime);
    let enc: String = name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    let ascii: String = name.chars().map(|c| if c.is_ascii() && c != '"' && c != '\\' && !c.is_control() { c } else { '_' }).collect();
    let disp = format!("{}; filename=\"{ascii}\"; filename*=UTF-8''{enc}", if inline { "inline" } else { "attachment" });
    match tokio::fs::read(&p).await {
        Ok(b) => (
            [
                (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
                (header::CONTENT_DISPOSITION, HeaderValue::from_str(&disp).unwrap_or(HeaderValue::from_static("inline"))),
                (header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400")),
            ],
            Body::from(b),
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct ImgOp {
    /// "delete" | "first" | "order" (with `order` = all image ids of the row in the new order)
    op: String,
    #[serde(default)]
    order: Vec<i64>,
    /// owner entity of the image (0.10.40); default = the first entity with images (older clients send none)
    #[serde(default)]
    entity: Option<String>,
}

async fn image_op(State(st): S, axum::Extension(u): axum::Extension<User>, Path(img): Path<i64>, Json(b): Json<ImgOp>) -> R<Json<Value>> {
    let ek = b.entity.clone().or_else(|| registry().entities.iter().find(|e| e.image_table.is_some()).map(|e| e.key.to_string())).unwrap_or_default();
    gate_entity(&st, &u.name, &ek)?;
    if tower_core::schema::image_table(&ek).is_none() {
        return Err(bad("entity has no images"));
    }
    let (pid, batch) = st.db.write(|c| {
        let tx = c.transaction()?;
        let pid = write::image_owner(&tx, &ek, img)?;
        let batch = write::new_batch(&tx, &u.name, &format!("image {} {ek} #{pid}", b.op))?;
        // all undoable (`_image_link`): undo re-inserts the row / restores the old order
        match b.op.as_str() {
            "delete" => write::remove_row_image(&tx, batch, &u.name, &ek, img)?,
            "first" => write::row_image_first(&tx, batch, &u.name, &ek, img)?,
            "order" => write::row_image_reorder(&tx, batch, &u.name, &ek, pid, &b.order)?,
            _ => return Err(anyhow!("unknown op")),
        };
        tx.commit()?;
        Ok((pid, batch))
    })?;
    emit(&st, &ek, &[pid], &u.name, Some(batch));
    Ok(Json(json!({"ok": true, "batch": batch})))
}

#[derive(Deserialize)]
struct DocOp {
    /// "order" (with `order` = the row's document ids in the new order); same body as the image op
    op: String,
    #[serde(default)]
    order: Vec<i64>,
}

/// `POST /api/docs/{id}` — reorder the documents of `id`'s row. Undoable (`_doc_link`).
async fn doc_op(State(st): S, axum::Extension(u): axum::Extension<User>, Path(doc): Path<i64>, Json(b): Json<DocOp>) -> R<Json<Value>> {
    let (ek0, _) = st.db.read(|c| write::document_owner(c, doc))?;
    gate_entity(&st, &u.name, &ek0)?;
    let (ek, rid, batch) = st.db.write(|c| {
        let tx = c.transaction()?;
        let (ek, rid) = write::document_owner(&tx, doc)?;
        let batch = write::new_batch(&tx, &u.name, &format!("document {ek} #{rid} {}", b.op))?;
        match b.op.as_str() {
            "order" => write::doc_reorder(&tx, batch, &u.name, doc, &b.order)?,
            _ => return Err(anyhow!("unknown op")),
        };
        tx.commit()?;
        Ok((ek, rid, batch))
    })?;
    emit(&st, &ek, &[rid], &u.name, Some(batch));
    Ok(Json(json!({"ok": true, "batch": batch})))
}

// ── global history (Alt-View page, 0.10.41) ─────────────────────────────────

#[derive(Deserialize)]
struct HistQ {
    before: Option<i64>,
    limit: Option<i64>,
}

/// The whole audit log, newest first, paged by `before` (audit id). Each entry carries the row's current
/// title (registry title expression; trashed rows included) so the page can link to it.
async fn history_list(State(st): S, axum::Extension(u): axum::Extension<User>, Q(q): Q<HistQ>) -> R<Json<Value>> {
    let lim = q.limit.unwrap_or(200).clamp(1, 1000);
    let v = st.db.read(|c| {
        let mut s = c.prepare(
            "SELECT id, ts, actor, entity, row_id, action, field, old, new, batch_id FROM audit_log WHERE id < ? ORDER BY id DESC LIMIT ?",
        )?;
        let mut v = s
            .query_map(params![q.before.unwrap_or(i64::MAX), lim], |r| {
                Ok(json!({"id": r.get::<_, i64>(0)?, "ts": r.get::<_, String>(1)?, "actor": r.get::<_, String>(2)?, "entity": r.get::<_, String>(3)?,
                    "row_id": r.get::<_, i64>(4)?, "action": r.get::<_, String>(5)?, "field": r.get::<_, Option<String>>(6)?,
                    "old": serde_json::from_str::<Value>(&r.get::<_, Option<String>>(7)?.unwrap_or_default()).unwrap_or(Value::Null),
                    "new": serde_json::from_str::<Value>(&r.get::<_, Option<String>>(8)?.unwrap_or_default()).unwrap_or(Value::Null),
                    "batch": r.get::<_, Option<i64>>(9)?}))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut titles: HashMap<(String, i64), Option<String>> = HashMap::new();
        for x in &v {
            let ek = x["entity"].as_str().unwrap_or("").to_string();
            let id = x["row_id"].as_i64().unwrap_or(0);
            if titles.contains_key(&(ek.clone(), id)) {
                continue;
            }
            let t = match registry().get(&ek) {
                Some(e) => c
                    .query_row(&format!("SELECT {} FROM {} t WHERE t.id = ?", e.title_expr("t"), e.table), [id], |r| r.get::<_, Option<String>>(0))
                    .optional()?
                    .flatten(),
                None => None,
            };
            titles.insert((ek, id), t);
        }
        for x in v.iter_mut() {
            let k = (x["entity"].as_str().unwrap_or("").to_string(), x["row_id"].as_i64().unwrap_or(0));
            x["title"] = json!(titles.get(&k).cloned().flatten());
        }
        Ok(v)
    })?;
    let v: Vec<Value> = v.into_iter().filter(|x| entity_visible(&st, &u.name, x["entity"].as_str().unwrap_or(""))).collect();
    Ok(Json(json!(v)))
}

// ── SSE ─────────────────────────────────────────────────────────────────────

async fn events(State(st): S) -> Sse<impl Stream<Item = Result<Event, std::convert::Infallible>>> {
    let rx = BroadcastStream::new(st.events.subscribe());
    let s = rx.filter_map(|m| m.ok().map(|d| Ok(Event::default().data(d))));
    Sse::new(s).keep_alive(KeepAlive::default())
}

// ── router ──────────────────────────────────────────────────────────────────

/// The whole app: the kernel routes + `app_routes` (the app's own, e.g. a domain action or review page), every module
/// nested under `/api/m/<id>`, all behind one auth / CSRF / body-limit / compression / security-header stack.
pub fn router(st: Arc<AppState>, app_routes: Router<Arc<AppState>>) -> Router {
    let t = texts(st.spec, &st.modules);
    let (name, version, touch) = (st.spec.app.name, st.spec.app.version, st.spec.touch_icon);
    let core: Router<Arc<AppState>> = Router::new()
        .route("/health", get(move || async move { Json(json!({"ok": true, "app": name, "version": version})) }))
        .route("/", get(move || async move { Html(t.index) }))
        .route("/login", get(move || async move { Html(t.login) }))
        .route("/app.js", get(|| async { asset(APP_JS, "text/javascript; charset=utf-8") }))
        .route("/i18n.js", get(|| async { asset(I18N_JS, "text/javascript; charset=utf-8") }))
        .route("/keys.js", get(|| async { asset(KEYS_JS, "text/javascript; charset=utf-8") }))
        .route("/tooltip.js", get(|| async { asset(TOOLTIP_JS, "text/javascript; charset=utf-8") }))
        .route("/tooltip.css", get(|| async { asset(TOOLTIP_CSS, "text/css; charset=utf-8") }))
        .route("/app.css", get(move || async move { asset(t.css, "text/css; charset=utf-8") }))
        .route("/manifest.webmanifest", get(move || async move { asset(t.manifest, "application/manifest+json") }))
        .route("/icon.svg", get(move || async move { asset(t.icon, "image/svg+xml") }))
        .route("/views.js", get(|| async { asset(VIEWS_JS, "text/javascript; charset=utf-8") }))
        .route("/chart.js", get(|| async { asset(CHART_JS, "text/javascript; charset=utf-8") }))
        .route("/resolve.js", get(|| async { asset(RESOLVE_JS, "text/javascript; charset=utf-8") }))
        .route("/wiki.js", get(|| async { asset(WIKI_JS, "text/javascript; charset=utf-8") }))
        .route("/quickbar.js", get(|| async { asset(QUICKBAR_JS, "text/javascript; charset=utf-8") }))
        .route("/sw.js", get(move || async move { asset(t.sw, "text/javascript; charset=utf-8") }))
        .route("/q-icons/{name}", get(q_icon))
        .route("/apple-touch-icon.png", get(move || async move { ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "max-age=86400")], touch).into_response() }))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/meta", get(meta))
        .route("/api/query", post(query_rows))
        .route("/api/chart", post(chart_rows))
        .route("/api/views", post(create_view))
        .route("/api/views/order", axum::routing::put(order_views))
        .route("/api/views/{id}", axum::routing::put(update_view).delete(delete_view))
        .route("/api/prefs/{key}", axum::routing::put(put_pref))
        .route("/api/doors/{door}/icon", post(door_icon_set).delete(door_icon_clear))
        .route("/api/doors/{door}/icon/{slot}", post(slot_icon_set).delete(slot_icon_clear))
        .route("/api/rows/{entity}", post(create_row))
        .route("/api/rows/{entity}/{id}", get(get_row).patch(patch_row))
        .route("/api/rows/{entity}/{id}/tip", get(get_tip))
        .route("/api/rel/{entity}/{id}", post(add_rel))
        .route("/api/bulk/{entity}", post(bulk))
        .route("/api/trash/{entity}", post(trash))
        .route("/api/undo", post(undo))
        .route("/api/options/{entity}/{field}/delete", post(delete_option))
        .route("/api/options/{entity}/{field}/order", post(order_options))
        .route("/api/options/{entity}/{field}/edit", post(edit_option))
        .route("/api/search", get(search))
        .route("/api/candidates/{entity}", get(candidates))
        .route("/api/md", post(render_md))
        .route("/api/upload/{entity}/{id}", post(upload))
        .route("/api/images/{id}", post(image_op))
        .route("/api/docs/{entity}/{id}", post(doc_upload))
        .route("/api/docs/{id}", post(doc_op))
        .route("/api/docs/{id}/delete", post(doc_delete))
        .route("/d/{id}/{name}", get(doc_file))
        .route("/api/history", get(history_list))
        .route("/api/events", get(events))
        .route("/f/{name}", get(file))
        .route("/api/insight/{entity}", post(insight))
        .route("/api/wiki/index", get(wiki_index))
        .route("/api/wiki/lead/{id}", get(wiki_lead))
        .route("/api/wiki/{key}", get(wiki_page))
        .route("/modules.js", get(move || async move { asset(t.modules_js, "text/javascript; charset=utf-8") }))
        .merge(app_routes);
    // every module's own routes under /api/m/<id>, behind the same auth / CSRF / limits as the core API
    let mut app: Router = core.with_state(st.clone());
    for m in &st.modules {
        if let Some(r) = m.routes(st.host.clone()) {
            let perm = m.permission();
            let st2 = st.clone();
            let guarded = r.layer(middleware::from_fn(move |req: Request, next: Next| {
                let st2 = st2.clone();
                async move {
                    let Some(u) = req.extensions().get::<User>() else { return next.run(req).await };
                    if st2.db.read(|c| Ok(tower_core::module::permits(c, &u.name, perm))).unwrap_or(true) {
                        next.run(req).await
                    } else {
                        (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response()
                    }
                }
            }));
            app = app.nest(&format!("/api/m/{}", m.id()), guarded);
        }
    }
    app.layer(middleware::from_fn_with_state(st.clone(), auth_mw))
        .layer(DefaultBodyLimit::max(40 * 1024 * 1024))
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(middleware::from_fn(security_headers))
}

async fn security_headers(req: Request, next: Next) -> Response {
    // documents opened in their own tab (/d/…) get no CSP: the browser's built-in PDF viewer must not be restricted
    let doc = req.uri().path().starts_with("/d/");
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    // /d/ may be framed by the app's own document viewer (ADR 0013 §4, <iframe src="/d/…">); everything else never
    h.insert("x-frame-options", HeaderValue::from_static(if doc { "SAMEORIGIN" } else { "DENY" }));
    h.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    if !doc {
        h.insert(
            "content-security-policy",
            HeaderValue::from_static("default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self' ipc: http://ipc.localhost"),
        );
    }
    r
}

// ── default views ───────────────────────────────────────────────────────

/// One default view of the app: (entity, name, type, position, config).
pub type DefaultView = (&'static str, &'static str, &'static str, i64, Value);

/// Create the app's default views once each: a view is (re)created only when neither it exists (same entity +
/// name) nor was it ever created before (`meta defaults:<entity>:<name>` — a user may delete a default for good).
pub fn ensure_default_views(db: &Db, defaults: Vec<DefaultView>) -> anyhow::Result<()> {
    db.write(|c| {
        for (entity, name, vtype, pos, cfg) in defaults {
            let has: bool = c.query_row("SELECT COUNT(*) > 0 FROM views WHERE entity = ? AND name = ? AND notion_view_id IS NULL", params![entity, name], |r| r.get(0))?;
            let any_user: bool = c.query_row("SELECT COUNT(*) > 0 FROM meta WHERE key = ?", [format!("defaults:{entity}:{name}")], |r| r.get(0))?;
            if !has && !any_user {
                c.execute(
                    "INSERT INTO views (entity, name, type, position, config, created_at, updated_at) VALUES (?,?,?,?,?,?,?)",
                    params![entity, name, vtype, pos, cfg.to_string(), now(), now()],
                )?;
                c.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?, ?)", params![format!("defaults:{entity}:{name}"), now()])?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod xray_fields {
    //! `Field.xray` (ADR 0034 §4): a field flagged xray renders only in the Alt-View. Pinned on the bundle (no JS
    //! runner): one helper `XRF` adds `.xr-only`, and every surface that shows a field's label or value calls it.
    use crate::{APP_CSS, APP_JS};

    #[test]
    fn xray_fields_render_with_xr_only_on_every_surface() {
        assert!(APP_JS.contains("const XRF = f => (f && f.xray ? ' xr-only' : '');"));
        for (surface, needle) in [
            ("detail key", "class: `pk ${relRow ? 'relrow' : ''}${XRF(f)}`"),
            ("detail value", "${relRow ? 'relrow' : ''}${XRF(f)}`, 'data-f': f.key"),
            ("table header", "${i < frozenN ? 'frozen' : ''}${XRF(f)}`, draggable"),
            ("table cell", "${wrapCol(f) ? 'w' : ''}${XRF(f)}`"),
            ("gallery card line", "class: 'pv' + ed + (f.kind === 'auto_id' ? ' cpn' : '') + XRF(f)"),
            ("list line", "class: `pvi${f.editable && !V.trash && !V.ro ? ' ed' : ''}${f.kind === 'auto_id' ? ' cpn' : ''}${XRF(f)}`"),
            ("column picker", "class: 'colrow' + XRF(f)"),
        ] {
            assert!(APP_JS.contains(needle), "{surface}: xray field not hidden outside the Alt-View");
        }
        assert!(APP_CSS.contains("body:not(.xray) .xr-only { display: none !important; }"));
    }
}

#[cfg(test)]
mod offline_shell {
    //! ADR 0048: the service worker precaches the whole shell and is reachable before a session exists. A shell asset
    //! missing from the precache would load from the network only — offline the page would boot without it.
    use crate::{INDEX, QUICKBAR_CSS, build_id, is_public, shell_urls, sw_text};

    /// Every same-origin `attr="/…"` value in `text`.
    fn refs<'a>(text: &'a str, attr: &str) -> Vec<&'a str> {
        text.split(attr).skip(1).filter_map(|s| s.split(['"', ')']).next()).filter(|u| u.starts_with('/')).collect()
    }

    #[test]
    fn every_asset_of_the_shell_is_precached() {
        let shell = shell_urls();
        let mut found = 0;
        for u in refs(INDEX, "src=\"").into_iter().chain(refs(INDEX, "href=\"")).chain(refs(QUICKBAR_CSS, "url(")) {
            assert!(shell.iter().any(|s| s == u), "{u} is loaded by the shell but not precached by /sw.js");
            found += 1;
        }
        assert!(found >= 20, "the scan found the shell's assets ({found})");
        assert!(shell.iter().any(|s| s == "/"), "the page itself is precached");
    }

    #[test]
    fn the_worker_is_public_the_data_is_not() {
        assert!(is_public("/sw.js"));
        for p in ["/", "/modules.js", "/api/meta", "/api/query", "/f/x.jpg", "/d/1/x.pdf"] {
            assert!(!is_public(p), "{p} must need a session");
        }
    }

    #[test]
    fn any_changed_shell_byte_is_a_new_build() {
        let a = build_id("app", "1.0.0", &[b"app.js", b"modules one"]);
        assert_eq!(a, build_id("app", "1.0.0", &[b"app.js", b"modules one"]), "stable for the same bytes");
        assert_ne!(a, build_id("app", "1.0.0", &[b"app.js", b"modules two"]), "a module UI change alone");
        assert_ne!(a, build_id("app", "1.0.1", &[b"app.js", b"modules one"]));
        let sw = sw_text(&a);
        assert!(sw.contains(&format!("const BUILD = \"{a}\";")), "BUILD is filled in");
        assert!(sw.contains("\"/modules.js\"") && !sw.contains("{{"), "the precache list is filled in");
    }
}

#[cfg(test)]
mod pipette_exposure {
    //! ADR 0011 (amendment 2026-11-28): **everything the interface names, the pipette grabs.** The kernel renders
    //! three kinds of name outside a row — a grouped view's group label, a board lane, a Select field's filter option
    //! list — and each must carry a row-less `value` payload, so Q copies `@<app>/<db>.<field>:"<value>"`.
    //! The kernel UI is one shipped string per file (no JS test runner here), so the rule is pinned on the bundle
    //! itself: one helper (`qOpt`) that omits `id`, and every one of the three surfaces calling it.
    use crate::{APP_JS, QUICKBAR_JS};

    #[test]
    fn option_helper_emits_a_value_without_a_row() {
        assert!(
            APP_JS.contains("qPay({ k: 'value', e: ek, f: f.key, v: name })"),
            "qOpt is the one place the option payload is built, and it omits `id`"
        );
        // option kinds only — a date bucket or relation id is not a named option
        assert!(APP_JS.contains("const Q_OPTK = new Set(['select', 'status', 'multi'])"), "Q_OPTK is the kind gate");
        assert!(
            APP_JS.contains("Q_OPTK.has(f.kind) && isOptName(ek, f, name)"),
            "qOpt applies BOTH halves of the rule (kind AND a real option name) — no call site can forget one"
        );
        assert!(
            APP_JS.contains("OPTS(ek, f.key).some(o => o.name === name)"),
            "isOptName checks the name against the field's real options"
        );
    }

    #[test]
    fn every_named_surface_stamps() {
        // groupLabel feeds the table group row, the gallery/list `ghead` and the board's lane head bar
        let stamp = APP_JS.matches("qOpt(V.entity, f, key)").count();
        assert!(stamp >= 2, "groupLabel stamps both its chip header and its plain-text header ({stamp})");
        assert!(APP_JS.contains("'data-q': name ? qOpt(ek, f, name) : null"), "the board lane column header stamps");
        assert!(APP_JS.contains("'data-q': qOpt(ek, f, o.name)"), "the filter popover's option rows stamp");
    }

    #[test]
    fn the_id_less_token_prints_and_drops() {
        // quickbar.js: a value token reads `@app/db.field:\"value\"` when the payload has no id, and a drop onto a
        // cell of the same field writes the literal — the source row was never part of either.
        assert!(
            QUICKBAR_JS.contains("${p.id != null ? ':' + p.id : ''}"),
            "token() prints the id-less value form"
        );
        assert!(QUICKBAR_JS.contains("case 'value': return String(p.v)"), "a value token's label is its literal");
    }

    #[test]
    fn module_slots_gate_pages_not_entities() {
        // ADR 0052: entity doors in the quickbar are `kind: module` with an entity key (Cases, Products, …), not a
        // page id — the hidden-module guard must pass entity doors through to ENT (meta.entities) and gate pages only.
        assert!(
            QUICKBAR_JS.contains("if (s.kind === 'module' && !ENT(s.id) && !pageOk(s.id)) return null;"),
            "quickbar resolve() lets entity doors through and refuses only hidden module page slots"
        );
    }

    #[test]
    fn the_hold_guard_is_public_api() {
        // quickbar-contract: a module that re-renders on a timer must be able to ask whether the pipette is holding
        // (a repaint would wipe the stamps off the elements under the cursor). `zw.q.held` is that API — queue.js
        // calls it. Renaming it silently breaks the Queue page's pipette safety.
        assert!(
            QUICKBAR_JS.contains("held: () => S.q"),
            "quickbar.js exports zw.q.held()"
        );
    }
}

#[cfg(test)]
mod grants_tests {
    //! ADR 0052 §5: the entity gate and the meta / nav / search filtering on a synthetic gated module.
    use super::*;
    use tower_core::schema::Entity;
    use std::sync::{Arc, OnceLock};

    struct Gated;
    fn ent() -> &'static [Entity] {
        static E: OnceLock<Vec<Entity>> = OnceLock::new();
        E.get_or_init(|| vec![Entity {
            key: "gatedent", label: "Gated", singular: "Gated", table: "gatedent", title_tpl: "{a}.name", title_field: "name",
            icon: "", fields: vec![tower_core::schema::col("name", "Name", tower_core::schema::Kind::Title)],
            has_images: false, image_table: None, searchable: true, tool_args: &[], tip_fields: &[],
        }])
    }
    impl Module for Gated {
        fn id(&self) -> &'static str { "gated" }
        fn label(&self) -> &'static str { "Gated" }
        fn permission(&self) -> Option<&'static str> { Some("gated") }
        fn entities(&self) -> &'static [Entity] { ent() }
        fn migrations(&self) -> &'static [tower_core::Migration] {
            &[tower_core::Migration { name: "001_gated", sql: "CREATE TABLE gatedent (id INTEGER PRIMARY KEY, version INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, deleted_at TEXT, name TEXT NOT NULL DEFAULT '');" }]
        }
        fn pages(&self) -> &'static [&'static str] { &["gatedpage"] }
    }

    static SPEC: AppSpec = AppSpec {
        app: tower_core::app::App { name: "t", version: "0", env_prefix: "T", db_file: "t.db", doc_home: "", bin: "t", port: 0 },
        cookie: "t", theme_color: "#000", icon_letter: "T", icon_ink: "#fff", touch_icon: &[],
        home: None, nav: &["gatedent"], lang: "en", css: "", layout: Layout::Sidebar, corner: false, corner_off: &[],
    };
    struct NoHooks;
    impl AppHooks for NoHooks {}

    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fn st() -> AppState {
        let mods: Vec<Arc<dyn Module>> = vec![Arc::new(Gated)];
        tower_core::module::init_registry(&mods).unwrap();
        let dir = std::env::temp_dir().join(format!("twg-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(Db::open(&dir.join("t.db")).unwrap());
        db.write(|c| Ok(c.execute("INSERT INTO users (name, pw_hash, created_at, role) VALUES ('philip','','','*'),('artur','','','')", [])?)).unwrap();
        let (tx, _) = broadcast::channel(1);
        AppState {
            db: db.clone(),
            store: Store::new(dir.clone()),
            events: tx.clone(),
            secure_cookie: false,
            modules: mods,
            host: Arc::new(Host { db, data: dir, events: tx }),
            spec: &SPEC,
            hooks: Arc::new(NoHooks),
            wiki_tools: vec![],
        }
    }

    #[test]
    fn hidden_module_entity_is_refused_by_the_gate() {
        let st = st();
        // philip holds `*` → the gated entity passes; artur holds nothing → the door answers 404
        assert!(gate_entity(&st, "philip", "gatedent").is_ok());
        assert!(gate_entity(&st, "artur", "gatedent").is_err());
        assert!(entity_visible(&st, "philip", "gatedent"));
        assert!(!entity_visible(&st, "artur", "gatedent"));
    }

    #[test]
    fn meta_entities_and_nav_drop_the_hidden_module() {
        let st = st();
        // meta.entities: the gated entity is in the registry but only visible to philip
        let vis = |u: &str| registry().entities.iter().filter(|e| entity_visible(&st, u, e.key)).count();
        assert_eq!(vis("philip"), 1);
        assert_eq!(vis("artur"), 0);
        // nav: an entity door and a page door of the hidden module both drop for artur, stay for philip
        assert!(nav_key_visible(&st, "philip", "gatedent"));
        assert!(nav_key_visible(&st, "philip", "gatedpage"));
        assert!(!nav_key_visible(&st, "artur", "gatedent"));
        assert!(!nav_key_visible(&st, "artur", "gatedpage"));
    }
}
