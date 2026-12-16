/* App Wiki (ADR 0014 Parts 1–2, presentation ADR 0045 §6) — an in-app encyclopedia modelled on Factorio's Factoriopedia.
   Loaded after app.js / views.js and uses their globals (h, $, M, S, api, openIn, ENT, MOD, MAC, TAURI, addrOf,
   pageTitle, copyToClipboard, COPY_SVG, toast). No inline JS (CSP). Every fact comes from the server
   (GET /api/wiki/index, GET /api/wiki/{key}[?record=<id>]), which builds it from the registry + module walk.

   The wiki is a utility page (zw.pages.wiki, address #wiki=<key>[&rec=<entity>:<id>]): every opener — 📖 in the main
   header / corner, MOD + middle click (⌘ on the Mac, Strg elsewhere) on any element, right click „Im Wiki erklären“,
   a Strg/⌘+K hit in the group "Wiki", "→ Wiki" in the Alt-View — opens a NEW page window (a tab in a browser).
   Page header: ← · 📖 entry name · its place as crumbs; sub header: search, Depth, EN/DE; page body: category
   tabs + slot grid left, the entry right. Moving between entries pushes history entries, so the page header's ←
   (zw.back) is the wiki's back; it keeps no history of its own.

   The click verb never lands on an empty wiki: wikiTrace(el) (resolve.js) gives the ladder's key, else the page
   around the element (its module, its entity view), else its frame area (main header, sub header, …); the element
   itself rides along as the card on top of the page (selector path, text, area, page, "Copy for prompt"). The card
   travels to the new window through localStorage (&tr=<n>, read once) and then lives in that entry's history.state.
   Every page carries its place in the system (server `place`: layer › repo › crate › module + glossary names).

   wikiRef(el) / wikiTrace(el) — THE resolver from a UI element to an entry key — live in tower-core's ui/resolve.js
   (served as /resolve.js, loaded before this file; global `zwResolve`). */
'use strict';

/* chrome text: English by default, German with the personal pref wiki_lang = "de" (server text comes in ?lang=) */
const WK_DE = {
  'Search': 'Suche', 'Search the wiki': 'Wiki durchsuchen', 'Depth': 'Tiefe',
  'Depth: show architecture details (tables, sources, schemas)': 'Tiefe: Architektur-Details (Tabellen, Quellen, Schemas) zeigen',
  'Key facts': 'Kenndaten', 'hits': 'Treffer',
  'coming': 'folgt', 'Comes with the next stage.': 'Kommt mit der nächsten Ausbaustufe.',
  'Pick an entry on the left — or in {app}, ': 'Links ein Element wählen — oder in {app} auf etwas ', 'on something': '',
  'Everything here is generated from the code: data model, modules, actions, jobs, MCP tools.': 'Alles hier wird aus dem Code erzeugt: Datenmodell, Module, Aktionen, Jobs, MCP-Werkzeuge.',
  'No entry for': 'Kein Eintrag für', 'Opened from ': 'Geöffnet von ', 'To the record': 'Zum Datensatz', 'Version': 'Version', 'Copy': 'Kopieren',
  'Language: English / German (remembered per user)': 'Sprache: Englisch / Deutsch (je Benutzer gemerkt)',
  'Clicked': 'Geklickt', 'Copy for prompt': 'Für Prompt kopieren', 'Copy a reference to this element for a prompt': 'Verweis auf dieses Element für einen Prompt kopieren',
  'Reference copied': 'Verweis kopiert', 'in': 'in', 'page': 'Seite', 'Glossary': 'Glossar', 'Kind': 'Art', 'Element': 'Element',
  'No wiki entry explains this element yet.': 'Noch kein Wiki-Eintrag erklärt dieses Element.',
};
const WT_ = s => (WK.lang === 'de' && WK_DE[s] != null ? WK_DE[s] : s);
const WK = {
  el: null, bar: null, deep: true, lang: 'en', idx: null, cats: [], cat: null, q: '', page: null, seq: 0, shown: null,
};

/* resolver: wikiRef(el) / recOf(s) come from /resolve.js (tower-core, loaded before this file) */
const wikiAddr = (key, rec) => `#wiki=${key}` + (rec ? `&rec=${rec.ek}:${rec.id}` : '');
/** The entity a key belongs to (entity:/field:/rel:), for carrying the record along. */
const keyEntity = key => (/^(?:entity:([a-z_]+)$|(?:field|rel):([a-z_]+)\.)/.exec(key) || []).slice(1).find(Boolean) || null;

/* ── the click verb: MOD + middle click ──────────────────────────────── */
const wikiMod = e => MAC ? e.metaKey : e.ctrlKey;
document.addEventListener('mousedown', e => { if (e.button === 1 && wikiMod(e)) e.preventDefault(); }, true);   // no autoscroll / paste
document.addEventListener('auxclick', e => {
  if (e.button !== 1 || !wikiMod(e)) return;
  e.preventDefault(); e.stopImmediatePropagation();
  wikiExplain(e.target);
}, true);
const wikiHas = k => !!k && !!WK.idx?.some(e => e.key === k);
/** Explain an element (click verb, right-click „Im Wiki erklären“) in a new wiki window: the ladder's entry, else
 *  (resolved there, against its index) the page around it, else its frame area — and the element card on top.
 *  Nothing explains it → the element page (card only). */
function wikiExplain(target) {
  const tr = wikiTrace(target);
  wikiOpen(tr.ref?.key || '', tr.ref?.rec || null, tr);
}
/** Candidate keys of a trace, best first: in the page body or its headers the page (its module or entity) and
 *  then the area; in any other area the area alone. */
function traceKeys(tr) {
  const page = tr.area?.page && tr.page ? tr.page.keys.map(pageModule) : [];
  return [...page, ...(tr.area?.keys || [])];
}
/** `module:<page id>` → the module owning that page: as declared (zw.pages[id].module), else the longest module
 *  id the page id starts with (`mediaqueue` → `media`). */
function pageModule(k) {
  if (!k.startsWith('module:') || wikiHas(k)) return k;
  const id = k.slice(7);
  const m = (WK.idx || []).filter(e => e.key.startsWith('module:') && id.startsWith(e.key.slice(7))).sort((a, b) => b.key.length - a.key.length)[0];
  return m ? m.key : k;
}
/* plain click on a "→ Wiki" link (Alt-View) or a wiki slot outside the window */
document.addEventListener('click', e => {
  if (e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const a = e.target.closest('.xr-wiki[data-wiki]'); if (!a) return;
  e.preventDefault(); e.stopPropagation();
  wikiOpen(a.dataset.wiki, recOf(a.dataset.wikiRec));
}, true);

/* ── data ────────────────────────────────────────────────────────────── */
async function wikiIndex() {
  if (!WK.idx) {
    WK.lang = M.me?.prefs?.wiki_lang === 'de' ? 'de' : 'en';
    const r = await api(`/api/wiki/index?lang=${WK.lang}`);
    WK.idx = r.entries; WK.cats = r.categories;
    // first tab with entries leads (Anleitungen when the app docs have guides, else Daten)
    WK.cat ||= (WK.cats.find(c => WK.idx.some(e => e.category === c.id)) || { id: 'data' }).id;
  }
  return WK.idx;
}
/** Search the index (Strg/⌘+K group "Wiki" and the wiki's own search): names, keys, subgroups. */
async function wikiSearch(q, n = 8) {
  const ql = q.trim().toLowerCase(); if (ql.length < 2) return [];
  const idx = await wikiIndex().catch(() => []);
  const score = e => { const nm = e.name.toLowerCase(), k = e.key.toLowerCase(); return nm === ql ? 0 : nm.startsWith(ql) ? 1 : nm.includes(ql) ? 2 : k.includes(ql) ? 3 : e.subgroup.toLowerCase().includes(ql) ? 4 : 9; };
  return idx.map(e => [score(e), e]).filter(x => x[0] < 9).sort((a, b) => a[0] - b[0]).slice(0, n).map(x => x[1]);
}

/* ── open: a new page window per click ───────────────────────────────── */
const TRACE_KEY = 'zw-wiki-trace:';
/** Open the wiki in a new page window: `key` = an entry (null/'' = the index; '' with a trace = resolve the trace
 *  there), `rec` = the record it was opened from, `trace` = the clicked element (wikiTrace) for the card on top. */
function wikiOpen(key = null, rec = null, trace = null) {
  let addr = wikiAddr(key || '', rec);
  if (trace) {
    const n = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
    try { localStorage.setItem(TRACE_KEY + n, JSON.stringify(trace)); addr += `&tr=${n}`; } catch { /* storage off: no card */ }
  }
  openIn(addr, 'window');
}
/** The card handed over under &tr=<n>: read once, then dropped (with any card older than a minute nobody read). */
function wikiTakeTrace(n) {
  let tr = null;
  try {
    tr = JSON.parse(localStorage.getItem(TRACE_KEY + n) || 'null');
    for (const k of Object.keys(localStorage)) if (k === TRACE_KEY + n || (k.startsWith(TRACE_KEY) && Date.now() - parseInt(k.slice(TRACE_KEY.length), 36) > 60000)) localStorage.removeItem(k);
  } catch { tr = null; }
  return tr;
}

/* ── the page ────────────────────────────────────────────────────────── */
/** zw.pages.wiki.show: sub header (search, Depth, EN/DE) + page body, then the entry of the address. */
function wikiShow() {
  S.review = true; S.page = 'wiki'; S.start = false; S.hist = false; S.doc = null;
  $('#tabs').innerHTML = ''; $('#selbar').classList.remove('on'); $('#gear').hidden = true;
  WK.deep = M.me?.prefs?.wiki_depth ?? true;
  WK.lang = M.me?.prefs?.wiki_lang === 'de' ? 'de' : 'en';
  const q = h('input', { class: 'inp wk-q', placeholder: WT_('Search'), autocomplete: 'off', 'aria-label': WT_('Search the wiki') });
  q.value = WK.q;
  q.addEventListener('input', () => { WK.q = q.value.trim(); wikiGrid(); });
  q.addEventListener('keydown', e => { if (e.key === 'Escape' && q.value) { e.stopPropagation(); q.value = ''; WK.q = ''; wikiGrid(); } });
  WK.bar = {
    q,
    deep: h('button', { class: 'btn sm wk-deep', type: 'button', title: WT_('Depth: show architecture details (tables, sources, schemas)'), onclick: wikiToggleDeep }, WT_('Depth')),
    lang: h('button', { class: 'btn sm wk-lang', type: 'button', title: WT_('Language: English / German (remembered per user)'), onclick: wikiToggleLang }, WK.lang.toUpperCase()),
  };
  $('#bar').replaceChildren(q, WK.bar.deep, WK.bar.lang);
  const main = h('div', { class: 'wk-main' }, h('div', { class: 'wk-left' }, h('div', { class: 'wk-tabs' }), h('div', { class: 'wk-grid' })), h('div', { class: 'wk-page' }));
  main.addEventListener('click', e => {
    if (e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey) return;   // modifier clicks: window via data-href
    const o = e.target.closest('.wk-open[data-open]');
    if (o) { e.preventDefault(); openIn(o.dataset.open, 'window'); return; }   // [[open:]] = Ausprobieren
    const s = e.target.closest('[data-wiki]'); if (!s) return;
    e.preventDefault();
    wikiGo(s.dataset.wiki, recOf(s.dataset.wikiRec) || carryRec(s.dataset.wiki), null, true);
  });
  $('#view').replaceChildren(main);
  WK.el = main; WK.shown = null;
  wikiPaintBar();
  wikiFromHash();
}
/** Moving to another page keeps the open record when it belongs to that page's entity. */
function carryRec(key) { const r = WK.page?.rec; return r && keyEntity(key) === r.ek ? r : null; }
function wikiPaintBar() {
  if (!WK.el) return;
  WK.el.classList.toggle('deep-on', WK.deep);
  WK.bar.deep.classList.toggle('on', WK.deep); WK.bar.deep.setAttribute('aria-pressed', String(WK.deep));
  WK.bar.lang.textContent = WK.lang.toUpperCase();
}
function wikiToggleDeep() {
  WK.deep = !WK.deep; wikiPaintBar();
  ((M.me ||= {}).prefs ||= {}).wiki_depth = WK.deep;
  api('/api/prefs/wiki_depth', { method: 'PUT', body: WK.deep }).catch(() => {});
}
/** EN ⇄ DE: personal pref wiki_lang; re-chrome the page and re-fetch index + current entry in the new language. */
function wikiToggleLang() {
  ((M.me ||= {}).prefs ||= {}).wiki_lang = WK.lang === 'de' ? 'en' : 'de';
  api('/api/prefs/wiki_lang', { method: 'PUT', body: M.me.prefs.wiki_lang }).catch(() => {});
  WK.idx = null;
  wikiShow();
}
/** Render the entry the address names (boot, ←/→, a crumb): #wiki=<key>[&rec=<ek>:<id>][&tr=<n>]; the card of an
 *  entry rides in its history.state.wtr. A key-less address with a card = the click verb found nothing on the
 *  ladder: the page around the element, else its area, else the element page. */
async function wikiFromHash() {
  if (!WK.el || S.page !== 'wiki' || !S.review || location.hash === WK.shown) return;
  const p = new URLSearchParams(location.hash.slice(1));
  if (!p.has('wiki')) return;
  if (p.has('tr')) history.replaceState({ ...(history.state || {}), wtr: wikiTakeTrace(p.get('tr')) }, '', location.hash.replace(/&tr=[^&]*/, ''));
  WK.shown = location.hash;
  const rec = recOf(p.get('rec')), trace = history.state?.wtr || null;
  let key = p.get('wiki') || '';
  await wikiIndex().catch(e => toast('Wiki: ' + e.message, 'warn'));
  if (!key && trace) {
    key = traceKeys(trace).find(wikiHas) || '';
    if (key) { history.replaceState(history.state, '', wikiAddr(key)); WK.shown = location.hash; }
  }
  if (key || trace) { await wikiGo(key, key ? rec : null, trace); return; }
  WK.seq++; WK.page = null;
  pageTitle('wiki', 'Wiki');
  wikiTabs(); wikiGrid(); wikiEmpty();
}
/** Show an entry; `push` = a click inside the page: a new history entry (the page header's ← steps back to here). */
async function wikiGo(key, rec = null, trace = null, push = false) {
  if (push && location.hash !== wikiAddr(key, rec)) { history.pushState(null, '', wikiAddr(key, rec)); WK.shown = location.hash; }
  const seq = ++WK.seq;
  if (!key) {   // nothing explains the element: its card is the page
    WK.page = { key: '', name: trace.el.text || trace.el.tag, icon: '⌖', kinds: [WT_('Element')], sections: [], none: true };
    pageTitle('wiki', WK.page.name);
    wikiTabs(); wikiGrid(); wikiPage(WK.page, trace);
    return;
  }
  const withRec = rec && keyEntity(key) === rec.ek;
  let p;
  try { p = await api(`/api/wiki/${encodeURIComponent(key)}?lang=${WK.lang}${withRec ? `&record=${rec.id}` : ''}`); }
  catch (e) { if (seq === WK.seq) { WK.page = null; pageTitle('wiki', key); wikiMissing(key, e); } return; }
  if (seq !== WK.seq) return;
  p.rec = withRec && p.record ? rec : null;
  WK.page = p;
  if (p.category && !WK.q) WK.cat = p.category;
  pageTitle('wiki', p.name);
  wikiTabs(); wikiGrid(); wikiPage(p, trace);
}
/** The entry's place (layer › repo › crate › module) as the page header's crumbs: a wiki link where it has a page. */
const wikiCrumbs = () => (WK.page?.place?.crumbs || []).map(c => ({ t: c.name, key: wikiDoor(c.ref) || undefined, href: wikiHas(c.ref) ? wikiAddr(c.ref) : null }));

/* ── left: category tabs + slot grid (one row per subgroup) ──────────── */
function wikiTabs() {
  const t = $('.wk-tabs', WK.el); t.replaceChildren();
  for (const c of WK.cats) {
    const n = (WK.idx || []).filter(e => e.category === c.id).length;
    t.append(h('button', { class: `wk-tab ${c.id === WK.cat && !WK.q ? 'on' : ''}`, type: 'button', disabled: !n, title: n ? `${c.label} (${n})` : `${c.label} — ${WT_('coming')}`, onclick: () => { WK.cat = c.id; WK.q = ''; WK.bar.q.value = ''; wikiTabs(); wikiGrid(); } }, c.label));
  }
}
function wikiGrid() {
  const g = $('.wk-grid', WK.el); g.replaceChildren();
  const list = WK.q ? null : (WK.idx || []).filter(e => e.category === WK.cat);
  if (WK.q) {
    const ql = WK.q.toLowerCase();
    const hits = (WK.idx || []).filter(e => e.name.toLowerCase().includes(ql) || e.key.toLowerCase().includes(ql));
    g.append(wikiRow(`${hits.length} ${WT_('hits')}`, hits.slice(0, 120)));
    $$('.wk-tab', WK.el).forEach(b => b.classList.remove('on'));
    return;
  }
  if (WK.cat === 'guides') {   // Anleitungen: grouped lists (frontmatter group), read top to bottom (ADR 0014 §3a)
    const groups = new Map();
    for (const e of list) { if (!groups.has(e.subgroup)) groups.set(e.subgroup, []); groups.get(e.subgroup).push(e); }
    for (const [sg, es] of groups) g.append(h('div', { class: 'wk-row' }, h('div', { class: 'wk-sg' }, sg),
      h('ol', { class: 'wk-guides' }, es.map(e => h('li', {}, h('button', { class: `wk-slot wk-guide ${WK.page?.key === e.key ? 'on' : ''}`, type: 'button', 'data-wiki': e.key, 'data-href': wikiAddr(e.key), 'data-title': `Wiki: ${e.name}`, title: e.key }, h('span', { class: 'wk-nm' }, e.name)))))));
    if (!list.length) g.append(h('div', { class: 'muted pad' }, WT_('Comes with the next stage.')));
    return;
  }
  const groups = new Map();
  for (const e of list) { if (!groups.has(e.subgroup)) groups.set(e.subgroup, []); groups.get(e.subgroup).push(e); }
  for (const [sg, es] of groups) g.append(wikiRow(sg, es));
  if (!list.length) g.append(h('div', { class: 'muted pad' }, WT_('Comes with the next stage.')));
}
/** The icon of a wiki entry: an entity's or module's entry wears that door's icon (app.js icoEl — the header bar's
 *  image when it has one, else the entry's own glyph); any other entry its own glyph. */
const wkIc = (ref, icon, cls) => { const k = wikiDoor(ref); return k ? icoEl(k, icon || undefined, cls) : h('span', { class: cls }, icon || ''); };
function wikiRow(label, es) {
  return h('div', { class: 'wk-row' }, h('div', { class: 'wk-sg' }, label),
    h('div', { class: 'wk-slots' }, es.map(e => h('button', { class: `wk-slot ${WK.page?.key === e.key ? 'on' : ''}`, type: 'button', 'data-wiki': e.key, 'data-href': wikiAddr(e.key), 'data-title': `Wiki: ${e.name}`, title: `${e.name}\n${e.key}` },
      wkIc(e.key, e.icon, 'wk-ic'), h('span', { class: 'wk-nm' }, e.name)))));
}

/* ── right: the page ─────────────────────────────────────────────────── */
function wikiEmpty() {
  $('.wk-page', WK.el).replaceChildren(h('div', { class: 'wk-empty' },
    icoEl('wiki', undefined, 'wk-big'), h('div', {}, WT_('Pick an entry on the left — or in {app}, ').replace('{app}', M?.app?.name || ''), h('b', {}, `${MOD}+${WK.lang === 'de' ? 'Mittelklick' : 'middle click'}`), WK.lang === 'de' ? '.' : ' on something.'),
    h('div', { class: 'muted' }, WT_('Everything here is generated from the code: data model, modules, actions, jobs, MCP tools.'))));
}
function wikiMissing(key, e) {
  $('.wk-page', WK.el).replaceChildren(h('div', { class: 'wk-empty' }, h('div', {}, `${WT_('No entry for')} ${key}`), h('div', { class: 'muted' }, String(e?.message || ''))));
}
function wikiSlot(it) {
  return h('div', { class: `wk-it slot ${it.deep ? 'deep' : ''}`, 'data-wiki': it.ref, 'data-href': wikiAddr(it.ref, carryRec(it.ref)), 'data-title': `Wiki: ${it.name}`, title: it.ref },
    wkIc(it.ref, it.icon || '•', 'wk-ic'), h('span', { class: 'wk-nm' }, it.name), it.note ? h('span', { class: 'wk-note' }, it.note) : null,
    it.value != null ? h('span', { class: 'wk-val', title: it.value }, it.value) : null);
}
function wikiItem(it) {
  if (it.ref) return wikiSlot(it);
  // prose (Hintergrund / Anleitung): HTML sanitised on the server (tower_core::wiki_docs::render — no raw HTML, no scripts)
  if (it.html != null) return h('div', { class: 'wk-it prose' }, h('div', { class: 'wk-prose', html: it.html }), it.name ? h('div', { class: 'wk-src deep mono' }, it.name) : null);
  if (it.code != null) {
    return h('div', { class: `wk-it code ${it.deep ? 'deep' : ''}` }, h('div', { class: 'wk-nm' }, it.name),
      h('div', { class: 'wk-code' }, h('pre', {}, it.code), h('button', { class: 'pcopy', type: 'button', title: WT_('Copy'), html: COPY_SVG, onclick: () => copyToClipboard(it.code) })));
  }
  return h('div', { class: `wk-it line ${it.deep ? 'deep' : ''}` }, h('span', { class: 'wk-nm' }, it.name), it.note ? h('span', { class: 'wk-note' }, it.note) : null);
}
/** A wiki link inside the page (a crumb, a glossary name, a card link): plain text when no such page exists. */
function wikiLink(k, label, cls = '', title = '') {
  if (!k || (WK.idx && !wikiHas(k))) return h('span', { class: cls, title: title || null }, label);
  return h('a', { class: `wk-ln ${cls}`, 'data-wiki': k, 'data-href': wikiAddr(k), href: wikiAddr(k), title: title || k }, label);
}
/** The card of the clicked element (wikiTrace): its own selector step + text, the full selector path, the area
 *  and page it sits in (as wiki links when they have a page) and "Copy for prompt". */
function wikiCard(tr, p) {
  const sel = tr.el.sel, last = sel.split(' > ').pop();
  const areaKey = (tr.area?.keys || []).find(wikiHas), pageKey = (tr.page?.keys || []).map(pageModule).find(wikiHas);
  const where = nn([
    tr.area ? wikiLink(areaKey, tr.area.name, 'wk-el-a', tr.area.sel) : null,
    tr.page && tr.area?.page ? h('span', { class: 'muted' }, ` · ${WT_('page')} `) : null,
    tr.page && tr.area?.page ? wikiLink(pageKey, tr.page.name, 'wk-el-a', tr.page.hash) : null,
  ]);
  return h('div', { class: 'wk-el' },
    h('div', { class: 'wk-el-h' }, h('span', { class: 'wk-el-t' }, WT_('Clicked')), h('code', { class: 'wk-el-s' }, last),
      tr.el.text ? h('span', { class: 'wk-el-x' }, `“${tr.el.text}”`) : null,
      h('button', { class: 'btn sm wk-el-copy', type: 'button', title: WT_('Copy a reference to this element for a prompt'), onclick: () => copyToClipboard(traceText(tr, p), WT_('Reference copied')) }, WT_('Copy for prompt'))),
    sel !== last ? h('div', { class: 'wk-el-p mono' }, sel) : null,
    where.length ? h('div', { class: 'wk-el-w' }, h('span', { class: 'muted' }, `${WT_('in')} `), ...where) : null,
    p.none ? h('div', { class: 'wk-el-w muted' }, WT_('No wiki entry explains this element yet.')) : null);
}
/** The element as plain text to paste into a prompt: app + address, selector + text, extra data-*, area/page,
 *  and the wiki entry it resolved to with its place in the system. */
function traceText(tr, p) {
  const L = [`${M.app?.name || ''} ${M.app_version || ''} · ${tr.page?.hash || location.hash || '#'}`.trim()];
  L.push(`element: ${tr.el.sel}${tr.el.text ? ` "${tr.el.text}"` : ''}`);
  const extra = Object.entries(tr.el.data).filter(([k, v]) => !tr.el.sel.includes(`[${k}="${v}"]`)).map(([k, v]) => `${k}="${v}"`);
  if (extra.length) L.push(`attributes: ${extra.join(' ')}`);
  const w = nn([tr.area && `${tr.area.name} (${tr.area.sel})`, tr.page && tr.area?.page && `page ${tr.page.name}`]);
  if (w.length) L.push(`area: ${w.join(' · ')}`);
  if (p?.key) L.push(`wiki: ${p.key} (${p.name})${p.place ? ` — ${p.place.crumbs.map(c => c.name).join(' › ')}` : ''}`);
  return L.join('\n');
}
/** How the entry's layer relates to the rest and what the glossary calls this thing (and its kind); the place
 *  itself (layer › repo › crate › module) is the page header's crumbs (wikiCrumbs). */
function wikiPlace(pl) {
  if (!pl.note && !pl.terms?.length) return null;
  return h('div', { class: `wk-place layer-${pl.layer}` },
    pl.note ? h('div', { class: 'wk-pnote' }, pl.note) : null,
    ...(pl.terms || []).map(t => h('div', { class: 'wk-term' }, h('span', { class: 'wk-tl' }, WT_(t.kind ? 'Kind' : 'Glossary')), wikiLink(t.ref, t.name, 'wk-tn'), t.note ? h('span', { class: 'wk-tx' }, ` — ${t.note}`) : null)));
}
function wikiPage(p, trace = null) {
  const box = $('.wk-page', WK.el);
  const rec = p.record;
  box.replaceChildren(...nn([   // replaceChildren (unlike h) would print a null as text
    trace ? wikiCard(trace, p) : null,
    h('div', { class: 'wk-head', 'data-q': p.none ? null : qPay(wikiPay(p.key, p.name)) }, wkIc(p.key, p.icon, 'wk-hic'), h('div', {},
      h('div', { class: 'wk-name' }, p.name, h('span', { class: 'wk-kinds' }, ` (${(p.kinds || []).join('/')})`)),
      h('div', { class: 'wk-key mono' }, p.none ? trace.el.tag : p.key))),
    p.place ? wikiPlace(p.place) : null,
    rec ? h('div', { class: 'wk-rec' }, WT_('Opened from '), h('span', { class: 'chip', 'data-href': addrOf(rec.entity, rec.id), 'data-title': rec.title || '', title: WT_('To the record'), onclick: () => openIn(addrOf(rec.entity, rec.id), 'window') }, ENT(rec.entity) ? icoEl(rec.entity, undefined, 'dico') : null, rec.title || '#' + rec.id), h('span', { class: 'muted' }, ` · id ${rec.id} · ${WT_('Version')} ${rec.version}`)) : null,
    p.stats?.length ? h('div', { class: 'wk-stats' }, h('div', { class: 'wk-sh' }, WT_('Key facts')), h('dl', {}, p.stats.flatMap(s => [h('dt', { class: s.deep ? 'deep' : '' }, s.label), h('dd', { class: s.deep ? 'deep mono' : '' }, String(s.value))]))) : null,
    ...(p.sections || []).map(s => h('section', { class: `wk-sec wk-${s.id} ${s.items.every(i => i.deep) ? 'deep' : ''}` }, h('h3', {}, s.title), h('div', { class: 'wk-items' }, s.items.map(wikiItem))))]));
  box.scrollTop = 0;
  $$('.wk-slot', WK.el).forEach(b => b.classList.toggle('on', b.dataset.wiki === p.key));
  $('.wk-slot.on', WK.el)?.scrollIntoView({ block: 'nearest' });
}

/* ── address: ←/→ and crumbs move between entries inside the window ──── */
addEventListener('hashchange', wikiFromHash);
addEventListener('popstate', wikiFromHash);

zw.pages.wiki = { title: 'Wiki', show: wikiShow, addr: () => WK.shown || '#wiki=', crumbs: wikiCrumbs, search: false };   // ⌘O lists entries in its group „Wiki“
zw.wiki = { open: wikiOpen, explain: wikiExplain, ref: wikiRef, trace: wikiTrace, search: wikiSearch, addr: wikiAddr, state: WK };
