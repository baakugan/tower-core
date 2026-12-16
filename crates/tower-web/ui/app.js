/* tower-web UI frame (ADR 0016 shell split; was the first app's server ui/) — no framework. Server does filter/sort/group/aggregate; this file renders,
   virtualises the table and edits. CSP: script-src 'self' (no inline handlers). */
'use strict';
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const nn = a => a.flat().filter(x => x != null && x !== false);
const h = (tag, attrs = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === 'class') e.className = v;
    else if (k === 'style') e.style.cssText = v;
    else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k === 'html') e.innerHTML = v;
    // tip prop (ADR 0020): the tooltip spec lives on the element — never a tip="[object Object]" attribute
    else if (k === 'tip') { if (v) e.__tip = v; continue; }
    else e.setAttribute(k, v === true ? '' : v);
  }
  for (const k of kids.flat()) if (k != null && k !== false) e.append(k.nodeType ? k : document.createTextNode(String(k)));
  return e;
};
const esc = s => String(s ?? '').replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

/* ── theme ───────────────────────────────────────────────────────────── */
const theme = localStorage.getItem('zw-theme') || 'dark';
document.documentElement.dataset.theme = theme;
/* Schriftgröße (per device, like the theme): 'l' = 14px base (the original), 'm' = 13px, 's' = 12px.
   Only html[data-fs] changes; every font size is rem off --fs-base in app.css. */
const FS = { l: t('size.large'), m: t('size.medium'), s: t('size.small') };
function setFontSize(k) {
  if (!FS[k]) k = 'l';
  if (k === 'l') delete document.documentElement.dataset.fs; else document.documentElement.dataset.fs = k;
  localStorage.setItem('zw-fs', k);
  document.querySelectorAll('.fsz [data-fs]').forEach(b => b.classList.toggle('on', b.dataset.fs === k));
}
setFontSize(localStorage.getItem('zw-fs') || 'l');

/* Page dispatch (login form vs. app boot) sits at the END of this file: boot()
   touches `let M`/`const S`, and Firefox throws a TDZ ReferenceError if it runs
   before those declarations are evaluated. */
const PAGE = document.currentScript?.dataset.page;

/* ── state ───────────────────────────────────────────────────────────── */
let M = null;             // meta: entities, options, views, csrf
let S = {
  entity: null,              // home page: the app's home entity (/api/meta.app.home; a #e= hash overrides)
  viewId: null, cfg: null, hsort: null, data: null, sel: new Set(), search: '', trash: false,
  collapsed: new Set(), undo: [], detail: null, review: false,
  hist: false,               // History page (Alt-View only, 0.10.41) — shown with review = true
  start: false,              // Start page (ADR 0010) — shown with review = true too: "no data view is open"
  doc: null,                 // document viewer #doc= (ADR 0013) — {id, of, name}; shown with review = true
};
const ENT = k => M.entities.find(e => e.key === k);
/* Window kind (ADR 0029): S.win = null in the base window (the app chrome is always there); in a utility window
   (opened via openIn(…,'window')) S.win = { kind: 'page' | 'record' | 'form', shown, key }. 'record' is the detail
   window (the detail IS the window); 'page' shows #top/#bar/#view of one page or entity (the wiki too, ADR 0045), no
   nav; 'form' (ADR 0033) shows only one module form (zw.form) and never navigates. */
const detailWin = () => !!S.win && S.win.kind !== 'page';

/* ── modules (ADR 0006) ─────────────────────────────────────────────────
   Each module crate ships ui/<id>.js, served in /modules.js after this file. It calls
   zw.registerModule({id, actions: {<action id>: ctx => …}, render?: {<action id>: ctx => element},
   tip?: el => spec | Promise<spec>}). The tip hook (ADR 0020 §3) is passed through as stored: tooltip.js asks
   each module in registration order; the first non-null answer renders.
   The buttons are DATA: M.actions (row actions declared in Rust), rendered by actionButtons(). */
const zw = window.zw ||= {};   // keys.js created this object early and hung `keys` on it (ADR 0020 §7): reuse it, never replace it
Object.assign(zw, {
  modules: {},
  registerModule(m) { this.modules[m.id] = m; },
  /** Background work indicator (0.10.13): `busy(key, label, {since, open})` shows the crunching gears behind the
   *  version number for as long as any key is busy; `open(anchor)` reopens the job's report from the gear list. */
  busy(key, label, o = {}) { BUSY.set(key, { label, since: o.since ? Date.parse(o.since) || Date.now() : Date.now(), open: o.open }); paintBusy(); },
  idle(key) { if (BUSY.delete(key)) paintBusy(); },
  /** Mark cells/properties as freshly filled: `flash(ek, [[id, [fieldKeys…]], …])` → violet glow for ~3 s. */
  flash(ek, list) { const until = Date.now() + 3000; for (const [id, fs] of list) for (const f of fs || []) FLASH.set(`${ek}:${id}:${f}`, until); flashNow(ek, list); },
  /** Extra pages of the app (ADR 0016 shell split): `pages[id] = {title, icon, show}` → address '#<id>', like Start / History.
   *  Optional: `addr()` = the page's full own address when it carries parameters ('#<id>&k=v', the base a record opens on),
   *  `ownsEsc` = the page handles Esc itself (a page utility window then does not close on Esc, ADR 0029),
   *  `crumbs()` = the page's crumbs after its header (ADR 0015), [{t, href, key?}] outermost first — e.g. the page it
   *  was opened from; a click opens href here. */
  pages: {},
  /** Schema entity by key (the /api/meta payload; null before it loaded) — tooltip.js reads `tip_fields` from it. */
  entity(k) { return M?.entities?.find(e => e.key === k) || null; },
  /** Plain-text form of a field value as the record page reads it (date, number, relation titles, …). */
  plainValue(f, v) { return copyText(f, v); },
});
/* ── back (ADR 0045): ONE core for every user back/forward — keys, mouse buttons 4/5, the page header's ← ───────
   One history per window; no component keeps a back stack of its own. The in-app depth rides in history.state.zb
   (WebKitGTK / WKWebView expose no navigation.canGoBack): boot → 0 when absent, every pushState → previous + 1,
   every replaceState keeps it, an entry made by location.hash / an anchor (no zb) gets previous + 1 on popstate /
   hashchange (location.replace: zbKeep → the same depth). Every change repaints the .zb buttons and fires `zw:back`.
   Internal history bookkeeping (a module dropping a duplicate entry) is no user back and may call history.back().
   Mouse back/forward (buttons 4/5): a browser navigates itself; WKWebView hands them to no page script, so the Mac
   desktop shells catch them natively and call zw.back() / zw.back.forward() (`mac_mouse_nav`). */
let zbCur = 0, zbKeep = false;
const zbPush = history.pushState.bind(history), zbReplace = history.replaceState.bind(history);
if (history.state?.zb == null) zbReplace({ ...(history.state || {}), zb: 0 }, '');
zbCur = history.state.zb;
function zbSet(n) { if (n === zbCur) return; zbCur = n; zbPaint(); dispatchEvent(new Event('zw:back')); }
history.pushState = (s, title, url) => { zbPush({ ...(s || {}), zb: zbCur + 1 }, title, url); zbSet(zbCur + 1); };
history.replaceState = (s, title, url) => zbReplace({ ...(s || {}), zb: zbCur }, title, url);
function zbSync() {
  const z = history.state?.zb;
  if (z != null) { zbSet(z); return; }
  const n = zbKeep ? zbCur : zbCur + 1; zbKeep = false;
  zbReplace({ ...(history.state || {}), zb: n }, '');
  zbSet(n);
}
addEventListener('popstate', zbSync);   // registered before every other popstate/hashchange listener: they read the new depth
addEventListener('hashchange', zbSync);
/** One ← button: disabled and invisible (slot kept, CSS .zb.off) while there is nothing to go back to. */
function zbPaint1(b) {
  const off = zbCur <= 0, label = t('nav.back');
  b.disabled = off; b.classList.toggle('off', off); b.setAttribute('aria-label', label);
  b.__tip = { kind: 'action', head: label, kbd: MAC ? 'nav.back_mac' : 'nav.back' }; b.dataset.tip = label;   // kbd = binding id → zw.keys renders it
  return b;
}
function zbPaint() { $$('.zb').forEach(zbPaint1); }
/** `zw.back()` steps back when that stays in the app, `.forward()` steps forward, `.can()` = a back step stays in
 *  the app, `.button()` = the ← control (the page header #top has one; a record shown as a page puts one first in .dh). */
zw.back = Object.assign(() => { if (zbCur > 0) history.back(); }, {
  forward: () => history.forward(),
  can: () => zbCur > 0,
  button: () => zbPaint1(h('button', { class: 'btn zb', type: 'button', onclick: () => zw.back() }, '←')),
});
/** App hooks of the module scripts (ADR 0016 shell split): a registered module may add `side()` (sidebar entries
 *  before History), `foot()` (sidebar footer lines), `detailButtons(ek, d, id)` (record header buttons),
 *  `detailTop(ek, d, id)` (boxes under the record title), `metaRefresh(meta)` (another user changed data),
 *  `commands()` (tools for the ⌘O switcher: `[{id, title, icon?, sub?, keywords?, run}]`; module pages in `zw.pages` are
 *  listed there on their own — `keywords` adds match words, `search: false` hides one), `settings()` (sections of the
 *  settings hub: `[{id, title, rank?, build()}]`, see settingsOpen), `icons()` (icon slots: `[{door, slot, label,
 *  glyph?}]`, see paintIcons).
 *  Results in registration order (/modules.js: the app's domain module first); null entries are skipped. */
const zwHook = (name, ...a) => Object.values(zw.modules).flatMap(m => typeof m[name] === 'function' ? [m[name](...a)].flat() : []).filter(x => x != null && x !== false);
/** Corner panel (ADR 0030) — fixed top-right, base window only, desktop only, on when /api/meta.app.corner
 *  (`zw.corner.on()` = shown right now). Two module hooks:
 *  `cornerGauges()` → elements built with `zw.corner.gauge({id, label, title})`, and `cornerTools()` →
 *  `[{id, order, icon | key, title, onClick(anchorEl), onHover?(anchorEl), badge?, attrs?}]` (`badge` = a
 *  `zw.corner.badge()` handle; `key` = the door the tool opens — the tool wears that door's icon through icoEl
 *  instead of its own `icon`). `onHover` = a popover the tool opens when the pointer enters its button (the module
 *  builds it, e.g. via `pop()`); the kernel closes it after a short grace once the pointer leaves both the button
 *  and that popover, so the pointer can travel into it. `onClick` still fires on click.
 *  A module builds its handles ONCE, keeps them and calls `set()` from its own poll; the kernel only places them. */
zw.corner = {
  /** One status bar (label left, value, thin bar on the right). `set({value, max, text, tint, tip})`: value/max → fill
   *  width; text = the value left of the bar (default the rounded %; '?' without a value); tint = '' | ok | warn | bad | off. */
  gauge({ id, label, title } = {}) {
    const fill = h('i'), val = h('span', { class: 'cgv' }, '—');
    const el = h('div', { class: 'cgg', 'data-gauge': id, title: title || null }, h('span', { class: 'cgl' }, label ?? ''), val, h('span', { class: 'cgb' }, fill));
    return { el, set({ value, max = 100, text, tint, tip } = {}) {
      const p = value == null || !max ? 0 : Math.max(0, Math.min(100, value / max * 100));
      fill.style.width = p + '%';
      val.textContent = text ?? (value == null ? '?' : `${Math.round(p)}%`);
      el.dataset.tint = tint || ''; if (tip != null) el.title = tip;
    } };
  },
  /** Count badge on a corner tool button: `set({n, text, tint})` — hidden while empty / 0. */
  badge() {
    const el = h('span', { class: 'cbadge', hidden: true });
    return { el, set({ n, text, tint } = {}) { const s = text ?? (n ? String(n) : ''); el.textContent = s; el.hidden = !s; el.dataset.tint = tint || ''; } };
  },
};
/** App data the domain module fills (its script runs before the first render): "+ Neu" labels per entity, the
 *  linked lists of a record page, entities WITHOUT a documents strip (every record page has one unless its entity
 *  is in NO_DOCS — e.g. tiny line items), the human user names (history tint). DOC_ENTITIES is the retired opt-in
 *  list (kernel ≤ 0.8.18); it stays declared so older module scripts that push into it keep loading, and is ignored. */
const NEW_LABEL = {};
const LINKED = {};
const DOC_ENTITIES = [];
const NO_DOCS = [];
const HUMANS = [];
const BUSY = new Map(), FLASH = new Map();
function flashed(ek, id, f) { const t = FLASH.get(`${ek}:${id}:${f}`); if (t == null) return false; if (t > Date.now()) return true; FLASH.delete(`${ek}:${id}:${f}`); return false; }
function flashNow(ek, list) {
  for (const [id, fs] of list) for (const f of fs || []) {
    document.querySelectorAll(`#view .tbl .r[data-id="${id}"] .c[data-f="${f}"]`).forEach(c => { c.classList.remove('zw-flash'); void c.offsetWidth; c.classList.add('zw-flash'); });
    if (S.detail?.entity === ek && S.detail.id === id) document.querySelectorAll(`#detail .pv[data-f="${f}"]`).forEach(c => { c.classList.remove('zw-flash'); void c.offsetWidth; c.classList.add('zw-flash'); });
  }
}
function gearPath(n, ro, ri, hole) {
  const p = [];
  for (let i = 0; i < n; i++) { const a = i * 2 * Math.PI / n, s = Math.PI / n; [[a - s * .55, ri], [a - s * .32, ro], [a + s * .32, ro], [a + s * .55, ri]].forEach(([t, r]) => p.push(`${(r * Math.cos(t)).toFixed(2)},${(r * Math.sin(t)).toFixed(2)}`)); }
  return `M${p.join('L')}Z M${hole},0 A${hole},${hole} 0 1 0 ${-hole},0 A${hole},${hole} 0 1 0 ${hole},0Z`;
}
const GEARS_SVG = `<svg viewBox="0 0 26 18" width="26" height="18" aria-hidden="true"><g transform="translate(8 10)"><path class="g1" fill-rule="evenodd" d="${gearPath(8, 7, 5.3, 2.1)}"/></g><g transform="translate(18.2 5.6)"><path class="g2" fill-rule="evenodd" d="${gearPath(6, 4.9, 3.5, 1.5)}"/></g></svg>`;
function busyText() {
  const ago = ts => { const m = Math.round((Date.now() - ts) / 60000); return m < 1 ? t('time.just_started') : t('time.since_min', { n: m }); };
  return [...BUSY.values()].map(b => `${b.label} · ${ago(b.since)}`);
}
function paintBusy() {
  const brand = $('#side .brand'); if (!brand) return;
  brand.querySelector('.zw-gears')?.remove();
  if (!BUSY.size) return;
  const g = h('span', { class: 'zw-gears', html: GEARS_SVG, role: 'button', tabindex: '0', 'aria-label': t('busy.title') });
  g.addEventListener('mouseenter', () => { g.title = t('busy.running', { lines: busyText().join('\n') }); });
  g.addEventListener('click', e => {
    e.stopPropagation();
    pop(g, p => {
      p.append(h('div', { class: 'h' }, t('busy.pill')));
      const txt = busyText();
      [...BUSY.values()].forEach((b, i) => p.append(h('div', { class: `colrow ${b.open ? 'vlink' : ''}`, title: b.open ? t('busy.open_report') : '', onclick: () => { if (b.open) { closePop(); b.open(g); } } }, txt[i])));
    });
  });
  brand.insertBefore(g, brand.querySelector('.pull'));   // gears stay next to the version, ⤓ keeps the right edge
}
/* ── sound + celebration (0.10.13): a job that filled fields ends with a crunch + chime and a short card ──
   Sound is synthesized (WebAudio, no asset); `localStorage['zw-sound'] = 'off'` silences it. sndPrime() must run
   inside a click (autoplay policy) — job starters call it, the finish sound reuses that context later. */
const SND = { ctx: null };
function sndPrime() { try { SND.ctx ||= new (window.AudioContext || window.webkitAudioContext)(); if (SND.ctx.state === 'suspended') SND.ctx.resume(); } catch { } }
function sndCrunch() {
  if (localStorage.getItem('zw-sound') === 'off') return;
  sndPrime(); const c = SND.ctx; if (!c) return;
  const t = c.currentTime + .02;
  const noise = (at, dur, freq, q, gain) => {
    const len = Math.ceil(c.sampleRate * dur), b = c.createBuffer(1, len, c.sampleRate), d = b.getChannelData(0);
    for (let i = 0; i < len; i++) d[i] = (Math.random() * 2 - 1) * Math.pow(1 - i / len, 3);
    const s = c.createBufferSource(); s.buffer = b; const f = c.createBiquadFilter(); f.type = 'bandpass'; f.frequency.value = freq; f.Q.value = q;
    const g = c.createGain(); g.gain.value = gain; s.connect(f).connect(g).connect(c.destination); s.start(at);
  };
  const tone = (at, fr, dur, gain) => {
    const o = c.createOscillator(); o.type = 'triangle'; o.frequency.value = fr; const g = c.createGain();
    g.gain.setValueAtTime(0, at); g.gain.linearRampToValueAtTime(gain, at + .008); g.gain.exponentialRampToValueAtTime(.0001, at + dur);
    o.connect(g).connect(c.destination); o.start(at); o.stop(at + dur + .05);
  };
  [0, .05, .1, .15, .2].forEach((d, i) => noise(t + d, .045, 1500 + i * 320, 1.4, .9));   // gear teeth: crunch-crunch-crunch
  noise(t + .27, .14, 260, .7, 1.6);                                                         // the latch: thunk
  tone(t + .36, 1046.5, .45, .14); tone(t + .46, 1568, .8, .12);                              // done: bright two-note chime
}
function celebrate(title, lines = []) {
  sndCrunch();
  document.querySelector('.zw-cele')?.remove();
  const sparks = Array.from({ length: 22 }, (_, i) => { const a = i / 22 * Math.PI * 2 + Math.random() * .3, r = 60 + Math.random() * 70;
    return h('i', { style: `--dx:${(Math.cos(a) * r).toFixed(0)}px;--dy:${(Math.sin(a) * r * .7).toFixed(0)}px;--d:${(Math.random() * .15).toFixed(2)}s` }); });
  const card = h('div', { class: 'zw-cele', title: t('click_to_close'), onclick: () => card.remove() },
    h('div', { class: 'zw-cele-sp' }, sparks), h('div', { class: 'zw-cele-h' }, title), ...lines.map(l => h('div', { class: 'zw-cele-l' }, l)));
  document.body.append(card);
  setTimeout(() => card.classList.add('out'), 4500); setTimeout(() => card.remove(), 5100);
}
/** Buttons for every registered row action of `scope` ('row' | 'selection') on entity `ek`.
 *  ctx: {entity, ids (getter — read at click time), live, after}; the handler also gets anchor + action.
 *  Actions flagged `group: true` collapse into one "Aktionen ▾" button whose pop lists them (saves header space). */
function actionButtons(ek, scope, ctx) {
  const acts = (M.actions || []).filter(a => !a.hidden && a.entity === ek && a.scope === scope && (a.visible_if !== 'live' || ctx.live));
  const plain = [], grouped = [];
  for (const a of acts) (a.group ? grouped : plain).push(a);
  if (grouped.length > 1) {
    plain.push(h('button', { class: scope === 'row' ? 'btn sm' : 'btn', title: grouped.map(a => a.label).join(' · '), onclick: ev => actionsPop(ev.currentTarget, ek, ctx, grouped) }, t('actions.menu')));
  } else {
    plain.push(...grouped);
  }
  const btn = a => {
    const m = zw.modules[a.module];
    if (m?.render?.[a.id]) { const w = m.render[a.id](ctx); if (w?.dataset) { w.dataset.act = `${a.module}.${a.id}`; w.dataset.q ||= qAct(ek, a); } return w; }   // escape hatch: a bespoke widget
    const fn = m?.actions?.[a.id];
    if (!fn) return null;
    const label = (a.icon ? `${a.icon} ` : '') + a.label.replace('{n}', ctx.n ?? '');
    return h('button', { class: scope === 'row' ? 'btn sm' : 'btn', title: a.title, 'data-act': `${a.module}.${a.id}`, 'data-q': qAct(ek, a), onclick: ev => fn({ entity: ek, ids: ctx.ids, after: ctx.after, anchor: ev.currentTarget, action: a }) }, label);
  };
  return plain.map(x => x.nodeType ? x : btn(x)).filter(Boolean);
}
/** The "Aktionen" dropdown: one row per grouped action. A `render` widget (Recherche, with its own
 *  running state) is embedded directly as the row; a plain handler gets the dropdown item as anchor,
 *  so its own pop (Shopify preview, Describe model picker, …) opens right under it. */
function actionsPop(anchor, ek, ctx, grouped) {
  if (openPop?.dataset.kind === 'actions') { closePop(); return; }
  const p = pop(anchor, p => {
    p.append(h('div', { class: 'h' }, t('actions')));
    for (const a of grouped) {
      const m = zw.modules[a.module];
      if (m?.render?.[a.id]) { const w = m.render[a.id](ctx); if (w?.dataset) { w.dataset.act = `${a.module}.${a.id}`; w.dataset.q ||= qAct(ek, a); } p.append(w); continue; }
      const fn = m?.actions?.[a.id];
      if (!fn) continue;
      const label = a.label.replace('{n}', ctx.n ?? '');   // icon is the leading column already — don't double it
      const item = h('div', { class: 'colrow vlink', title: a.title, 'data-act': `${a.module}.${a.id}`, 'data-q': qAct(ek, a), onclick: () => fn({ entity: ek, ids: ctx.ids, after: ctx.after, anchor: item, action: a }) },
        h('span', { class: 'muted' }, a.icon || '·'), label);
      p.append(item);
    }
  });
  p.dataset.kind = 'actions';
}
/** Field label with its leading icon (schema `icon`, set on the handful of daily-use fields). */
const FL = f => f.icon ? `${f.icon} ${f.label}` : f.label;
const FLD = (ek, fk) => ENT(ek)?.fields.find(f => f.key === fk);
const OPTS = (ek, fk) => { const f = FLD(ek, fk); const src = f?.options_from; return M.options[src ? src.join('.') : `${ek}.${fk}`] || []; };
const NUMK = new Set(['number', 'money', 'auto_id']);
/* Pipette payloads (ADR 0011, `platform/quickbar-contract.md`): grabbable elements carry `data-q` = this JSON; quickbar.js
   reads it at Q-press time. Q_VALK = the field kinds whose cell is a grabbable value. */
const qPay = p => JSON.stringify(p);
const Q_VALK = new Set(['select', 'status', 'text', 'number', 'money', 'date', 'created', 'edited', 'checkbox', 'email', 'phone', 'url']);   // multi: per chip (renderVal)
const qRec = (ek, id, title, cover) => qPay({ k: 'record', e: ek, id, t: title || '', ...(cover ? { c: cover } : {}) });
const qVal = (ek, f, v, id) => (Q_VALK.has(f.kind) && v != null && v !== '' ? qPay({ k: 'value', e: ek, id, f: f.key, v }) : null);   // id = the row it was read from (token v2, ADR 0021)
/** The payload of one property value wherever it is shown (table cell, card line, list value, detail row, linked row):
 *  auto_id → a plain `token` ("AD-123"), else qVal. The one place this rule lives. */
const qCell = (ek, f, v, id) => (f.kind === 'auto_id' ? (v != null && v !== '' ? qPay({ k: 'token', t: `${f.prefix || ''}${v}` }) : null) : qVal(ek, f, v, id));
/** OPTION labels the kernel renders that belong to NO row — the filter popover's option list, a board column header,
 *  a grouped table/lane header: a `value` payload with `id` OMITTED, so the token reads
 *  `@<app>/<entity>.<field>:"<value>"` = "filter this field by this value" (agent: `find {database, filter: {field, cmp: eq, value}}`).
 *  quickbar.js `token()` already prints the id-less form (`p.id != null`), and a drop of such an option onto an editable
 *  cell of the same Kind copies it in (dropFor reads only `e`/`f`, never a source row). The one place this rule lives.
 *  Q_OPTK = kinds whose values are named options (`multi` included: one option, not the set). qOpt applies BOTH
 *  halves of the rule itself — kind AND a name from the field's own option list — so no call site can forget one. */
const Q_OPTK = new Set(['select', 'status', 'multi']);
const qOpt = (ek, f, name) => (f && Q_OPTK.has(f.kind) && isOptName(ek, f, name) ? qPay({ k: 'value', e: ek, f: f.key, v: name }) : null);
/** Guard for header keys: a real option name of the field — never a date bucket, a relation id, `null` or free text. */
const isOptName = (ek, f, name) => !!f && typeof name === 'string' && OPTS(ek, f.key).some(o => o.name === name);
/** `create` payload (ADR 0021): the toolbar "+ New" button; a quickbar slot of it creates a row of `ek` from any page. */
const newLabel = ek => `+ ${NEW_LABEL[ek] || ENT(ek)?.singular || t('new')}`;
const qCreate = ek => qPay({ k: 'create', e: ek, t: newLabel(ek) });
const qAct = (ek, a) => qPay({ k: 'action', a: a.id, m: a.module, e: ek, l: a.label.replace('{n}', '').trim(), ...(a.icon ? { i: a.icon } : {}) });
const TEXTK = new Set(['title', 'text', 'email', 'phone', 'url']);

/* Offline read cache (ADR 0048): /sw.js answers reads from its cache while the server is unreachable. `read: true`
   flags a POST that only reads (cached; an unflagged POST is a write and bypasses the cache); `swr: fn` asks for
   the cached copy at once — the request is then repeated against the server and `fn(fresh)` runs only when the
   answer differs. Offline (an answer carried `x-zw-offline`, or a write found no server) every write is refused
   without sending anything; the next answer from the server ends it. */
const OFF = { on: false, at: 0 };
async function api(path, opt = {}) {
  const o = { method: opt.method || (opt.body !== undefined ? 'POST' : 'GET'), headers: {} };
  const read = o.method === 'GET' || !!opt.read;
  if (!read && OFF.on) throw new Error(t('offline.no_save'));
  if (opt.body !== undefined) {
    if (opt.body instanceof FormData) o.body = opt.body;
    else { o.body = JSON.stringify(opt.body); o.headers['content-type'] = 'application/json'; }
  }
  if (o.method !== 'GET') o.headers['x-csrf'] = M?.csrf || '';
  if (opt.read && o.method !== 'GET') o.headers['x-zw-read'] = '1';
  if (opt.swr) o.headers['x-zw-swr'] = '1';
  let r;
  try { r = await fetch(path, o); }
  catch (e) { if (read) throw e; setOffline(); throw new Error(t('offline.no_save')); }
  if (r.status === 401) { location.href = '/login'; throw new Error('login'); }
  const off = r.headers.get('x-zw-offline'), stale = r.headers.get('x-zw-stale'), down = r.status >= 502 && r.status <= 504;
  if (off != null) setOffline(+off); else if (stale == null && !down) setOnline();
  if (!read && down) { setOffline(); throw new Error(t('offline.no_save')); }
  const j = await r.json().catch(() => ({}));
  if (!r.ok) {
    const e = new Error(j.offline ? t('offline.not_cached') : j.error || r.statusText); e.status = r.status;
    if (j.offline) { e.offline = true; setOffline(); }
    throw e;
  }
  if (stale != null && opt.swr) {
    const same = x => JSON.stringify({ ...x, ms: 0 });   // /api/query's server time differs on every answer
    api(path, { ...opt, swr: undefined }).then(f => { if (same(f) !== same(j)) opt.swr(f); }).catch(() => {});
  }
  return j;
}
function setOffline(at) {
  if (at) OFF.at = at;
  OFF.on = true; paintOffline();
}
function setOnline() {
  if (!OFF.on) return;
  OFF.on = false; paintOffline(); resync();
}
/** `Offline · Stand HH:MM` (data as of the newest cached answer shown) next to the version, or in a utility
 *  window's page header; body.offline mutes the edit affordances. */
function paintOffline() {
  document.body.classList.toggle('offline', OFF.on);
  let b = $('#offb');
  const host = S.win ? $('#top') : $('#side .brand');
  if (!OFF.on || !host || !M) { b?.remove(); return; }
  b ||= h('span', { id: 'offb', class: 'offb' });
  b.textContent = t('offline.badge', { time: OFF.at ? new Date(OFF.at).toLocaleTimeString(S.lang, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }) : '–' });
  b.title = t('offline.title');
  if (b.parentNode !== host) host.insertBefore(b, host.querySelector('.pull'));
}
/** Login / logout: the cached reads belong to the user who made them (an app may be shared by several users, ADR 0048). */
function wipeCaches() {
  return window.caches ? Promise.all(['zw-data', 'zw-img'].map(n => caches.delete(n))).catch(() => {}) : Promise.resolve();
}
/** The kernel's service worker (ADR 0048). A new worker taking over = a deploy changed the shell → offer a reload
 *  (never forced: an open editor would lose its input); the first install takes control too but changes nothing.
 *  No service worker support → the app works without a cache. A server that answers but serves no /sw.js (rolled
 *  back to a build without one) would leave the installed worker serving its cached shell forever: then the worker
 *  and every cache go and the page reloads from the network once. Offline (no answer) keeps everything. */
function swInit() {
  const sw = navigator.serviceWorker; if (!sw) return;
  let had = !!sw.controller;
  sw.addEventListener('controllerchange', () => { if (had) toast(t('update.ready'), '', [t('update.reload'), () => location.reload()]); had = true; });
  sw.register('/sw.js').catch(() => {});
  // register() of an active worker checks nothing itself: one HEAD tells whether the server still serves a worker
  fetch('/sw.js', { method: 'HEAD', cache: 'no-store' }).then(async r => {
    if (r.status !== 404 && !r.redirected) return;   // 502/503/504 = the backend is down behind the proxy: offline
    sw.controller?.postMessage('drop');   // in-flight reads must not write the caches back after they are deleted
    for (const g of await sw.getRegistrations()) await g.unregister();
    for (const k of await caches.keys()) if (k.startsWith('zw-')) await caches.delete(k);
    if (had) location.reload();
  }).catch(() => {});   // no answer = offline: keep everything
  navigator.storage?.persist?.().catch(() => {});
}
/** Fresh /api/meta after a stale one (boot from the cache) or a reconnect: swap it in, repaint the chrome. The tabs
 *  only when the views changed — renderTabs rewrites the address, which would close an open record. */
let booted = false;
function applyMeta(m2) {
  const views = JSON.stringify(M?.views);
  M = m2;
  if (!booted) return;
  zwHook('metaRefresh', m2);
  if (!S.win) { renderSide(); zw.q?.paint(); }
  if (S.start) showStart();
  else if (!S.review && !detailWin() && views !== JSON.stringify(m2.views)) { if (S.viewId != null && !curView()) selectEntity(S.entity); else if (!S.detail) renderTabs(); }
}
/** Back in touch with the server (offline ended, SSE reconnected): what changed meanwhile was never pushed —
 *  re-read meta, the open view and the open record. One at a time. */
function resync() {
  if (!booted) return Promise.resolve();
  return resync.p ||= (async () => {
    const m2 = await api('/api/meta').catch(() => null); if (!m2) return;
    applyMeta(m2);
    if (!S.review && !detailWin() && !openEditor) load(true);
    if (S.detail) openDetailPanel(S.detail.entity, S.detail.id, true);
  })().finally(() => { resync.p = null; });
}
/** Warm-up: once per boot, idle and online, /api/meta and each nav entity's default view are read through the
 *  worker, so they are there offline even if never opened (the first boot after login ran before the freshly
 *  installed worker took control — it waits for that). One read at a time; same body builder as load(), so the
 *  cache keys match. */
async function warmUp() {
  const sw = navigator.serviceWorker; if (!sw) return;
  await sw.ready;
  if (!sw.controller) await new Promise(r => sw.addEventListener('controllerchange', r, { once: true }));
  await new Promise(r => (window.requestIdleCallback || (f => setTimeout(f, 3000)))(r, { timeout: 10000 }));
  await api('/api/meta').catch(() => {});
  for (const ek of M.app?.nav || []) {
    if (OFF.on) return;
    if (!ENT(ek)) continue;
    const v = pickView(ek), cfg = structuredClone(v?.config || {});
    await (isChart({ vtype: v?.type || 'table', cfg }) ? chartData(ek, cfg) : api('/api/query', { read: true, body: queryBody(ek, cfg) })).catch(() => {});
  }
}

/** System notification for a long background job (Recherche, Image Lab) — only when the app is not the window
 *  in front; otherwise the toast is enough. Desktop app: Tauri notification plugin. Browser: Web Notification
 *  (permission asked by notifyAsk() on the click that starts the job). Click (browser) → focus the app + onClick. */
function notifyAsk() { if (!window.__TAURI__ && window.Notification && Notification.permission === 'default') Notification.requestPermission().catch(() => {}); }
async function sysNotify(title, body, onClick) {
  try {
    if (window.__TAURI__) {
      // desktop app: ask the native window — WebKitGTK's document.hasFocus() is not a reliable "in front" signal
      const w = window.__TAURI__.window?.getCurrentWindow?.();
      const front = w ? await w.isFocused().catch(() => false) : (!document.hidden && document.hasFocus());
      if (!front) window.__TAURI__.notification?.sendNotification({ title, body });
      return;
    }
    if (!document.hidden && document.hasFocus()) return;
    if (!window.Notification || Notification.permission !== 'granted') return;
    const n = new Notification(title, { body, tag: title + body });
    n.onclick = () => { window.focus(); n.close(); onClick?.(); };
  } catch (e) { /* notifications are best effort */ }
}
function toast(msg, kind = '', action, copy = true) {
  // left click = copy the message text (errors, results) to the clipboard and close; the action button keeps its own click.
  // copy=false: a copy CONFIRMATION ("Copied") — it lands where the clicked toast was, so a second click would
  // otherwise copy the word "Copied" over the error just copied. Those only close on click.
  const text = typeof msg === 'string' ? msg : (msg?.textContent ?? String(msg));
  const el = h('div', { class: `t ${kind}`, title: t(copy ? 'toast.click_to_copy' : 'click_to_close'), onclick: () => { el.remove(); if (copy) copyToClipboard(text); } }, msg);
  if (action) el.append(h('button', { class: 'btn sm', onclick: e => { e.stopPropagation(); action[1](); el.remove(); } }, action[0]));
  $('#toast').append(el);
  setTimeout(() => el.remove(), action ? 7000 : 3500);
}
/** In-app confirm (Promise<boolean>). Replaces window.confirm(): once the user ticks the browser's
 *  "don't show more dialogs" box, confirm() returns false forever and every guarded button silently
 *  does nothing. Enter = OK, Escape / backdrop = cancel. Stacks above the Image Lab (z 1000) and toasts. */
function ask(msg, ok = 'OK', danger = true) {
  return new Promise(res => {
    const prev = document.activeElement;
    const done = v => { document.removeEventListener('keydown', k, true); bg.remove(); prev?.focus?.(); res(v); };
    const okB = h('button', { class: `btn ${danger ? 'danger-fill' : 'primary'}`, onclick: () => done(true) }, ok);
    const bg = h('div', { class: 'ask-bg', onclick: e => { if (e.target === bg) done(false); } },
      h('div', { class: 'ask', role: 'alertdialog', 'aria-modal': 'true' },
        h('div', { class: 'ask-msg' }, msg),
        h('div', { class: 'ask-btns' }, h('button', { class: 'btn', onclick: () => done(false) }, t('cancel')), okB)));
    const k = e => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); done(false); }
      else if (e.key === 'Enter') { e.preventDefault(); e.stopImmediatePropagation(); done(true); }
    };
    document.addEventListener('keydown', k, true);
    document.body.append(bg); okB.focus();
  });
}
const fail = e => toast(e.status === 409 ? t('conflict.reload', { msg: e.message }) : e.message, e.status === 409 ? 'warn' : 'err');

/* ── formatting ──────────────────────────────────────────────────────── */
const eur = new Intl.NumberFormat('de-DE', { style: 'currency', currency: 'EUR', maximumFractionDigits: 2 });
const nf = new Intl.NumberFormat('de-DE', { maximumFractionDigits: 2 });
function fmtDate(s) {
  if (!s) return '';
  const [d, t] = String(s).split('T');
  const [y, m, dd] = d.split('-');
  return `${dd}.${m}.${y}` + (t && !t.startsWith('00:00') && s.length > 10 ? ` ${t.slice(0, 5)}` : '');
}
function groupClass(g) { return g === 'Complete' ? 'g-done' : g === 'In progress' ? 'g-prog' : 'g-todo'; }
function chip(ek, fk, name) {
  const o = OPTS(ek, fk).find(o => o.name === name);
  const f = FLD(ek, fk);
  if (f?.kind === 'status' || f?.options_from) return h('span', { class: `chip o-${o?.color || 'default'}` }, h('span', { class: `dot ${groupClass(o?.group)}` }), name);
  return h('span', { class: `chip o-${o?.color || 'default'}` }, name);
}
/** The hermes loader (braille dot spinner, copied from hermes theme/loader.css): the app's one waiting indicator. */
function loader(size = '') { return h('span', { class: `ql-loader${size ? ' ql-loader--' + size : ''}`, role: 'status', 'aria-label': t('aria.loading') }, ...Array.from({ length: 6 }, () => h('i'))); }
const waitBox = () => h('div', { class: 'zw-wait' }, loader('lg'));
function thumb(name, w = 160) { return name ? `/f/${name}?w=${w}&v=2` : null; }
/** A cover / thumbnail <img> that swaps itself for `fallback()` (the site's no-cover look; nothing = removed) when the
 *  file cannot be decoded, so an undecodable file never shows as a broken tile (ADR 0040). */
function coverImg(attrs, fallback) {
  return h('img', { ...attrs, onerror: ev => { const f = fallback && fallback(); if (f) ev.currentTarget.replaceWith(f); else ev.currentTarget.remove(); } });
}

/** The numbers of a phone value: one per line (write.rs stores them so). */
const phonesOf = v => v == null ? [] : String(v).split('\n').map(s => s.trim()).filter(Boolean);
/** Render a cell value into a node. */
function renderVal(ek, f, v, compact = true, id) {   // id = the row (multi chips carry their own value payload)
  const k = f.kind;
  if (v == null || v === '' || (Array.isArray(v) && !v.length)) return null;
  switch (k) {
    case 'money': return eur.format(v);
    case 'number': return nf.format(v);
    case 'auto_id': return h('span', { class: 'mono' }, `${f.prefix || ''}${v}`);
    case 'checkbox': return h('input', { type: 'checkbox', class: 'check', checked: !!v, disabled: true });
    case 'date': case 'created': case 'edited': return fmtDate(v);
    case 'select': case 'status': return chip(ek, f.key, v);
    case 'multi': return (Array.isArray(v) ? v : [v]).map(x => { const c = chip(ek, f.key, x); c.dataset.q = qPay({ k: 'value', e: ek, id, f: f.key, v: x }); return c; });
    case 'relation': return v.map(r => h('span', { class: 'chip rel', 'data-e': f.rel.target, 'data-id': r.id, 'data-href': addrOf(f.rel.target, r.id), 'data-title': r.t || '', 'data-q': qRec(f.rel.target, r.id, r.t) }, r.t || '#' + r.id));
    case 'url': return h('a', { href: v, onclick: ev => { ev.preventDefault(); ev.stopPropagation(); openIn(v, 'window'); } }, v);
    case 'email': return h('a', { href: `mailto:${v}` }, v);
    case 'phone': {   // one tel: link per number, side by side; padded hit areas (app.css .phs) so a finger hits the right one
      const links = phonesOf(v).map(n => h('a', { href: `tel:${n}` }, n));
      return links.length ? h('span', { class: compact ? 'phs' : 'phs wrap' }, ...links) : null;
    }
    case 'image': return coverImg({ src: thumb(v), loading: 'lazy', alt: '' });
    default: return compact ? String(v).split('\n')[0] : String(v);
  }
}
/** Plain-text form of a detail value for the copy button (0.10.25): what the user reads, minus chips/links. Checkboxes and images copy nothing. */
function copyText(f, v) {
  switch (f.kind) {
    case 'checkbox': case 'image': return '';
    case 'relation': return v.map(r => r.t || '#' + r.id).join(', ');
    case 'multi': return (Array.isArray(v) ? v : [v]).join(', ');
    case 'auto_id': return `${f.prefix || ''}${v}`;
    case 'money': return eur.format(v);
    case 'number': return nf.format(v);
    case 'date': case 'created': case 'edited': return fmtDate(v);
    default: return String(v);
  }
}
function copyToClipboard(text, label = t('toast.copied')) {
  const fallback = () => { const ta = h('textarea', { style: 'position:fixed;opacity:0' }); ta.value = text; document.body.append(ta); ta.select(); const ok = document.execCommand('copy'); ta.remove(); ok ? toast(label, '', null, false) : prompt(t('copy.prompt'), text); };
  if (navigator.clipboard?.writeText) navigator.clipboard.writeText(text).then(() => toast(label, '', null, false), fallback); else fallback();
}
let pendingCopy = null;
/** Copy an identifier (AD-/OR-/KD- number) from a table cell or card/list row: clipboard + a short pulse on the element. */
function copyPulse(el, text) {
  copyToClipboard(text);
  if (el) { el.classList.remove('zw-copied'); void el.offsetWidth; el.classList.add('zw-copied'); }
}
/** Plain click on an identifier copies after the double-click window (DBL_MS); a double click opens the record instead. */
function copyLater(el, text) {
  clearTimeout(pendingCopy);
  pendingCopy = setTimeout(() => { pendingCopy = null; copyPulse(el, text); }, DBL_MS);
}
/* Side bar Start icon (0.10.49): line house, currentColor, same box as the emoji icons. */
const HOME_SVG = '<svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 7.2 8 2l6 5.2"/><path d="M3.5 6v7.5h9V6"/><path d="M6.6 13.5V9.6h2.8v3.9"/></svg>';
const COPY_SVG = '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M10.5 3.5v-.5a1.5 1.5 0 0 0-1.5-1.5H3A1.5 1.5 0 0 0 1.5 3v6A1.5 1.5 0 0 0 3 10.5h.5"/></svg>';
const copyBtn = text => h('button', { class: 'pcopy', type: 'button', title: t('copy.value'), html: COPY_SVG, onclick: ev => { ev.stopPropagation(); copyToClipboard(text); } });
/* ── windows + work tabs (0.10.19, ADR 0012) ─────────────────────────────
   openIn(href, target) is the ONE place that decides how "open elsewhere" happens; every element that can be
   opened carries its address in data-href (rows, cards, linked records, relation chips, search hits, documents).
   Modifier map (ADR 0012, amended 2026-11-24): **window** = Cmd/⌘-click on a Mac, Ctrl+click on the Tower / in any
   browser; **work tab** = Shift+click (or middle-click) on every platform. Desktop: a window is a
   second app window (desktop app on_new_window), a foreign URL goes to the system browser. Browser: window =
   browser tab/window. A work tab = one address + title + scroll; switching navigates to the stored address.
   0.11.1 desktop rule: under TAURI a PLAIN record click also goes through openIn(...,'window') (openDetail guard) —
   every object-record click opens its own window; browser keeps the panel, Prüfliste/History keep panels (Start opens windows since 0.11.7). */
const addrOf = (ek, id) => `#e=${ek}&re=${ek}&row=${id}`;
/* Page addresses (0.10.47): Start, Prüfliste, History are '#start' / '#review' / '#history'; a detail opened on one of
   them carries the page in front ('#review&re=products&row=5'), so closing it / Back returns to that page, not Start.
   The wiki page's address is '#wiki=<key>[&rec=<entity>:<id>]' (ADR 0045 §6). */
/** ADR 0052 §5: the pages this viewer may open — the kernel's Start / History / Wiki always (the wiki filters its
 *  entries per viewer itself), else a page of a module the meta lists for them (`meta.modules[].pages`). A hidden
 *  module's page is refused, so `#<page>` opens nothing. */
const pageOk = p => p === 'start' || p === 'history' || p === 'wiki' || (M.modules || []).some(m => (m.pages || []).includes(p));
const pageOf = hash => { const p = (/^#([a-z]+)(?:&|$)/.exec(hash || '') || /^#(wiki)=/.exec(hash || '') || [])[1]; return p && (p === 'start' || p === 'history' || (zw.pages[p] && pageOk(p))) ? p : null; };
const baseHash = () => S.start ? '#start' : S.hist ? '#history' : S.doc ? `#doc=${S.doc.id}${S.doc.of ? '&of=' + S.doc.of : ''}` : S.review ? (zw.pages[S.page]?.addr?.() || `#${S.page}`) : `#e=${S.entity}&v=${S.viewId ?? ''}`;
/** A page shows itself: push a history entry (Back returns to the previous page); replace only a bare first address. */
function pageHash(h) {
  if (pageOf(location.hash) === h.slice(1) && !/[&]row=/.test(location.hash)) return;
  if (!location.hash || location.hash === '#' || pageOf(location.hash) === h.slice(1)) history.replaceState(null, '', h);
  else history.pushState(null, '', h);
}
/* ADR 0013: a document (/d/<id>/<name>) has the app address #doc=<id>&of=<entity>:<row> (the viewer, §4); `of`
   names the record it hangs on, so the viewer reads the existing row data — no extra endpoint. DOCS is filled by
   docsSection(); a /d/ link without a known record still opens (the viewer then reads name/type from the file). */
const DOCS = new Map();   // doc id (string) → { doc, ek, id }
const docIdOf = href => /^\/d\/(\d+)\//.exec(href)?.[1] || null;
function docAddr(id) { const k = DOCS.get(String(id)); return `#doc=${id}` + (k ? `&of=${k.ek}:${k.id}` : ''); }
function openIn(href, target = 'here', title = '', opt = {}) {
  const abs = new URL(href, location.href);
  if (abs.origin !== location.origin) { window.open(abs.href, '_blank', TAURI ? '' : 'noopener'); return; }
  const did = docIdOf(abs.pathname);
  if (target === 'system') { if (did) openSystem(abs.pathname, did); return; }
  if (did) href = docAddr(did);
  if (S.win && (target === 'tab' || (target === 'here' && leavesWin(href)))) target = 'window';   // utility window: no tabs; another page/entity → its own window (ADR 0029 §3)
  const addr = href.startsWith('#');
  if (/^#wiki=/.test(href) && (target === 'tab' || (target === 'here' && !S.win))) target = 'window';   // the wiki lives only in its own window (ADR 0045 §6)
  if (addr && target === 'tab') { wtAdd(href, title, !!opt.activate); return; }
  if (addr && target === 'here') { location.hash = href.slice(1); return; }
  // desktop: the window's default size travels as window.open features (ADR 0033 §5); the shell centres it. A browser
  // gets no features — they would turn a tab into a popup window.
  // the size also rides in the address (&ws=WxH, stripped at boot): WebKitGTK never hands window.open features to the
  // shell (wry passes size None on Linux), so the Linux shell reads ws= from the URL instead
  const [fw, fh] = opt.size || WIN_SIZE, feat = TAURI ? `width=${fw},height=${fh}` : '', ws = TAURI ? `&ws=${fw}x${fh}` : '';
  if (addr) { const u = new URL(location.href); u.hash = href.slice(1) + ws + '&wt=new'; window.open(u.href, '_blank', feat); }
  else window.open(abs.href, '_blank', feat);
}
const WIN_SIZE = [860, 560];   // record / page / wiki window default (ADR 0045 §7: 780×560 of ADR 0033 §5, ~10 % wider)
/** The page/entity a utility window is bound to: '<page id>' / 'e=<entity>' / 'doc=<id>' (a record address stays). */
function winKey(h) {
  const q = new URLSearchParams((h || '').replace(/^#/, '')), pg = pageOf(h);
  if (q.get('form')) return `form=${q.get('form')}`;
  if (pg) return pg;
  if (q.get('doc')) return `doc=${q.get('doc')}`;
  return `e=${q.get('e') || q.get('re') || ''}`;
}
/** Would `href` (opened 'here') leave this utility window's page? Detail windows: anything but a record; a page
 *  window: another page or entity — records and view changes of the same entity stay. */
function leavesWin(href) {
  if (S.win.kind === 'form') return true;   // a form window never navigates (ADR 0033 §2)
  const rec = /(^#|&)row=\d/.test(href);
  if (S.win.kind !== 'page') return !rec;
  if (!href.startsWith('#') || rec) return false;
  return winKey(href) !== S.win.key;
}
/** Target `system` (ADR 0013 §3). Desktop: the page fetches the bytes (it holds the cookie; the server may be remote)
 *  and the app's `open_system` writes a temp copy under the real name and opens it with the system's program — a
 *  one-way copy, never written back. Browser: a plain download. */
async function openSystem(path, did) {
  const name = DOCS.get(String(did))?.doc.name || decodeURIComponent(path.split('/').pop() || 'Dokument');
  if (!TAURI) { const a = h('a', { href: path, download: name, hidden: true }); document.body.append(a); a.click(); a.remove(); return; }
  // a desktop binary older than 0.10.48 has no open_system: keep the old behaviour (window → download)
  if (!(await desktopHas('0.10.48'))) { toast(t('doc.needs_desktop_app'), 'warn'); window.open(path, '_blank'); return; }
  try {
    const r = await fetch(path, { credentials: 'same-origin' }); if (!r.ok) throw new Error(`HTTP ${r.status}`);
    const b = await r.arrayBuffer();
    await TAURI.invoke('open_system', new Uint8Array(b), { headers: { 'x-zw-key': String(did), 'x-zw-name': encodeURIComponent(name) } });
    if (!openSystem.told) { openSystem.told = true; toast(t('doc.copy_opened')); }
  } catch (e) { fail(new Error(t('doc.open_failed') + String(e?.message || e))); }
}
/** Desktop app version ≥ `min`? (Tauri `plugin:app|version`, allowed by core:default; = the workspace version.) */
async function desktopHas(min) {
  desktopHas.v ??= TAURI.invoke('plugin:app|version').catch(() => '0');
  const num = v => String(v).split('.').map(n => +n || 0), a = num(await desktopHas.v), b = num(min);
  for (let i = 0; i < 3; i++) if ((a[i] || 0) !== (b[i] || 0)) return (a[i] || 0) > (b[i] || 0);
  return true;
}
/** Plain click on a document tile: viewable types (`inline`, decided by the server: tower_files::shows_inline) open the viewer in a new (front) work tab, the rest go to the system. */
function openDoc(doc, url) {
  if (doc.inline || (doc.ext === 'skp' && doc.thumb)) openIn(url, 'tab', doc.name, { activate: true });
  else openIn(url, 'system');
}
const wtLabel = el => (el.dataset.title || el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 60);
const noOpenTarget = t => t.closest('input,textarea,select,[contenteditable="true"],.check,.ck,.dx');
document.addEventListener('click', e => {
  // ADR 0012 (amended 2026-11-24): window = ⌘-click on a Mac (Ctrl-click is the context menu there), Ctrl+click on
  // the Tower and in any browser; work tab = Shift+click everywhere (0.11.13; middle-click and the record double click stay).
  if (e.button !== 0 || noOpenTarget(e.target)) return;
  const el = e.target.closest('[data-href]'); if (!el) return;
  const win = e.metaKey || (!MAC && e.ctrlKey), tab = e.shiftKey;
  if (!win && !tab) return;
  e.preventDefault(); e.stopImmediatePropagation();
  openIn(el.dataset.href, win ? 'window' : 'tab', wtLabel(el));
}, true);
/* 0.11.13 record clicks: a plain click opens the record in THIS window (full page by default, openMode); a double
   click opens it in a new window. The plain open waits DBL_MS (openDetail) so the second click of a double click
   still lands on the row instead of on the page that already covers it; the second click (detail 2) cancels it. */
const DBL_MS = 300;
let clickOpenAt = 0, pendingOpen = null;
const isRecHref = href => /(^#|&)row=\d/.test(href || '');
/* 0.8.1: the Wiki opens like any page — its address (#wiki=<key>, #wiki= = the index) double-clicks into a window too */
const isWinHref = href => isRecHref(href) || /^#wiki=/.test(href || '');
document.addEventListener('click', e => {
  if (e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey || noOpenTarget(e.target)) return;
  const el = e.target.closest('[data-href]'); if (!el || !isWinHref(el.dataset.href)) return;
  if (e.detail < 2) { clickOpenAt = Date.now(); return; }
  e.preventDefault(); e.stopImmediatePropagation();
  clearTimeout(pendingOpen); pendingOpen = null;
  clearTimeout(pendingCopy); pendingCopy = null;
  if (e.detail === 2) openIn(el.dataset.href, 'window', wtLabel(el));
}, true);
document.addEventListener('mousedown', e => { if (e.button === 0 && e.detail > 1 && !noOpenTarget(e.target) && isWinHref(e.target.closest('[data-href]')?.dataset.href)) e.preventDefault(); }, true);   // no word selection on a record / wiki double click
document.addEventListener('mousedown', e => { if (e.button === 0 && (e.shiftKey || (!MAC && e.ctrlKey)) && !noOpenTarget(e.target) && e.target.closest('[data-href]')) e.preventDefault(); }, true);   // no text selection while a modifier click opens a window / work tab (same scope as the click verbs)
/* ── breadcrumbs (0.11.14, ADR 0015) ─────────────────────────────────────
   Two trails, both AFTER the existing header text (never replacing it), never with a Start crumb:
   - page crumbs in #top (#pcrumbs): a pure function of S (crumbsPage), re-rendered wherever #title is set;
   - record crumbs in the detail head: the chain walked through relation chips / linked rows, kept in
     history.state.trail (survives Back/Forward/reload; never in the URL). openDetailPanel decides the chain.
   Every crumb is an element with data-href + data-title, so Ctrl/⌘/middle/right click come from the existing
   global listeners; a plain click goes through openIn()/openDetail() — crumbs never write the hash themselves. */
const CRUMB_MAX = 6;   // record chain: older records fold into „…“
const sameRec = (ek, id) => x => x && x.ek === ek && x.id === id;
/** items: [{t, key?, href, go, cur, fold}] → <nav class="crumbs">; lead = a „›“ before the first item (after a header).
 *  key = the door the crumb names (icoEl before the plain label t). */
function crumbsEl(items, lead = false) {
  if (!items.length) return null;
  const n = items.length, nav = h('nav', { class: 'crumbs', 'aria-label': t('nav.path') });
  const segs = items.map((it, i) => {
    const ic = it.key ? icoEl(it.key, undefined, 'dico') : null;
    const el = it.cur || !it.href ? h('span', { class: 'cr cur', 'aria-current': 'page', title: it.t }, ic, it.t)
      : h('a', { class: 'cr', href: it.href, 'data-href': it.href, 'data-title': it.t, title: t('crumb.back_to', { title: it.t }), onclick: ev => { ev.preventDefault(); it.go(); } }, ic, it.t);
    el._go = it.go;
    return h('span', { class: `ci${it.fold ? ' fold' : ''}${i > 0 && i < n - 1 ? ' mid' : ''}` }, lead || i > 0 ? h('span', { class: 'sep', 'aria-hidden': 'true' }, '›') : null, el);
  });
  const folded = items.some(it => it.fold), firstShown = items.findIndex((it, i) => !it.fold && i > 0 && items[i - 1].fold);
  const at = folded && firstShown > 0 ? firstShown : 1;   // „…“ stands where the hidden crumbs are
  const more = h('span', { class: `ci cm${folded ? ' on' : ''}` }, lead || items.slice(0, at).some(it => !it.fold) ? h('span', { class: 'sep', 'aria-hidden': 'true' }, '›') : null,
    h('button', { class: 'cmore', type: 'button', title: t('crumbs.more'), 'aria-label': t('crumbs.more'), onclick: ev => { ev.stopPropagation(); crumbsMore(ev.currentTarget, nav); } }, '…'));
  if (at < n) segs.splice(at, 0, more);
  nav.append(...segs);
  return nav;
}
/** „…“: the crumbs that are hidden right now (folded, or the middle ones on a narrow screen) as a menu. */
function crumbsMore(btn, nav) {
  if (openPop?._anchor === btn) { closePop(); return; }
  pop(btn, p => {
    p.classList.add('ctx'); p.setAttribute('role', 'menu');
    for (const a of $$('a.cr', nav)) if (!a.getClientRects().length)
      p.append(h('button', { class: 'mi', type: 'button', role: 'menuitem', 'data-href': a.dataset.href, 'data-title': a.dataset.title, onclick: ev => { ev.stopPropagation(); closePop(); a._go(); } }, h('span', {}, a.dataset.title)));
  });
}
/** Page crumbs = the levels above / the current view; empty on Start, Prüfliste, History and an entity's default view. */
function crumbsPage() {
  if (detailWin() || S.start || S.hist) return [];
  const go = href => () => openIn(href, 'here');
  if (S.doc) {   // 📄 rechnung.pdf › 📦 Produkte › AD-1234 Stuhl
    const [ek, rid] = (S.doc.of || '').split(':'), E = ENT(ek);
    if (!E || !+rid) return [];
    const eh = `#e=${ek}`, rh = addrOf(ek, +rid);
    return [{ t: E.label, key: ek, href: eh, go: go(eh) }, { t: S.doc.ofTitle || `${E.singular} #${rid}`, href: rh, go: go(rh) }];
  }
  if (S.review) return (zw.pages[S.page]?.crumbs?.() || []).map(c => ({ ...c, go: go(c.href) }));
  const v = curView(), vs = viewsOf(S.entity), def = vs.find(x => !x.owner) || vs[0];
  return v && v !== def ? [{ t: v.name, cur: true }] : [];
}
/** Called by pageTitle (and right after every other `$('#title').textContent = …`): appends the page trail after the header text. */
function renderCrumbs() {
  $('#pcrumbs')?.remove();
  const nav = crumbsEl(crumbsPage(), true);
  if (nav) { nav.id = 'pcrumbs'; $('#title').after(nav); }
}
/** The record chain for an open of ek:id. opt.chain = opened from inside the detail (relation chip, linked row);
 *  opt.crumb = index of the record crumb clicked. Back/Forward/reload/refresh (same address, state already ends with
 *  this record) keep the stored chain. A record already in the chain truncates to its first occurrence. */
function nextTrail(ek, id, opt = {}) {
  const st = opt.trail || history.state?.trail, tr = Array.isArray(st) ? st : [], same = sameRec(ek, id), cur = { ek, id, t: opt.t || '' };
  if (!opt.user) return same(tr.at(-1)) ? tr.map(x => ({ ...x })) : [cur];   // hash navigation, boot, reload, refresh: the stored chain
  if (opt.crumb != null && same(tr[opt.crumb])) return tr.slice(0, opt.crumb + 1).map(x => ({ ...x }));
  if (opt.chain && tr.length && S.detail && sameRec(S.detail.entity, S.detail.id)(tr.at(-1))) {   // must be called before S.detail changes
    const i = tr.findIndex(same);
    return (i >= 0 ? tr.slice(0, i + 1) : [...tr, cur].slice(-20)).map(x => ({ ...x }));
  }
  return [cur];
}
/** Record crumbs for the detail head (after the kind label). Record window: the page crumb comes first. */
function crumbsRec(trail) {
  const items = [];
  if (detailWin() && ENT(S.entity)) { const href = `#e=${S.entity}`; items.push({ t: ENT(S.entity).label, key: S.entity, href, go: () => openIn(href, 'here') }); }
  const fold = Math.max(0, trail.length - CRUMB_MAX);
  trail.forEach((x, i) => {
    const E = ENT(x.ek), t = x.t || `${E?.singular || x.ek} #${x.id}`;
    items.push({ t, href: addrOf(x.ek, x.id), cur: i === trail.length - 1, fold: i < fold, go: () => openDetail(x.ek, x.id, false, t, { crumb: i, t }) });
  });
  return crumbsEl(items);
}
document.addEventListener('mousedown', e => { if (e.button === 1 && e.target.closest('[data-href],.wt')) e.preventDefault(); }, true);   // no autoscroll (MOD + middle click: wiki.js)
document.addEventListener('auxclick', e => {
  // MOD + middle click = the Wiki entry of the element (ADR 0014; handled in wiki.js) — not a tab
  if (e.button !== 1 || (MAC ? e.metaKey : e.ctrlKey) || noOpenTarget(e.target)) return;
  const el = e.target.closest('[data-href]'); if (!el) return;
  e.preventDefault(); e.stopImmediatePropagation();
  openIn(el.dataset.href, 'tab', wtLabel(el));
}, true);
/* ── right-click menu (ADR 0013 §1/§2) ───────────────────────────────────
   One capture-phase listener: on any element with data-href the app shows its own menu (popover machinery, same close
   rules and drag guard); everywhere else the native menu stays — except the page title (#title), which stands for the
   page shown (baseHash), and a door (data-door: a nav entry, a Start module button), which opens its settings
   overlay (doorSettings) instead of the menu. Never taken: Shift+right-click, inputs/editors (same noOpenTarget rule
   as the modifier clicks), or a text selection inside the clicked element. The menu acts on the one element clicked,
   never on the row selection; every item is openIn(), a clipboard write or the sidebar pin toggle (ADR 0010 amendment 6). */
const absLink = href => href.startsWith('/') ? location.origin + href : `${location.origin}/${href}`;
function ctxHints() {
  // ADR 0012 (amended 2026-11-24): the tab hint is Shift+click (or middle-click) everywhere; the window hint names
  // the platform's key — ⌘ on a Mac (Ctrl-click is the context menu there), Ctrl+click on the Tower / in a browser.
  return { tab: t('hint.shift_click'), win: MAC ? t('hint.double_cmd') : t('hint.double_ctrl') };
}
/** The record a right-clicked element stands for in the open view (table row/cell, gallery/board card, list item):
 *  {ek, id} while the view is live (an entity view, not the trash, not a page or a read-only Start widget) — the
 *  same rows the selection bar's trash button acts on (every logged-in user may trash; `permits` has no roles yet).
 *  Relation chips and crumbs point at another record and never qualify. */
function ctxRecord(el) {
  if (S.review || S.trash || detailWin() || el.closest('.chip.rel,.crumbs')) return null;
  const rec = el.closest('#view .r[data-id],#view .card[data-id],#view .li[data-id]'); if (!rec) return null;
  const ek = S.entity, id = +rec.dataset.id;
  return ek && id && ENT(ek) ? { ek, id } : null;
}
async function ctxDelete(rec) {
  const r = await api(`/api/trash/${rec.ek}`, { body: { ids: [rec.id] } }).catch(fail);
  if (!r) return;
  S.sel.delete(rec.id);
  if (S.detail?.entity === rec.ek && S.detail?.id === rec.id) closeDetail();
  pushUndo(r.batch, t('row.deleted')); load(true);
}
/** The page header's own text (#title without its icon and tag): the label of a page pinned from its title. */
const titleText = () => [...$('#title').childNodes].filter(n => n.nodeType === Node.TEXT_NODE).map(n => n.textContent).join('').replace(/^📄\s*/, '').trim();
/** A right-clicked row / card / list item without data-title: its record's title from the loaded view data, so a
 *  pin or work tab is named like the record, not after the row's concatenated cells. */
const ctxTitle = el => { const rec = !el.dataset.title && ctxRecord(el); return rec ? S.data?.rows?.find(r => r.id === rec.id)?.t || '' : ''; };
function ctxMenu(el, x, y, href = el.dataset.href || (ctxRecord(el) ? addrOf(S.entity, +el.closest('[data-id]').dataset.id) : ''), title = ctxTitle(el) || wtLabel(el)) {
  const k = ctxHints();
  const did = docIdOf(href), info = did && DOCS.get(did);
  const items = [];
  if (did) items.push([t('ctx.open'), '', () => info ? openDoc(info.doc, href) : openIn(href, 'tab', title, { activate: true })]);
  items.push([t('ctx.new_tab'), k.tab, () => openIn(href, 'tab', title)], [t('ctx.new_window'), k.win, () => openIn(href, 'window', title)]);
  if (did) items.push(null, [TAURI ? t('ctx.open_with') : t('ctx.download'), '', () => openIn(href, 'system')]);
  items.push(null, [t('ctx.copy_link'), '', () => copyToClipboard(absLink(href), t('toast.copied_link'))]);
  // ADR 0014: the same verb as MOD + middle click — never empty (element card, page, area fall back)
  if (zw.wiki) items.push([t('ctx.wiki_explain'), `${MOD}+Mittelklick`, () => zw.wiki.explain(el)]);
  const pin = slotOfHref(href, title);   // ADR 0010 amendment 6: anything with an address can be pinned
  if (pin) items.push(null, [isSidePinned(pin) ? t('widget.side_unpin') : t('widget.side_pin'), '', () => toggleSide(pin)]);
  const rec = ctxRecord(el);   // Delete = the kernel soft delete (trash), undo toast like the bulk trash; always last
  if (rec) items.push(null, [t('ctx.delete'), '', () => ctxDelete(rec), 'danger']);
  const p = pop(el, p => {
    p.classList.add('ctx'); p.dataset.kind = 'ctx'; p.setAttribute('role', 'menu');
    for (const it of items) {
      if (!it) { p.append(h('div', { class: 'sep' })); continue; }
      const [label, hint, run, cls] = it;
      p.append(h('button', { class: `mi ${cls || ''}`, type: 'button', role: 'menuitem', onclick: ev => { ev.stopPropagation(); closePop(); run(); } },
        h('span', {}, label), hint ? h('span', { class: 'kb' }, hint) : null));
    }
    p.addEventListener('keydown', ev => {
      if (ev.key !== 'ArrowDown' && ev.key !== 'ArrowUp') return;
      ev.preventDefault();
      const bs = [...p.querySelectorAll('.mi')], i = bs.indexOf(document.activeElement);
      bs[(i + (ev.key === 'ArrowDown' ? 1 : -1) + bs.length) % bs.length].focus();
    });
  }, false, { x, y });
  p.querySelector('.mi')?.focus({ preventScroll: true });
}
document.addEventListener('contextmenu', e => {
  if (e.shiftKey || justDragged() || noOpenTarget(e.target) || openEditor) return;
  const door = e.target.closest('[data-door]');
  if (door) { e.preventDefault(); e.stopPropagation(); doorSettings(door.dataset.door); return; }
  const hit = e.target.closest('[data-href]') || (ctxRecord(e.target) && e.target.closest('[data-id]'));
  const el = hit && (hit.dataset.href || ctxRecord(hit)) ? hit : e.target.closest('#title'); if (!el) return;
  const s = getSelection();
  if (s && !s.isCollapsed && s.toString().trim() && el.contains(s.anchorNode)) return;   // keep native "Copy"
  e.preventDefault(); e.stopPropagation();
  if (el.id === 'title') ctxMenu(el, e.clientX, e.clientY, baseHash(), titleText());   // the page shown (no address of its own)
  else ctxMenu(el, e.clientX, e.clientY);
}, true);

const WT_MAX = 20;
const WT = { tabs: [], active: null, seq: 0, insFrom: null, insAfter: null, timer: 0, sent: '' };
let wtDrag = null, wtT = 0;
function wtInit() {
  const fresh = /&wt=new$/.test(location.hash);
  if (fresh) history.replaceState(history.state, '', location.hash.replace(/(&ws=\d+x\d+)?&wt=new$/, ''));   // the kind survives in sessionStorage (boot)
  let saved = null, fromPrefs = false;
  if (!fresh && !S.win) { try { saved = JSON.parse(sessionStorage.getItem('zw-worktabs') || 'null'); } catch { saved = null; } }
  const bare = !location.hash || location.hash === '#' || location.hash === '#start';
  if (!saved && !fresh && bare && M.me?.prefs?.worktabs?.tabs?.length > 1) { saved = M.me.prefs.worktabs; fromPrefs = true; }
  if (saved?.tabs?.length) {
    WT.tabs = saved.tabs.slice(0, WT_MAX).map(t => ({ href: t.href || '#start', title: t.title || '', icon: t.icon || '', top: t.top || 0, id: ++WT.seq }));
    const a = WT.tabs[Math.min(saved.active || 0, WT.tabs.length - 1)]; WT.active = a.id;
    if (fromPrefs) history.replaceState(null, '', a.href); else if (location.hash) a.href = location.hash;   // reload: the URL is the truth
  } else { WT.tabs = [{ id: ++WT.seq, href: location.hash, title: '', icon: '', top: 0 }]; WT.active = WT.seq; }
  winAt = location.hash;
  for (const m of ['pushState', 'replaceState']) { const o = history[m].bind(history); history[m] = (...a) => { o(...a); winAt = location.hash; wtSoon(); }; }
  addEventListener('hashchange', wtSoon); addEventListener('popstate', wtSoon);
  wtRender();
}
function wtSoon() { clearTimeout(wtT); wtT = setTimeout(wtSync, 30); }
/** The tab's title + own icon; a tab whose address names a door wears that door's icon instead (wtKey), so only a
 *  document (no door) keeps one of its own. */
function wtDescribe() {
  if (S.detail) { const e = ENT(S.detail.entity); return { title: S.detail.row?.title || `${e.singular} #${S.detail.id}`, icon: '' }; }
  if (S.start) return { title: t('start'), icon: '' };
  if (S.hist) return { title: t('history'), icon: '' };
  if (S.doc) return { title: S.doc.name, icon: '📄' };
  if (S.review) return { title: zw.pages[S.page]?.title || '', icon: '' };
  const e = ENT(S.entity), v = curView();
  return { title: e ? (v ? `${e.label} · ${v.name}` : e.label) : M?.app?.name || '', icon: '' };
}
/** The door a work tab's address belongs to (the record's entity, the view's entity, the page, Start, History,
 *  the Wiki) — the tab wears its icon; null = no door (a document, an empty address). Restored tab sets of older
 *  builds carry a glyph string in `icon`: the address wins over it. */
function wtKey(href) {
  const q = new URLSearchParams((href || '').slice(1));
  if (q.has('wiki')) return 'wiki';
  if (q.has('doc')) return null;
  const ek = q.get('re') || q.get('e');
  return ENT(ek) ? ek : pageOf(href);
}
function wtSync() {
  const t = WT.tabs.find(x => x.id === WT.active); if (!t) return;
  t.href = location.hash || `#e=${S.entity}`;
  Object.assign(t, wtDescribe());
  wtSave(); wtRender(); pinsOn();
}
function wtSave() {
  if (S.win) return;   // utility window: no work tabs — never overwrite the remembered tab set
  const data = { tabs: WT.tabs.map(({ href, title, icon, top }) => ({ href, title, icon, top })), active: Math.max(0, WT.tabs.findIndex(x => x.id === WT.active)) };
  try { sessionStorage.setItem('zw-worktabs', JSON.stringify(data)); } catch { /* private mode */ }
  // per user: only a real tab set (≥ 2) is remembered — a one-tab user keeps today's start behaviour
  const pref = data.tabs.length > 1 ? data : null;
  clearTimeout(WT.timer);
  WT.timer = setTimeout(() => {
    const s = JSON.stringify(pref); if (s === WT.sent) return; WT.sent = s;
    ((M.me ||= {}).prefs ||= {}).worktabs = pref || undefined;
    api('/api/prefs/worktabs', { method: 'PUT', body: pref }).catch(() => {});
  }, 1000);
}
function wtScrollEl() { return S.detail ? $('#detail .db') : $('#view .tbl, #view .scroll'); }
function wtActivate(id) {
  if (id === WT.active) return;
  const cur = WT.tabs.find(x => x.id === WT.active), sc = wtScrollEl();
  if (cur && sc) cur.top = sc.scrollTop;
  const t = WT.tabs.find(x => x.id === id); if (!t) return;
  WT.active = id; wtSave(); wtRender();
  if (location.hash !== t.href) { zbKeep = true; location.replace(t.href || '#start'); }   // a replaced entry keeps its depth (zw.back)
  if (t.top) [250, 600, 1200].forEach(ms => setTimeout(() => { const el = WT.active === id && wtScrollEl(); if (el && el.scrollTop < t.top - 2) el.scrollTop = t.top; }, ms));
}
function wtAdd(href, title = '', activate = false) {
  if (WT.tabs.length >= WT_MAX) { toast(window.t('tabs.max', { n: WT_MAX }), 'warn'); return; }
  const q = new URLSearchParams(href.slice(1)), e = ENT(q.get('re') || q.get('e'));
  const start = href === '#start', doc = q.has('doc');
  const t = { id: ++WT.seq, href, title: title || (start ? window.t('start') : doc ? window.t('doc.default_name') : e?.label || window.t('tab')), icon: doc ? '📄' : '', top: 0 };
  let at = WT.tabs.findIndex(x => x.id === WT.active) + 1;   // after the opener; repeated opens keep their order
  if (WT.insFrom === WT.active) { const j = WT.tabs.findIndex(x => x.id === WT.insAfter); if (j >= 0) at = j + 1; }
  WT.tabs.splice(at, 0, t); WT.insFrom = WT.active; WT.insAfter = t.id;
  if (activate) wtActivate(t.id); else { wtSave(); wtRender(); }
}
function wtNew() { wtAdd(hasStart() ? '#start' : `#e=${S.entity}`, '', true); }
function wtClose(id) {
  if (WT.tabs.length < 2) return;
  const i = WT.tabs.findIndex(x => x.id === id); if (i < 0) return;
  WT.tabs.splice(i, 1);
  if (id === WT.active) { const n = WT.tabs[Math.min(i, WT.tabs.length - 1)]; WT.active = null; wtActivate(n.id); }
  else { wtSave(); wtRender(); }
}
function wtStep(d) { const i = WT.tabs.findIndex(x => x.id === WT.active), n = WT.tabs.length; wtActivate(WT.tabs[(i + d + n) % n].id); }
function wtJump(k) { const t = k === 9 ? WT.tabs[WT.tabs.length - 1] : WT.tabs[k - 1]; if (t) wtActivate(t.id); }
function wtMove(from, to) {
  const i = WT.tabs.findIndex(x => x.id === from), j = WT.tabs.findIndex(x => x.id === to); if (i < 0 || j < 0 || i === j) return;
  const [t] = WT.tabs.splice(i, 1); WT.tabs.splice(j, 0, t); wtSave(); wtRender();
}
function wtRender() {
  const s = $('#wtabs'); if (!s) return;
  s.hidden = !!S.win; s.innerHTML = '';   // always shown (also with one tab) — only utility windows run tab-less (ADR 0029)
  // Deliberate (ADR 0012 §3, amended 2026-11-24; ADR 0029): every utility window (`&wt=new`) is tab-less by
  // design, and inside one openIn converts 'tab' → 'window'. Do NOT "fix" that case — every tab opened by
  // Shift+click elsewhere in the app lands in a normal window and shows up here.
  document.body.classList.toggle('has-wt', !s.hidden);
  if (s.hidden) return;
  requestAnimationFrame(() => document.body.style.setProperty('--wt-h', s.offsetHeight + 'px'));
  for (const t of WT.tabs) {
    const k = wtKey(t.href), el = h('div', { class: `wt ${t.id === WT.active ? 'on' : ''}`, draggable: 'true', title: t.title,
      onclick: ev => { if (!ev.target.closest('.x')) wtActivate(t.id); },
      onauxclick: ev => { if (ev.button === 1) { ev.preventDefault(); wtClose(t.id); } } },
      k ? icoEl(k, undefined, 'ic') : h('span', { class: 'ic' }, t.icon || ''), h('span', { class: 'nm' }, t.title || '…'),
      WT.tabs.length < 2 ? null : h('button', { class: 'x', title: window.t('tabs.close') + (TAURI ? ` (${zw.keys.display('tabs.close')})` : ''), onclick: ev => { ev.stopPropagation(); wtClose(t.id); } }, '✕'));
    labelDrag(el, () => { wtDrag = t.id; });
    el.addEventListener('dragend', () => { wtDrag = null; $$('#wtabs .dropat').forEach(x => x.classList.remove('dropat')); });
    el.addEventListener('dragenter', e => { if (wtDrag != null) e.preventDefault(); });
    el.addEventListener('dragover', e => { if (wtDrag != null && wtDrag !== t.id) { e.preventDefault(); el.classList.add('dropat'); } });
    el.addEventListener('dragleave', () => el.classList.remove('dropat'));
    el.addEventListener('drop', e => { e.preventDefault(); el.classList.remove('dropat'); const from = wtDrag; wtDrag = null; if (from != null) wtMove(from, t.id); });
    s.append(el);
  }
  s.append(h('div', { class: 'wplus', title: t('tabs.new') + (TAURI ? ` (${zw.keys.display('tabs.new')})` : ''), onclick: wtNew }, '+'));
}

document.addEventListener('click', e => {
  const c = e.target.closest('.chip.rel');
  if (c) { e.stopPropagation(); openDetail(c.dataset.e, +c.dataset.id, false, wtLabel(c), { chain: !!c.closest('#detail') }); }   // a chip inside the detail extends the record chain (ADR 0015)
}, true);

/* ── boot ────────────────────────────────────────────────────────────── */
async function boot() {
  const bootHash = location.hash;
  const bootTrail = history.state?.trail;   // reload: the record chain (ADR 0015) — renderTabs may push a fresh entry before the detail opens
  swInit();
  try { M = await api('/api/meta', { swr: applyMeta }); }   // stale-first from the offline cache, swapped when fresh differs
  catch (e) { if (!e.offline) throw e; $('#view').replaceChildren(h('div', { class: 'empty-state' }, e.message)); return; }   // offline before anything was cached
  S.lang = M.lang || document.documentElement.lang || 'de';
  // static chrome of index.html that was rendered before /api/meta (data-t elements, ADR 0018)
  for (const el of document.querySelectorAll('[data-t]')) {
    const vars = el.dataset.tVars ? JSON.parse(el.dataset.tVars) : undefined;
    const s = t(el.dataset.t, vars);
    if (el.dataset.tAttr) el.setAttribute(el.dataset.tAttr, s); else el.textContent = s;
  }
  // {kb} in static chrome is not static (ADR 0020 §7): the search placeholder's combo comes from the registry
  { const qsi = $('#qsi'); if (qsi) qsi.placeholder = t('search.placeholder', { kb: zw.keys.display('search.open') }); }
  // module scripts (/modules.js) come after this file: wait until every script ran before the first render
  if (document.readyState === 'loading') await new Promise(r => document.addEventListener('DOMContentLoaded', r, { once: true }));
  if (!ENT(S.entity)) S.entity = ENT(M.app?.home) ? M.app.home : M.entities[0].key;
  /* Window kind (ADR 0029), decided once here. A fresh window opened by openIn(…,'window') carries `&wt=new`:
     + row= → record window (0.11.4, only the detail), anything else (the wiki too, ADR 0045) → page window
     (#top/#bar/#view of that page, no nav/work tabs/quickbar). wtInit strips the flag, so the kind is
     kept in sessionStorage (per window) and a reload stays the same kind. No flag + nothing stored = base window. */
  const fresh = /&wt=new$/.test(bootHash);
  let kind = fresh ? (/(^#|&)form=/.test(bootHash) ? 'form' : /(^#|&)row=\d+/.test(bootHash) ? 'record' : 'page') : null;
  if (!fresh) { try { kind = sessionStorage.getItem('zw-win'); } catch { kind = null; } if (!['page', 'record', 'form'].includes(kind)) kind = null; }
  try { if (kind) sessionStorage.setItem('zw-win', kind); else sessionStorage.removeItem('zw-win'); } catch { /* private mode */ }
  if (kind) {
    S.win = { kind, shown: !fresh && !!history.state?.zwd, key: '' };
    document.body.classList.add('util-window');
    if (kind === 'record') document.body.classList.add('record-window');
    if (kind === 'form') document.body.classList.add('form-window');
  }
  wtInit();
  if (S.win) S.win.key = winKey(location.hash);
  if (!S.win) renderSide();
  if (!S.win) zw.q?.paint();   // quickbar strip (ADR 0011 C1)
  navHeight();
  let v = new URLSearchParams(location.hash.slice(1));
  // a wiki address in the base window (typed, a restored work tab) opens the wiki's own window; this one goes home (ADR 0045 §6)
  if (!S.win && v.has('wiki')) { openIn(location.hash, 'window'); history.replaceState(null, '', location.pathname + location.search); v = new URLSearchParams(''); }
  if (v.get('e') && ENT(v.get('e'))) S.entity = v.get('e');
  const pg = pageOf(location.hash);
  if (S.win?.kind === 'form') formWindow(v);   // ADR 0033: only the form
  else if (detailWin()) { /* no page under the record: no table load, no sidebar */ }
  else if (pg === 'history') showHistory();
  else if (zw.pages[pg]) zw.pages[pg].show();
  else if (v.get('doc')) showDoc();
  else if (pg === 'start' || (!v.get('e') && hasStart())) showStart();
  else selectEntity(S.entity, v.get('v') ? +v.get('v') : null);
  if (v.get('row')) openDetailPanel(v.get('re') || S.entity, +v.get('row'), false, { trail: bootTrail, swr: true });   // boot (incl. a new window's own row) stays panel
  sse();
  $('#back').addEventListener('click', () => zw.back()); zbPaint();   // the page header's ← (index.html #top, ADR 0045 §4)
  appKeys(); xrayKeys();
  $('#menu').addEventListener('click', () => $('#side').classList.toggle('open'));
  // Mobile drawer: a tap outside the open #side closes it. The ☰ is excluded (its own handler
  // toggles), taps inside #side are the drawer's own business (nav items close it). No scrim:
  // the tap still reaches what sits under the drawer, exactly as it did before.
  document.addEventListener('click', e => {
    const side = $('#side');
    if (!side?.classList.contains('open')) return;
    if (side.contains(e.target) || e.target.closest?.('#menu')) return;
    side.classList.remove('open');
  });
  $('#gear').addEventListener('click', e => viewSettings(e.currentTarget));
  $('#peekbg').addEventListener('click', leaveDetail);
  new ResizeObserver(() => requestAnimationFrame(fitTabs)).observe($('#top'));
  addEventListener('hashchange', () => {
    // page window (ADR 0029 §3): a hash change to another page/entity is not applied here — it opens its own window
    // and this window keeps its address (openIn already routes clicks; this catches direct location.hash writes);
    // the base window does the same with a wiki address (ADR 0045 §6)
    const away = S.win ? (S.win.kind === 'page' || S.win.kind === 'form') && leavesWin(location.hash) : /(^#|&)wiki=/.test(location.hash);
    if (location.hash && away) {
      const to = location.hash; history.replaceState(history.state, '', winAt || (S.win ? `#${S.win.key}` : baseHash())); openIn(to, 'window'); return;
    }
    winAt = location.hash;
    const q = new URLSearchParams(location.hash.slice(1));
    if (q.get('doc')) { showDoc(); return; }
    const pg = pageOf(location.hash);
    if (pg) {
      if (pg === 'start' && !S.start) showStart();
      else if (pg === 'history' && !S.hist) showHistory();
      else if (zw.pages[pg] && !(S.review && !S.start && !S.hist && !S.doc && S.page === pg)) zw.pages[pg].show();
      const r = +q.get('row');
      if (r && q.get('re') && (!S.detail || S.detail.id !== r)) openDetailPanel(q.get('re'), r);   // hash navigation renders in place
      else if (!r && S.detail) closeDetail();
      return;
    }
    const e = q.get('e'), vid = +q.get('v') || null;
    if (!detailWin() && e && ENT(e) && (e !== S.entity || (vid && vid !== S.viewId) || S.review)) { S.review = false; dirty = false; selectEntity(e, vid); }
    const row = +q.get('row');
    if (row && (!S.detail || S.detail.id !== row)) openDetailPanel(q.get('re') || S.entity, row);   // hash navigation renders in place
    else if (!row && S.detail) { if (detailWin()) closeRecWin(); else closeDetail(); }
  });
  $('#filepick').addEventListener('change', e => { if (S.detail) upload(S.detail.entity, S.detail.id, e.target.files); e.target.value = ''; });
  booted = true; bootSwr = false; paintOffline();
  warmUp();
}

/** Header layout: the nav bar's height as --nav-h, so a full/side record detail starts below it (ADR 0029 §5).
 *  0 in the sidebar layout, in a utility window and when the nav is a fixed mobile drawer. */
let winAt = '';
function navHeight() {
  const side = $('#side'); if (!side) return;
  const on = document.body.dataset.layout === 'header' && !S.win && getComputedStyle(side).position !== 'fixed';
  document.documentElement.style.setProperty('--nav-h', (on ? side.offsetHeight : 0) + 'px');
  if (!navHeight.ro) { navHeight.ro = new ResizeObserver(() => navHeight()); navHeight.ro.observe(side); }
}
/** Home = Start when the app's home is Start (AppSpec.home = HOME_ID) or the user has slots, else the app's home
 *  entity (AppSpec.home). One rule for the app-name link, the Start nav entry and a quickbar `module` slot with id
 *  HOME_ID (pipette over either picks up `qHome()`). */
const HOME_ID = 'start';
const hasStart = () => M?.app?.home === HOME_ID || startSlots().length > 0;
function goHome() { $('#side').classList.remove('open'); if (hasStart()) showStart(); else { S.review = false; selectEntity(ENT(M.app?.home) ? M.app.home : M.entities[0].key); } }
const qHome = () => qPay({ k: 'module', id: HOME_ID, t: t('start') });
/* .lbl wraps every #side nav label: the header layout renders the bar icon-only (CSS hides .lbl there);
   the name stays on the element via data-title for the hover card (ADR 0020 §3a/§3d). Sidebar keeps labels. */
const navLbl = s => h('span', { class: 'lbl' }, s);
/* Door icons: ONE path for every surface that shows a door (an entity, a module page, Start, a kernel door) —
   header nav, quickbar slots, pipette ghost (2026-12-03), and the page title, work tabs, crumbs, the detail's kind
   label, Start cards and sidebar pins, ⌘O hits, hover-card heads, corner tools, the wiki's entity/module entries,
   history lines, document chips, the gallery's no-cover placeholder and the module bar buttons (doorBtn) (2026-12-04).
   A module sets zw.navIcons[key] = <image url|data-uri> (key = entity key, page id, 'home' for Start, or a kernel
   door: 'wiki', 'history', 'search') or { still, gif } for an animated icon — the still (first frame) shows at rest,
   the gif runs only while the image is hovered (re-assigning src restarts it at frame 1 and leaving resets the
   still). In the header layout the image replaces the glyph on every surface; the sidebar layout keeps the glyph on
   every surface. An icon uploaded in the door's settings overlay (/api/meta.door_settings[key].icon, doorSettings)
   beats both, in every layout. The glyph has one source too: the entity's registry icon, else the page's zw.pages
   icon. A module page that only opens an entity declares zw.pages[id].entity = <entity key> and wears that entity's
   icon. Never write a door's glyph into a label string — render icoEl(key) next to the plain label. `id` = a `module`
   payload id (HOME_ID for Start). Sizing: .ico-img in app.css (one text line by default, per-surface rules),
   quickbar.css (slots, ghost). */
const KERNEL_GLYPH = { wiki: '📖', history: '↺', search: '⌕' };
const doorKey = id => ENT(id) ? id : zw.pages[id]?.entity || id;
/** The key a door's icon is stored under (zw.navIcons, door_settings): 'home' for Start, else doorKey. */
const iconKey = id => id === HOME_ID ? 'home' : doorKey(id);
const navImg = id => {
  const k = iconKey(id), up = M?.door_settings?.[k]?.icon;
  return up ? `/f/${up}` : document.body.dataset.layout === 'header' ? zw.navIcons?.[k] : null;
};
/** The glyph of a door: Start's house, else the entity's or module page's icon, else a kernel door's. */
const modGlyph = id => id === HOME_ID ? h('span', { html: HOME_SVG }) : ENT(doorKey(id))?.icon || zw.pages[id]?.icon || KERNEL_GLYPH[id] || '';
/** The label of a door: the entity's label, else the module page's title. */
const doorLabel = id => id === HOME_ID ? t('start') : ENT(id)?.label || zw.pages[id]?.title || id;
const icoEl = (id, glyph = modGlyph(id), cls = 'ico') => {
  const v = navImg(id);
  if (!v) return h('span', { class: cls }, glyph);
  const anim = typeof v === 'object' && v.gif;
  const img = h('img', { class: 'ico-img', src: anim ? v.still : v, alt: '' });
  if (anim) {
    const play = () => { img.src = v.gif; }, rest = () => { img.src = v.still; };
    img.addEventListener('pointerenter', play);
    img.addEventListener('pointerleave', rest);
  }
  return h('span', { class: cls }, img);
};
/** The door a wiki entry stands for ('entity:<key>' / 'module:<id>' → its key), else null. */
const wikiDoor = ref => { const m = /^(entity|module):(.+)$/.exec(ref || ''); return m ? m[2] : null; };
/** Wiki entry → pipette payload. An entry that IS a door (an entity's view, a module page) grabs that door exactly as its
 *  nav entry does (`@<app>/<entity>`, `@<app>/page:<id>`); any other entry grabs the wiki page itself (`k: 'wiki'` →
 *  `@<app>/wiki:<key> "name"`). Name: the wiki index's, else `name`, else the key. Empty key (the index) → null. */
function wikiPay(key, name) {
  if (!key) return null;
  const d = wikiDoor(key);
  if (d && key.startsWith('entity:') && ENT(d)) return { k: 'module', id: d, t: ENT(d).label };
  if (d && key.startsWith('module:') && zw.pages[d]) return { k: 'module', id: d, t: zw.pages[d].title || d };
  return { k: 'wiki', key, t: zw.wiki?.state?.idx?.find(e => e.key === key)?.name || name || key };
}
/** The page header (#title): the door's icon + text (default: the door's label), its Alt-View MCP tag, then the page
 *  crumbs. A utility window is named after its page. */
function pageTitle(key, text = doorLabel(key)) {
  const tag = mcpTag(key);
  pageTitle.key = key;   // repaintDoors swaps the icon when the door's settings change
  $('#title').replaceChildren(icoEl(key, undefined, 'dico'), text, ...(tag ? [tag] : []));
  renderCrumbs();
  if (S.win) document.title = `${text} · ${M.app?.name || ''}`;
}
/** Alt-View tag of a door's MCP reach (`/api/meta.mcp`, derived from the MCP binary's modules): `MCP+` = its module
 *  has own MCP tools, `MCP` = only the generic tools (find/get/create/update) reach it. A page answers for its module:
 *  `zw.pages[key].module`, else the page key itself. */
function mcpTag(key) {
  const lvl = ENT(key) ? M.mcp?.entities?.[key] : M.mcp?.modules?.[zw.pages[key]?.module || key];
  return lvl ? h('span', { class: 'mcp-tag xr-only', 'data-mcp': lvl, title: t(`mcp.${lvl}`) }, lvl === 'plus' ? 'MCP+' : 'MCP') : null;
}
/** A module bar button to another door of the app (ADR 0025 §4 sub-surface glue: an entity or a module page) —
 *  the door's icon + label, its address in data-href. `mark` = the module's guard attribute (`data-<module>`),
 *  label defaults to the door's own label. */
function doorBtn(key, mark, title, label = doorLabel(key)) {
  const pg = !ENT(key) && zw.pages[key], href = pg ? `#${key}` : `#e=${key}`;
  return h('button', { class: 'btn', [mark]: key, title, 'data-href': href, 'data-title': label, onclick: () => { if (pg) pg.show(); else { S.review = false; selectEntity(key); } } },
    icoEl(key, undefined, 'dico'), label);
}
function renderSide() {
  const side = $('#side');
  side.innerHTML = '';
  // the app name is the home link: Start when the app's home is Start or the user has slots, else the home entity
  const homeHref = hasStart() ? '#start' : `#e=${ENT(M.app?.home) ? M.app.home : M.entities[0]?.key}`;
  side.append(h('div', { class: 'brand' }, h('a', { class: 'bname', href: homeHref, 'data-href': homeHref, 'data-title': t('start'), title: t('start'), 'data-q': qHome(), onclick: e => { if (e.button || e.metaKey || e.ctrlKey || e.shiftKey) return; e.preventDefault(); goHome(); } }, `${M.app?.name || ''}`), h('span', { class: 'ver' }, `v${M.app_version || ''}`),
    h('button', { class: 'btn sm pull', title: t('side.reload_title', { kb: zw.keys.display('app.reload') }), 'aria-label': t('side.reload_aria'), onclick: () => location.reload() }, '⤓')));
  paintBusy(); paintOffline();
  if (hasStart()) side.append(h('div', { class: `nav home ${S.start ? 'on' : ''}`, 'data-href': '#start', 'data-door': HOME_ID, 'data-title': 'Start', 'data-q': qHome(), onclick: () => { showStart(); $('#side').classList.remove('open'); } }, icoEl(HOME_ID), navLbl(t('start'))));
  const pins = sideSlots().map((sl, i) => [sl, i, slotTarget(sl)]).filter(x => x[2]);   // i = index in the FULL list (drag)
  pins.forEach(([sl, i, t]) => {
    // no S.start reset here: each target leaves Start itself (selectEntity, page show(), hash routing), and a record
    // opens over the page shown — clearing it first gave a record opened from Start the address '#undefined&re=…'
    // the hover names the pin (the header layout shows the icon only), then where it lives
    const el = h('div', { class: 'nav pin', draggable: 'true', 'data-slot': `${sl.kind}:${sl.id}`, 'data-href': t.href, 'data-title': t.title, title: t.sub ? `${t.title} · ${t.sub}` : t.title, onclick: () => { t.go(); $('#side').classList.remove('open'); } }, t.key ? icoEl(t.key) : h('span', {}, t.icon), h('span', { class: 'pnm lbl' }, t.title));
    pinDrag(el, i); side.append(el);
  });
  pinsOn();
  if (pins.length) side.append(h('div', { class: 'sep' }));
  const header = M.app?.layout === 'header';
  // nav = entity keys; in an app's nav list a module page id (zw.pages, e.g. '#queue') is a page link
  const main = (M.app?.nav || []).filter(k => ENT(k) || zw.pages[k]);
  // Header layout with Start as home (Philip, 2026-12-14): the bar keeps brand + Start + the user's pins —
  // the doors live on Start's Modules row (the same `nav` list), so no door icons follow the pins' separator.
  const barDoors = !(header && M.app?.home === HOME_ID);
  // nav = front doors only (ADR 0025 §3), in both layouts: an entity outside AppSpec.nav is a module's
  // sub-surface, reached through its module's bar button — never a nav sibling. An app lists every real front door.
  const rest = [];
  const close = () => $('#side').classList.remove('open');
  const nav = k => {
    const pg = !ENT(k) && zw.pages[k];
    if (pg) return h('div', { class: `nav ${S.review && S.page === k && !S.start && !S.hist && !S.doc ? 'on' : ''}`, 'data-href': `#${k}`, 'data-door': k, 'data-wiki': `module:${k}`, 'data-title': pg.title, 'data-q': qPay({ k: 'module', id: k, t: pg.title }), onclick: () => { pg.show(); close(); } }, icoEl(k), navLbl(pg.title));
    const e = ENT(k); return h('div', { class: `nav ${S.entity === k && !S.review ? 'on' : ''}`, 'data-href': `#e=${k}`, 'data-door': k, 'data-title': e.label, 'data-q': qPay({ k: 'module', id: k, t: e.label }), onclick: () => { S.review = false; selectEntity(k); close(); } }, icoEl(k), navLbl(e.label));
  };
  if (barDoors) { main.forEach(k => side.append(nav(k))); side.append(h('div', { class: 'sep' })); }
  if (rest.length) { rest.forEach(k => side.append(nav(k))); side.append(h('div', { class: 'sep' })); }
  if (header) side.append(h('div', { class: 'grow' }));   // header bar: tools + menu sit at the right edge
  zwHook('side').forEach(el => side.append(el));
  side.append(h('div', { class: `nav xr-only ${S.hist ? 'on' : ''}`, 'data-href': '#history', 'data-title': t('history'), onclick: () => { showHistory(); close(); } }, icoEl('history'), navLbl(t('history'))));
  const wikiTitle = t('wiki.button_title', { app: M.app?.name || '' });
  const openWiki = () => { close(); zw.wiki?.open(null); };
  // 0.8.1: the button carries the wiki's address (Ctrl/⌘/middle/right click = window via the global listeners);
  // a plain click opens the wiki's own window after DBL_MS, so a double click opens one window, not two (ADR 0045 §6)
  const wikiClick = () => { clearTimeout(pendingOpen); pendingOpen = setTimeout(() => { pendingOpen = null; openWiki(); }, DBL_MS); };
  const wikiAttrs = { id: 'wikib', 'data-href': '#wiki=', 'data-title': 'Wiki', title: wikiTitle, 'aria-label': 'Wiki', onclick: wikiClick };
  // the Wiki is app-wide → global header, never #top (the view header holds only view-scoped controls)
  // corner on (ADR 0030): 📖, ⌕ and the footer live in #corner — no 📖/⌕ nav entry, no footer, no .htools
  const corner = cornerOn();
  if (!header && !corner) side.append(h('div', { class: 'nav', ...wikiAttrs }, icoEl('wiki'), navLbl('Wiki')));
  if (!corner) side.append(h('div', { class: 'nav', onclick: () => openQS() }, icoEl('search'), navLbl(t('search')), h('span', { class: 'n' }, zw.keys.display('search.open_alt'))));
  if (corner) { renderCorner(); return; }
  if (!header) { side.append(footBox()); return; }
  // header bar: the footer (user, font size, theme, sign out, module foot lines) behind one menu button
  const mb = h('button', { class: 'btn hmenu', title: t('menu'), 'aria-label': t('menu') }, '☰');
  mb.addEventListener('click', e => { e.stopPropagation(); if (openPop?._anchor === mb) { closePop(); return; } const p = pop(mb, p => p.append(footBox())); p.classList.add('hfoot'); const r = mb.getBoundingClientRect(); p.style.left = Math.max(4, r.right - p.offsetWidth) + 'px'; });
  // 📖 + ☰ share one right-edge group: on a narrow screen the bar scrolls sideways and this group stays pinned
  side.append(h('div', { class: 'htools' }, h('button', { class: 'btn', ...wikiAttrs }, icoEl('wiki', undefined, 'dico')), mb));
}
/** Font size S/M/L (per device) — the footer's row, and on its own the corner's F pop (ADR 0030). */
const fontRow = (label = true) => h('div', { class: 'fsz', title: t('side.font_size') }, label ? t('side.font') : null,
  ...['s', 'm', 'l'].map(k => h('button', { class: `btn sm${(localStorage.getItem('zw-fs') || 'l') === k ? ' on' : ''}`, 'data-fs': k, title: FS[k], onclick: () => setFontSize(k) }, k.toUpperCase())));
/** The settings footer: signed-in user, module foot lines, font size, Light/Dark, Sign out. The sidebar footer and the
 *  header ☰ pop add "All settings…" (`more`); the settings hub's General section shows it without. */
const footBox = (more = true) => h('div', { class: 'foot' },
  h('div', {}, t('side.signed_in', { user: M.user })),
  ...zwHook('foot'),
  fontRow(),
  h('div', { style: 'display:flex;gap:6px;flex-wrap:wrap' },
    more ? h('button', { class: 'btn sm', onclick: () => settingsOpen() }, t('settings.all')) : null,
    h('button', { class: 'btn sm', onclick: () => { const t = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark'; document.documentElement.dataset.theme = t; localStorage.setItem('zw-theme', t); } }, t('side.theme_toggle')),
    h('button', { class: 'btn sm', onclick: async () => { await api('/api/logout', { body: {} }).catch(() => {}); await wipeCaches(); location.href = '/login'; } }, t('side.logout'))));

/* ── corner panel (ADR 0030) ─────────────────────────────────────────────
   #corner: fixed top-right like #qbar at the bottom, app chrome of the base window only (ADR 0029). Gauges
   (zwHook('cornerGauges')) on top, tool buttons below — kernel 📖 (0) · ⌕ (5) · F (10) · ☰ (90) plus the modules'
   cornerTools() sorted by `order`. Tool buttons are built once (an open pop keeps its anchor); gauges are re-collected
   on every call (zw.corner.refresh() after a module's gauge set changed). It overlays the page (displaces nothing).
   Off per app (AppSpec.corner) and per user (AppSpec.corner_off): /api/meta.app.corner is already resolved for M.user. */
// desktop only (0.8.40): a wide screen with a fine hovering pointer — phones/tablets keep the header 📖 + ☰ instead
const CORNER_MQ = matchMedia('(min-width: 821px) and (hover: hover) and (pointer: fine)');
const cornerOn = () => !!M?.app?.corner && !S.win && CORNER_MQ.matches;
CORNER_MQ.addEventListener('change', () => { if (M && !S.win) { renderSide(); renderCorner(); navHeight(); } });   // renderCorner hides it when off
zw.corner.on = () => cornerOn();
const cornerRank = x => (x.kernel ? x.rank : x.order ?? 50);   // module tools sort by their `order` field (ADR 0030 hook contract)
function cornerPop(btn, build, cls) {
  if (openPop?._anchor === btn) { closePop(); return null; }
  const p = pop(btn, build); p.classList.add('cpop'); if (cls) p.classList.add(cls);
  const r = btn.getBoundingClientRect(); p.style.left = Math.max(4, r.right - p.offsetWidth) + 'px';
  return p;
}
function renderCorner() {
  const c = $('#corner'); if (!c) return;
  if (!cornerOn()) { c.hidden = true; document.body.classList.remove('corner-on'); cornerSize(); return; }
  c.hidden = false; document.body.classList.add('corner-on');
  const cg = $('.cg', c), ct = $('.ct', c), cx = $('.cx', c);
  cg.replaceChildren(...zwHook('cornerGauges').map(g => g?.el || g).filter(g => g?.nodeType));
  cg.hidden = !cg.children.length;
  if (!c.dataset.built) {
    c.dataset.built = '1';
    const wikiClick = () => { clearTimeout(pendingOpen); pendingOpen = setTimeout(() => { pendingOpen = null; zw.wiki?.open(null); }, DBL_MS); };
    const kernel = [
      { id: 'wiki', rank: 0, kernel: true, key: 'wiki', title: t('wiki.button_title', { app: M.app?.name || '' }), attrs: { id: 'wikib', 'data-href': '#wiki=', 'data-title': 'Wiki', 'aria-label': 'Wiki' }, onClick: wikiClick },
      { id: 'search', rank: 5, kernel: true, key: 'search', title: `${t('search')} (${zw.keys.display('search.open_alt')})`, onClick: () => openQS() },
      { id: 'font', rank: 10, kernel: true, icon: 'F', title: t('corner.font'), onClick: b => cornerPop(b, p => p.append(fontRow(false)), 'cfont') },
      { id: 'settings', rank: 90, kernel: true, icon: '☰', title: t('corner.settings'), onClick: () => settingsOpen() },
    ];
    const tools = [...kernel, ...zwHook('cornerTools')].filter(x => x && x.id && (x.icon || x.key)).sort((a, b) => cornerRank(a) - cornerRank(b));
    ct.replaceChildren(...tools.map(x => {
      const b = h('button', { class: 'cbtn', type: 'button', 'data-tool': x.id, title: x.title || null, 'aria-label': x.title || x.id, ...(x.attrs || {}) }, x.key ? icoEl(x.key, undefined, 'cic') : h('span', { class: 'cic' }, x.icon), x.badge?.el || null);
      b.addEventListener('click', e => { e.stopPropagation(); x.onClick?.(b, e); });
      if (x.onHover) {   // hover popover: open on enter; a grace closes it once the pointer leaves button AND popover
        b.dataset.hoverpop = '1';   // the click-swallow below must not eat this button's click (it navigates, not toggles)
        let ht = null;
        b.addEventListener('mouseenter', () => { clearTimeout(ht); x.onHover(b); });
        b.addEventListener('mouseleave', () => {
          clearTimeout(ht);
          ht = setTimeout(() => { if (openPop?._anchor === b) closePop(); }, 250);
          const p = openPop;
          if (p?._anchor === b) p.addEventListener('mouseenter', () => clearTimeout(ht), { once: true });
        });
      }
      b._door = x.key;   // cornerIcons() repaints the door icon in place (the buttons are built once)
      return b;
    }));
    let st = localStorage.getItem('zw-corner');
    if (st == null && innerWidth < 700) st = '0';   // narrow screens start folded (not remembered until toggled)
    c.classList.toggle('folded', st === '0');
    cx.addEventListener('click', () => { const f = !c.classList.contains('folded'); c.classList.toggle('folded', f); localStorage.setItem('zw-corner', f ? '0' : '1'); cornerFold(); });
    new ResizeObserver(() => cornerSize()).observe(c);
    addEventListener('resize', () => cornerSize());
  }
  cornerFold();
}
zw.corner.refresh = () => { if (M) renderCorner(); };
/** A door's icon changed (repaintDoors): the corner's tool buttons are built once, so swap their door icons in place. */
function cornerIcons() {
  for (const b of document.querySelectorAll('#corner .cbtn')) if (b._door) $('.cic', b)?.replaceWith(icoEl(b._door, undefined, 'cic'));
}
function cornerFold() {
  const c = $('#corner'), cx = $('.cx', c), f = c.classList.contains('folded');
  cx.title = t(f ? 'corner.expand' : 'corner.collapse'); cx.setAttribute('aria-label', cx.title);
  $('.cbody', c).hidden = f;   // folded → the toggle alone (gauges and tools both gone)
  cornerSize();
}
/** --corner-w / --corner-h = the panel's footprint from the top-right edge (0 while off or in a utility window) —
 *  informational only: the panel floats over the page and no kernel bar reserves room for it. */
function cornerSize() {
  const c = $('#corner'), root = document.documentElement.style;
  const r = c && !c.hidden ? c.getBoundingClientRect() : null;
  root.setProperty('--corner-w', (r && r.width ? Math.ceil(innerWidth - r.left + 6) : 0) + 'px');
  root.setProperty('--corner-h', (r && r.height ? Math.ceil(r.bottom) : 0) + 'px');
}

/* ── views ───────────────────────────────────────────────────────────── */
/* An entity's views: the viewer's private ones first (owner set, "Nur für mich", ADR 0010, tinted background),
   then the shared ones — positions are dense per scope, so the scopes never mix and a drag never crosses them.
   The shared order is the same for every user. */
const viewsOf = ek => M.views.filter(v => v.entity === ek).sort((a, b) => !!b.owner - !!a.owner || a.position - b.position || a.id - b.id);
/** Alt-View marker of a view's scope (tabs, N weitere ▾, ⚙ → Alle Ansichten). */
const scopeTag = v => h('span', { class: `xr-only xr-key xr-scope ${v.owner ? 'priv' : ''}` }, v.owner ? t('scope.private') : t('scope.shared'));
const sameScope = (a, b) => !!a?.owner === !!b?.owner;
const sharedCount = ek => viewsOf(ek).filter(v => !v.owner).length;
/** The view an entity opens with: `viewId`, else the one last open here, else the first shared one. */
function pickView(ek, viewId) {
  const vs = viewsOf(ek), remembered = +localStorage.getItem(`zw-view-${ek}`);
  return vs.find(v => v.id === viewId) || vs.find(v => v.id === remembered) || vs.find(v => !v.owner) || vs[0];
}
function selectEntity(ek, viewId) {
  S.entity = ek; localStorage.setItem('zw-entity', ek); S.start = false; S.hist = false; S.doc = null;
  S.sel.clear(); S.trash = false; S.search = '';
  const v = pickView(ek, viewId);
  S.viewId = v?.id ?? null;
  S.cfg = structuredClone(v?.config || {});
  S.hsort = null;            // a header-click sort lives only while this view stays open
  S.vtype = v?.type || 'table';
  dirty = false; S.collapsed.clear();
  if (openPop) closePop();
  if (S.detail || $('#detail').classList.contains('open')) closeDetail();
  renderSide(); renderTabs(); renderBar(); load();
}
function curView() { return M.views.find(v => v.id === S.viewId); }
const VICON = { table: '▦', gallery: '▣', board: '▥', list: '☰', chart: '▤' };
function renderTabs() {
  pageTitle(S.entity);
  $('#gear').hidden = false;
  const tabs = $('#tabs'); tabs.innerHTML = '';
  for (const v of viewsOf(S.entity)) {
    const t = h('div', { class: `tab ${v.id === S.viewId ? 'on' : ''} ${v.owner ? 'priv' : ''}`, 'data-id': v.id, 'data-href': `#e=${S.entity}&v=${v.id}`, 'data-title': `${ENT(S.entity).label} · ${v.name}`, 'data-q': qPay({ k: 'view', id: v.id, t: v.name }), draggable: 'true', title: (v.note || v.name) + (v.owner ? ' · ' + window.t('view.only_mine') : ''), onclick: () => selectEntity(S.entity, v.id), ondblclick: () => editView(v), oncontextmenu: e => { e.preventDefault(); editView(v); } },
      h('span', { class: 'ty' }, VICON[v.type] || '▦'), h('span', { class: 'nm' }, v.name), scopeTag(v));
    // drag a tab onto another to move it there (index in a JS variable — WebKitGTK ignores custom dataTransfer types)
    labelDrag(t, () => { dragView = v.id; });
    t.addEventListener('dragend', () => { dragView = null; $$('#tabs .tab.dropat').forEach(x => x.classList.remove('dropat')); });
    t.addEventListener('dragenter', e => { if (dragView != null) e.preventDefault(); });
    t.addEventListener('dragover', e => { if (dragView != null && dragView !== v.id && sameScope(M.views.find(x => x.id === dragView), v)) { e.preventDefault(); t.classList.add('dropat'); } });
    t.addEventListener('dragleave', () => t.classList.remove('dropat'));
    t.addEventListener('drop', e => { e.preventDefault(); t.classList.remove('dropat'); const from = dragView; dragView = null; if (from != null) moveView(from, v.id); });
    tabs.append(t);
  }
  tabs.append(h('div', { class: 'tab more', title: window.t('view.more'), onclick: e => moreTabsPop(e.currentTarget) }));
  tabs.append(h('div', { class: 'tab plus', title: window.t('view.new'), onclick: newView }, '+'));
  fitTabs();
  const want = `e=${S.entity}&v=${S.viewId ?? ''}`;
  if (location.hash.slice(1) !== want) location.hash = want;
}
/** Show as many tabs as fit; the rest go behind "N weitere ▾". The active tab is always shown. */
function fitTabs() {
  const tabs = $('#tabs'); const more = $('.tab.more', tabs), plus = $('.tab.plus', tabs);
  if (!more || S.review) return;
  const all = $$('.tab[data-id]', tabs);
  all.forEach(t => { t.hidden = false; t.style.maxWidth = ''; });
  more.hidden = false; more.textContent = t('view.more_tabs', { n: all.length });
  const avail = tabs.clientWidth, GAP = 2;
  const w = all.map(t => t.offsetWidth + GAP);
  const on = all.findIndex(t => t.classList.contains('on'));
  let shown = new Set(all.keys()); let compact = false;
  if (w.reduce((a, b) => a + b, 0) + plus.offsetWidth > avail) {
    let room = avail - plus.offsetWidth - more.offsetWidth - 2 * GAP;
    // phone width: "N weitere ▾" leaves too little for the active tab → short label "+N ▾"
    if (room < 120) { compact = true; more.textContent = t('view.more_compact', { n: all.length }); room = avail - plus.offsetWidth - more.offsetWidth - 2 * GAP; }
    shown = new Set(); let used = 0;
    if (on >= 0) { shown.add(on); used += w[on]; if (w[on] > room) { all[on].style.maxWidth = Math.max(40, room - GAP) + 'px'; used = room; } }
    for (let i = 0; i < all.length; i++) { if (i === on) continue; if (used + w[i] > room) break; shown.add(i); used += w[i]; }
  }
  all.forEach((t, i) => { t.hidden = !shown.has(i); });
  const n = all.length - shown.size;
  more.hidden = n === 0; more.textContent = compact ? t('view.more_compact', { n }) : t('view.more_tabs', { n });
  more.title = t('view.more_n', { n });
}
/** The views behind "N weitere ▾": click opens; drag (⋮⋮) onto another row or onto a visible tab moves it
 *  (same scope only); ✕ deletes (one undo step). */
function moreTabsPop(anchor) {
  if (openPop?.dataset.kind === 'more') { closePop(); return; }
  const build = p => {
    p.innerHTML = '';
    const hiddenIds = new Set($$('#tabs .tab[data-id][hidden]').map(t => +t.dataset.id));
    p.append(h('div', { class: 'h' }, t('view.more')));
    for (const v of viewsOf(S.entity).filter(v => hiddenIds.has(v.id))) {
      const row = h('div', { class: `colrow vrow ${v.owner ? 'priv' : ''}`, draggable: 'true', 'data-id': v.id, oncontextmenu: e => { e.preventDefault(); closePop(); editView(v); }, title: (v.note || v.name) + (v.owner ? ' · ' + window.t('view.only_mine') : '') },
        h('span', { class: 'grip muted' }, '⋮⋮'), h('span', { class: 'muted' }, VICON[v.type] || '▦'),
        h('span', { class: 'grow vlink', onclick: () => { closePop(); selectEntity(S.entity, v.id); } }, v.name), scopeTag(v),
        v.owner || sharedCount(S.entity) > 1 ? h('button', { class: 'btn sm danger', title: window.t('view.delete_title'), onclick: ev => { ev.stopPropagation(); closePop(); deleteView(v); } }, '✕') : null);
      labelDrag(row, () => { dragView = v.id; });
      row.addEventListener('dragend', () => { dragView = null; $$('.dropat').forEach(x => x.classList.remove('dropat')); });
      row.addEventListener('dragenter', e => { if (dragView != null) e.preventDefault(); });
      row.addEventListener('dragover', e => { if (dragView != null && dragView !== v.id && sameScope(M.views.find(x => x.id === dragView), v)) { e.preventDefault(); row.classList.add('dropat'); } });
      row.addEventListener('dragleave', () => row.classList.remove('dropat'));
      row.addEventListener('drop', e => { e.preventDefault(); const from = dragView; dragView = null; if (from != null) moveView(from, v.id); });
      p.append(row);
    }
  };
  const p = pop(anchor, build);
  p.dataset.kind = 'more'; p._redraw = () => build(p);   // a reorder redraws the open list instead of closing it
}
let dragView = null;
/* Drag guard (0.10.15), for EVERY drag in the app (tabs, view lists, columns, properties, images, Start cards) and the
   column resize: WebKitGTK delivers a click (and sometimes a mousedown) right after the drop / mouseup — it opened
   the dropped-on view and closed the dropdown. For 350 ms after any dragend / resize end those are swallowed. */
let dragEndAt = 0;
const justDragged = () => Date.now() - dragEndAt < 350;
document.addEventListener('dragend', () => { dragEndAt = Date.now(); }, true);
document.addEventListener('drop', () => { dragEndAt = Date.now(); }, true);
document.addEventListener('click', e => { if (justDragged()) { e.stopPropagation(); e.preventDefault(); } }, true);
/* Text drags (view tabs, ⚙ view list) in WebKitGTK, same fixes as the product-image reorder (0.9.8/0.9.10):
   a drag without dataTransfer data never delivers 'drop', and the default drag picture is oversized. So:
   setData('text/plain', '') + effectAllowed 'move', and a small pill picture pre-rendered on hover
   (dragstart cannot wait for an image to decode) passed to setDragImage. */
function labelDragIcon(el) {
  if (el._dragIcon) return;
  const r = el.getBoundingClientRect(); if (!r.width) return;
  const cs = getComputedStyle(el), root = getComputedStyle(document.documentElement);
  const text = (el.querySelector('.vlink, .nm') || el).textContent.trim();
  // canvas at CSS size, no devicePixelRatio scaling: WebKitGTK draws the drag picture at its intrinsic pixel size
  // times the screen scale, so a dpr-sized canvas came out 2× (or more) too large on a scaled screen (0.10.6).
  const w = Math.min(200, Math.ceil(r.width)), hgt = Math.ceil(Math.min(r.height, 28));
  const c = document.createElement('canvas'); c.width = w; c.height = hgt;
  const g = c.getContext('2d');
  g.fillStyle = root.getPropertyValue('--raised').trim() || '#222'; g.fillRect(0, 0, w, hgt);
  g.strokeStyle = root.getPropertyValue('--line-strong').trim() || '#888'; g.strokeRect(0.5, 0.5, w - 1, hgt - 1);
  g.fillStyle = root.getPropertyValue('--ink').trim() || '#eee'; g.font = cs.font; g.textBaseline = 'middle';
  g.fillText(text, 8, hgt / 2, w - 16);
  const ic = new Image(); ic.width = w; ic.height = hgt; ic.src = c.toDataURL('image/png'); el._dragIcon = ic;
}
function labelDrag(el, onStart) {
  el.addEventListener('mouseenter', () => labelDragIcon(el));
  el.addEventListener('dragstart', e => {
    if (e.target !== el) return;
    e.dataTransfer.setData('text/plain', ''); e.dataTransfer.effectAllowed = 'move';
    const ic = el._dragIcon, r = el.getBoundingClientRect();
    if (ic?.complete && ic.naturalWidth) e.dataTransfer.setDragImage(ic, Math.min(e.clientX - r.left, ic.width - 4), Math.min(e.clientY - r.top, ic.height - 4));
    onStart(e);
  });
}
/** Rename one view; the server audits a real rename and returns a batch for Cmd+Z. */
async function renameView(v, name) {
  const r = await api(`/api/views/${v.id}`, { method: 'PUT', body: { name } }).catch(fail);
  if (!r) return false;
  v.name = name; renderTabs();
  if (r.batch) pushUndo(r.batch, t('view.renamed', { name }));
  return true;
}
/** Send the entity's full view order (ids) in one call; the SSE 'views' event redraws every open tab. */
async function orderViews(ids) {
  const vs = viewsOf(S.entity);
  ids.forEach((id, i) => { const v = vs.find(x => x.id === id); if (v) v.position = i; });   // optimistic
  renderTabs(); if (openPop?.dataset.kind === 'vs' && vsPage === 'views') drawVS(openPop); openPop?._redraw?.();
  const r = await api('/api/views/order', { method: 'PUT', body: { entity: S.entity, ids } }).catch(fail);
  if (r?.batch) pushUndo(r.batch, t('view.reordered'));
}
/** Move view `from` to the place of view `to`. */
function moveView(from, to) {
  const vs = viewsOf(S.entity); if (!sameScope(vs.find(v => v.id === from), vs.find(v => v.id === to))) return;
  const ids = vs.map(v => v.id);
  const i = ids.indexOf(from), j = ids.indexOf(to); if (i < 0 || j < 0 || i === j) return;
  ids.splice(j, 0, ...ids.splice(i, 1)); orderViews(ids);
}
function openMode() { const m = S.cfg?.open_in; return ['side', 'center', 'full'].includes(m) ? m : 'full'; }   // 0.11.13: default full page
/** In-app text prompt (Promise<string|null>). Replaces window.prompt(): suppressed browser dialogs and the
 *  desktop WebView return null at once, so "+ Neues Produkt" / "+ Neuer Kunde" silently did nothing (0.10.39). */
/** searchPicker — THE row search list (relation editor, app-module popups). One rule everywhere:
 *  results AND the "+ Neu …" entry are redrawn by the same search() on every keystroke (150 ms debounce), so the
 *  create entry shows the moment nothing matches — never only after a re-focus.
 *  opts: entity · placeholder (default „<Singular> suchen…“) · onPick(r) with r = {id, t} · limit
 *        create: false | true (kernel default: POST the row with title = typed text, then onPick) | fn(name) (app's own form)
 *        createLabel: text of the entry (default NEW_LABEL[entity] + „typed“) · clearOnPick (false = multi-pick keeps list)
 *  Returns { inp, list, search }. */
function searchPicker({ entity, placeholder, onPick, create = false, createLabel, limit = 0, clearOnPick = true }) {
  const te = ENT(entity);
  const inp = h('input', { class: 'inp', placeholder: placeholder || t('rel.search', { noun: te?.singular || entity }) });
  const list = h('div', { class: 'opts picker' }); let tmr, seq = 0;
  const pick = r => { if (clearOnPick) { list.innerHTML = ''; inp.value = ''; } onPick(r); };
  const search = async () => {
    const my = ++seq, q = inp.value;
    let res = await api(`/api/candidates/${entity}?q=${encodeURIComponent(q)}`).catch(() => []);
    if (my !== seq) return;   // a newer keystroke already searched
    if (limit) res = res.slice(0, limit);
    list.innerHTML = '';
    res.forEach(r => list.append(h('div', { class: 'opt', onclick: () => pick(r) }, r.cover ? coverImg({ src: thumb(r.cover), alt: '' }) : null, r.t || '#' + r.id)));
    const name = q.trim();
    const canCreate = typeof create === 'function' || (create && FLD(entity, te?.title_field)?.editable);
    if (canCreate) list.append(h('div', { class: 'opt opt-new', onclick: async () => {
      if (typeof create === 'function') { list.innerHTML = ''; return create(name); }
      const nm = name || await askText(t('name.prompt', { singular: te.singular })); if (!nm) return;
      const c = await api(`/api/rows/${entity}`, { body: { values: { [te.title_field]: nm } } }).catch(fail); if (!c) return;
      pushUndo(c.batch, t('row.created', { singular: te.singular })); pick({ id: c.id, t: nm });
    } }, createLabel || `+ ${NEW_LABEL[entity] || t('new')}${name ? ` „${name}“` : ''}`));
  };
  inp.addEventListener('input', () => { clearTimeout(tmr); tmr = setTimeout(search, 150); });
  return { inp, list, search };
}

function askText(title, value = '', ok = t('view.new_ok')) {
  return new Promise(res => {
    const prev = document.activeElement;
    const inp = h('input', { class: 'inp', value, style: 'width:100%' });
    const done = v => { document.removeEventListener('keydown', k, true); bg.remove(); prev?.focus?.(); res(v); };
    const go = () => { const n = inp.value.trim(); if (n) done(n); };
    const bg = h('div', { class: 'ask-bg', onclick: e => { if (e.target === bg) done(null); } },
      h('div', { class: 'ask', role: 'dialog', 'aria-modal': 'true' },
        h('div', { class: 'ask-msg' }, title), inp,
        h('div', { class: 'ask-btns' }, h('button', { class: 'btn', onclick: () => done(null) }, t('cancel')), h('button', { class: 'btn primary', onclick: go }, ok))));
    const k = e => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); done(null); }
      else if (e.key === 'Enter') { e.preventDefault(); e.stopImmediatePropagation(); go(); }
    };
    document.addEventListener('keydown', k, true);
    document.body.append(bg); inp.focus(); inp.select();
  });
}
/** Name + "Nur für mich" dialog for a new view → {name, private} or null. Shared stays the default. */
function askView(title, name, priv = false, ok = t('view.new_ok')) {
  return new Promise(res => {
    const prev = document.activeElement;
    const inp = h('input', { class: 'inp', value: name, style: 'width:100%' });
    const ck = h('input', { type: 'checkbox', class: 'check', checked: priv });
    const done = v => { document.removeEventListener('keydown', k, true); bg.remove(); prev?.focus?.(); res(v); };
    const go = () => { const n = inp.value.trim(); if (n) done({ name: n, private: ck.checked }); };
    const bg = h('div', { class: 'ask-bg', onclick: e => { if (e.target === bg) done(null); } },
      h('div', { class: 'ask', role: 'dialog', 'aria-modal': 'true' },
        h('div', { class: 'ask-msg' }, title), inp,
        h('label', { class: 'ask-ck', title: t('view.private_hint') }, ck, t('view.only_mine')),
        h('div', { class: 'ask-btns' }, h('button', { class: 'btn', onclick: () => done(null) }, t('cancel')), h('button', { class: 'btn primary', onclick: go }, ok))));
    const k = e => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); done(null); }
      else if (e.key === 'Enter') { e.preventDefault(); e.stopImmediatePropagation(); go(); }
    };
    document.addEventListener('keydown', k, true);
    document.body.append(bg); inp.focus(); inp.select();
  });
}
async function newView() {
  const a = await askView(t('view.new'), t('view.new')); if (!a) return;
  const r = await api('/api/views', { body: { entity: S.entity, name: a.name, private: a.private, type: S.vtype, config: S.cfg } }).catch(fail);
  if (!r) return;
  if (r.batch) pushUndo(r.batch, t('view.created', { name: a.name }));
  M = await api('/api/meta'); selectEntity(S.entity, r.id);
}
/** Double-click or right-click on a view tab (or a row of the „weitere“ list): rename, duplicate, or delete
 *  (0.10.45). „Löschen“ only when deletable (own private view, or not the last shared one) — deleteView
 *  confirms + undo; „Duplizieren“ asks a name (default „… (Kopie)“) and opens the copy. */
function editView(v) {
  const prev = document.activeElement;
  const inp = h('input', { class: 'inp', value: v.name, style: 'width:100%' });
  const done = () => { document.removeEventListener('keydown', k, true); bg.remove(); prev?.focus?.(); };
  const save = async () => {
    const name = inp.value.trim(); if (!name) return;
    done(); if (name === v.name) return;
    await renameView(v, name);
  };
  const canDel = v.owner || sharedCount(S.entity) > 1;
  const bg = h('div', { class: 'ask-bg', onclick: e => { if (e.target === bg) done(); } },
    h('div', { class: 'ask', role: 'dialog', 'aria-modal': 'true' },
      h('div', { class: 'ask-msg' }, t('view.edit')), inp,
      h('div', { class: 'ask-btns', style: 'margin-top:14px' },
        canDel ? h('button', { class: 'btn danger', style: 'margin-right:auto', title: t('view.delete_title'), onclick: () => { done(); deleteView(v); } }, t('delete')) : null,
        h('button', { class: 'btn', style: canDel ? '' : 'margin-right:auto', title: t('view.dup_title'), onclick: () => { done(); dupView(v); } }, t('view.duplicate')),
        h('button', { class: 'btn', onclick: done }, t('cancel')),
        h('button', { class: 'btn primary', onclick: save }, t('save')))));
  const k = e => {
    if (e.key === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); done(); }
    else if (e.key === 'Enter') { e.preventDefault(); e.stopImmediatePropagation(); save(); }
  };
  document.addEventListener('keydown', k, true);
  document.body.append(bg); inp.focus(); inp.select();
}
let dirty = false;
/** Every view change saves itself (debounced, `vsSave` in views.js) — header sort, toolbar filter/sort, column
 *  drag/resize, footer aggregates and the ⚙ panel alike (0.10.11). „Ansicht speichern“ only shows while a save
 *  is pending or failed. `msg` = optional toast once saved (direct table edits, so the save is visible). */
function autoSave(msg) {
  dirty = true; if (msg) autoSave.msg = msg;
  clearTimeout(vsApply.t); vsApply.t = setTimeout(vsSave, 400);
}
function changed() { renderBar(); load(); autoSave(); }
async function saveView() {
  const v = curView(); if (!v) return;
  await api(`/api/views/${v.id}`, { method: 'PUT', body: { config: S.cfg, type: S.vtype } }).then(() => { v.config = structuredClone(S.cfg); v.type = S.vtype; dirty = false; renderBar(); renderTabs(); toast(t('view.saved')); }).catch(fail);
}

function renderBar() {
  const bar = $('#bar'); bar.innerHTML = '';
  const cfg = S.cfg;
  const nF = countFilters(cfg.filter);
  const si = h('input', { class: 'inp', placeholder: t('bar.search_placeholder'), value: S.search, style: 'width:170px', oninput: e => { S.search = e.target.value; clearTimeout(si.t); si.t = setTimeout(load, 120); } });
  bar.append(...nn([
    si,
    h('button', { class: `btn ${nF ? 'on' : ''}`, onclick: e => filterPop(e.currentTarget) }, `${t('filter.where')}${nF ? ' · ' + nF : ''}`),
    h('button', { class: `btn ${cfg.sorts?.length ? 'on' : ''}`, onclick: e => sortPop(e.currentTarget) }, `${t('sort')}${cfg.sorts?.length ? ' · ' + cfg.sorts.length : ''}`),
    dirty ? h('button', { class: 'btn primary', onclick: saveView }, t('view.save')) : null,
    dirty ? h('button', { class: 'btn', onclick: () => { dirty = false; selectEntity(S.entity, S.viewId); } }, t('view.discard')) : null,
    h('div', { class: 'grow' }),
    h('span', { class: 'info', id: 'info' }),
    h('button', { class: `btn ${S.trash ? 'on' : ''}`, title: t('bar.trash_title'), onclick: () => { S.trash = !S.trash; S.sel.clear(); load(); renderBar(); } }, '🗑'),
    h('button', { class: 'btn primary', 'data-q': qCreate(S.entity), onclick: () => newRow() }, `+ ${NEW_LABEL[S.entity] || t('new')}`),
  ]));
  if (curView()?.note) bar.append(h('span', { class: 'info', title: curView().note }, 'ⓘ Import'));
}
function countFilters(f) { if (!f) return 0; if (f.items) return f.items.reduce((a, x) => a + countFilters(x), 0); return 1; }
/** Can a row with option `name` in `field` pass the view filter? Only AND-linked is / is-not conditions on that
 *  field rule an option out, so empty columns / groups the filter itself excludes stay hidden. */
function filterAllows(f, field, name) {
  if (!f) return true;
  if (f.items) return f.op === 'or' && f.items.length > 1 ? true : f.items.every(x => filterAllows(x, field, name));
  if (f.field !== field || !Array.isArray(f.value)) return true;
  if (f.cmp === 'is_any') return !f.value.length || f.value.includes(name);
  if (f.cmp === 'is_none') return !f.value.includes(name);
  return true;
}

/* ── loading ─────────────────────────────────────────────────────────── */
/** The `/api/query` (and `/api/chart`) body of a view: one builder, so the offline cache key of the open view and of
 *  the warm-up are the same bytes (ADR 0048). */
const queryBody = (entity, config, extra = null, trash = false) => ({ entity, config, extra, trash });
let loadSeq = 0;
let bootSwr = true;   // the first view of a boot paints from the offline cache, then revalidates (ADR 0048)
async function load(keepScroll = false) {
  if (S.review || detailWin()) return;   // record window: no table under the detail
  const seq = ++loadSeq, swr = bootSwr; bootSwr = false;
  const extra = S.search.trim() ? { field: '_search', cmp: '', value: S.search.trim() } : null;
  const t0 = performance.now();
  const veilT = setTimeout(() => { if (seq === loadSeq && !$('#view > .zw-veil')) $('#view').append(h('div', { class: 'zw-veil' }, loader('lg'))); }, keepScroll ? 400 : 120);
  // a v1 chart needs only its buckets, never the rows themselves
  const chartD = c => ({ fields: [], rows: [], groups: [], aggs: {}, ms: performance.now() - t0, chart: c });
  const fresh = wrap => (swr ? { swr: f => { if (seq === loadSeq && !openEditor) showData(wrap(f), true, t0); } } : {});
  let d;
  try {
    if (isChart(S)) d = chartD(await chartData(S.entity, S.cfg, extra, S.trash, fresh(chartD)));
    else d = await api('/api/query', { read: true, ...fresh(x => x), body: queryBody(S.entity, { ...S.cfg, ...(S.hsort ? { sorts: S.hsort } : {}) }, extra, S.trash) });
  }
  catch (e) { clearTimeout(veilT); if (seq === loadSeq) $('#view > .zw-veil')?.remove(); fail(e); return; }
  clearTimeout(veilT);
  if (seq !== loadSeq) return;
  showData(d, keepScroll, t0);
}
function showData(d, keepScroll, t0) {
  S.data = d; XR.cache.clear();
  const scroller = $('#view .tbl, #view .scroll');
  const st = keepScroll && scroller ? [scroller.scrollTop, scroller.scrollLeft] : null;
  render();
  if (st) { const s2 = $('#view .tbl, #view .scroll'); if (s2) { s2.scrollTop = st[0]; s2.scrollLeft = st[1]; s2.dispatchEvent(new Event('scroll')); } }
  const ms = performance.now() - t0;
  $('#info') && ($('#info').textContent = t('info.stats', { rows: d.chart ? d.chart.rows : d.rows.length, server: d.ms.toFixed(1), total: ms.toFixed(0) }) + (S.trash ? t('info.trash') : ''));
  renderSel();
}
function render() {
  const v = $('#view'); v.innerHTML = '';
  if (!S.data.rows.length && !S.data.chart) { v.append(h('div', { class: 'empty-state' }, S.trash ? t('table.trash_empty') : t('table.no_rows_dot'))); return; }
  renderLayout(v, S);
}
/** Draw view context V ({entity, cfg, vtype, data, sel, collapsed, search, trash, ro?}) into host in its own layout.
 *  The open view passes S; a Start inline widget passes its own read-only context (`ro`: no edits, sorting,
 *  resizing, column/card drags or selection — those write the open view). */
function renderLayout(host, V) {
  if (V.data.chart && isChart(V)) { renderChart(host, V); return; }
  ({ table: renderTable, gallery: renderGallery, list: renderList, board: renderBoard, chart: renderTable }[V.vtype] || renderTable)(host, V);
}
const colIdx = (k, V = S) => V.data.fields.indexOf(k);
const valOf = (row, k, V = S) => row.c[colIdx(k, V)];
/** `Field.xray`: a field shown only in the Alt-View — its cells, card lines and picker rows carry `.xr-only`. */
const XRF = f => (f && f.xray ? ' xr-only' : '');
function visibleCols(V = S) {
  const e = ENT(V.entity);
  const keys = V.cfg.columns?.length ? V.cfg.columns.map(c => c.field) : V.data.fields.filter(k => FLD(V.entity, k)?.kind !== 'image');
  return keys.map(k => e.fields.find(f => f.key === k)).filter(f => f && f.kind !== 'image');
}
function width(f, V = S) { const c = V.cfg.columns?.find(c => c.field === f.key); return c?.width || ({ title: 280, text: 200, money: 135, number: 90, auto_id: 90, checkbox: 70, date: 110, created: 120, edited: 120, multi: 190, relation: 200, select: 140, status: 150 }[f.kind] || 160); }
function aggLabel(f, val, V = S) {
  const a = V.cfg.aggs?.[f.key]; if (val == null || !a) return '';
  const n = { sum: t('agg.sum'), count: t('agg.count'), avg: 'Ø', min: t('agg.min'), max: t('agg.max'), count_empty: t('agg.empty'), count_not_empty: t('agg.filled'), percent_empty: t('agg.percent_empty'), percent_not_empty: t('agg.percent_filled'), checked: t('agg.checked'), percent_checked: t('agg.percent_checked'), date_range: t('agg.date_range') }[a] || a;
  let v = val;
  if (a === 'date_range') v = `${fmtDate(val[0])} – ${fmtDate(val[1])}`;
  else if (a.startsWith('percent')) v = nf.format(val) + ' %';
  else if (['sum', 'avg', 'min', 'max'].includes(a) && f.kind === 'money') v = eur.format(val);
  else v = nf.format(val);
  return `${n} ${v}`;
}
function groupLabel(key, sub = false, V = S) {
  const g = sub ? V.cfg.sub_group : V.cfg.group; const f = FLD(V.entity, g.field);
  if (key == null || key === '') return h('span', { class: 'muted' }, t('group.none', { name: f.label }));
  if (['date', 'created', 'edited'].includes(f.kind)) {
    const [y, m] = String(key).split('-');
    if (g.by === 'year') return y;
    if (!m) return key;
    return new Date(+y, +m - 1, 1).toLocaleDateString('de-DE', { month: 'long', year: 'numeric' }) + (String(key).length > 7 ? ' ' + fmtDate(key) : '');
  }
  if (f.kind === 'relation') { const row = V.data.rows.find(r => (sub ? r.s : r.g) === key); const rv = row && valOf(row, f.key, V); return rv?.[0]?.t || '#' + key; }
  if (f.kind === 'checkbox') return key ? '✓ ' + f.label : '✗ ' + f.label;
  // option-backed header = grabbable option (no row id) — see qOpt; date buckets/relation ids above stay ungrabbable
  if (['select', 'status'].includes(f.kind)) { const c = chip(V.entity, f.key, key); const q = qOpt(V.entity, f, key); if (q) c.setAttribute('data-q', q); return c; }
  if (isOptName(V.entity, f, key)) return h('span', { 'data-q': qOpt(V.entity, f, key) }, String(key));
  return String(key);
}

/* ── table (virtualised) ─────────────────────────────────────────────── */
const TH_W = 64;   // thumbnail column width (table view)
// mark the row whose page is open (side/center peek leaves the table visible)
function markActive() { document.querySelectorAll('.tbl .r.act').forEach(x => x.classList.remove('act')); if (S.detail && S.detail.entity === S.entity) document.querySelectorAll(`.tbl .r[data-id="${S.detail.id}"]`).forEach(x => x.classList.add('act')); }
function renderTable(host, V = S) {
  const cols = visibleCols(V);
  const ek = V.entity; const e = ENT(ek);
  const hasThumb = colIdx('cover', V) >= 0;
  const frozenN = Math.max(0, V.cfg.frozen ?? 1);
  const wrapCol = f => !!V.cfg.wrap || (V.cfg.wrap_cols || []).includes(f.key);
  const xc = V.extra || [];   // module columns after the field columns (zw.rowTable): {key, label, width, wrap?, cell(row) → node}
  const wrap = cols.some(wrapCol) || xc.some(x => x.wrap);  // any wrapped column → variable row height, no virtualisation
  const tbl = h('div', { class: `tbl ${wrap ? 'wrap' : ''}`, 'data-ent': ek });
  const grid = h('div', { class: 'grid' });
  const totalW = 34 + (hasThumb ? TH_W : 0) + cols.reduce((a, f) => a + width(f, V), 0) + xc.reduce((a, x) => a + (x.width || 160), 0);
  grid.style.width = totalW + 'px';
  // frozen offsets
  const lefts = []; let x = 34 + (hasThumb ? TH_W : 0);
  cols.forEach((f, i) => { lefts[i] = x; x += width(f, V); });
  const fz = (i) => i < frozenN ? ` frozen" style="left:${lefts[i]}px;width:${width(cols[i], V)}px` : `" style="width:${width(cols[i], V)}px`;
  // header
  const hd = h('div', { class: 'hd', style: `width:${totalW}px` });
  hd.append(V.ro ? h('div', { class: 'c ck frozen', style: 'left:0' }) : h('div', { class: 'c ck frozen', style: 'left:0', onclick: ev => { if (ev.target === ev.currentTarget) ev.currentTarget.querySelector('input')?.click(); } }, h('input', { type: 'checkbox', class: 'check', onchange: ev => { if (ev.target.checked) V.data.rows.forEach(r => V.sel.add(r.id)); else V.sel.clear(); renderRows(true); renderSel(); } })));
  if (hasThumb) hd.append(h('div', { class: 'c th frozen', style: `left:34px;width:${TH_W}px` }));
  cols.forEach((f, i) => {
    const s = (V.hsort || V.cfg.sorts)?.find(s => s.field === f.key);
    const c = h('div', { class: `c ${NUMK.has(f.kind) ? 'num' : ''} ${i < frozenN ? 'frozen' : ''}${XRF(f)}`, draggable: V.ro ? null : 'true', 'data-f': f.key, style: `width:${width(f, V)}px;${i < frozenN ? `left:${lefts[i]}px` : ''}`, title: V.ro ? null : t('col.hint'), onclick: ev => { if (V.ro || ev.target.classList.contains('rs')) return; headerSort(f.key); } },
      h('span', { class: 'nm' }, FL(f)), s ? (s.dir === 'desc' ? ' ↓' : ' ↑') : '', h('span', { class: 'xr-only xr-key' }, f.key), V.ro ? null : h('div', { class: 'rs', onmousedown: ev => resizeCol(ev, f) }));
    if (V.ro) { hd.append(c); return; }
    // drag a header onto another column to move it there (saved automatically, like a resize)
    labelDrag(c, ev => { if (colResizing) { ev.preventDefault(); return; } dragCol = f.key; });
    c.addEventListener('dragend', () => { dragCol = null; $$('.tbl .hd .c.dropat').forEach(x => x.classList.remove('dropat')); });
    c.addEventListener('dragenter', ev => { if (dragCol) ev.preventDefault(); });
    c.addEventListener('dragover', ev => { if (dragCol && dragCol !== f.key) { ev.preventDefault(); c.classList.add('dropat'); } });
    c.addEventListener('dragleave', () => c.classList.remove('dropat'));
    c.addEventListener('drop', ev => { ev.preventDefault(); c.classList.remove('dropat'); const from = dragCol; dragCol = null; if (from) moveCol(from, f.key); });
    hd.append(c);
  });
  xc.forEach(x => hd.append(h('div', { class: 'c xc', 'data-x': x.key, style: `width:${x.width || 160}px` }, h('span', { class: 'nm' }, x.label))));
  // footer aggs
  const ft = h('div', { class: 'ft', style: `width:${totalW}px` });
  ft.append(h('div', { class: 'c ck frozen', style: 'left:0' }));
  if (hasThumb) ft.append(h('div', { class: 'c th frozen', style: `left:34px;width:${TH_W}px` }));
  cols.forEach((f, i) => ft.append(h('div', { class: `c ${NUMK.has(f.kind) ? 'num' : ''} ${i < frozenN ? 'frozen' : ''}${XRF(f)}`, style: `width:${width(f, V)}px;cursor:pointer;${i < frozenN ? `left:${lefts[i]}px` : ''}`, title: V.ro ? null : t('agg.sum_count_pick'), onclick: ev => { if (!V.ro) aggPop(ev.currentTarget, f); } }, aggLabel(f, V.data.aggs[f.key], V) || h('span', { style: 'opacity:.35' }, 'Σ'))));
  xc.forEach(x => ft.append(h('div', { class: 'c xc', style: `width:${x.width || 160}px` })));
  // flatten rows + group headers
  const items = [];
  if (V.cfg.group) {
    for (const t of groupTree(V)) {
      items.push({ g: t.g, gk: t.gk, lvl: 0 });
      if (V.collapsed.has(t.gk)) continue;
      if (t.subs) for (const s of t.subs) {
        items.push({ g: s.g, gk: s.gk, lvl: 1 });
        if (!V.collapsed.has(s.gk)) s.rows.forEach(r => items.push({ r }));
      } else t.rows.forEach(r => items.push({ r }));
    }
  } else V.data.rows.forEach(r => items.push({ r }));
  const RH = parseInt(getComputedStyle(document.documentElement).getPropertyValue('--row-h')) || 44;   // keep in sync with app.css --row-h (shrinks at Schriftgröße M/S)
  const body = h('div', { style: `position:relative;height:${wrap ? 'auto' : items.length * RH + 'px'}` });
  grid.append(hd, body, ft); tbl.append(grid); host.append(tbl);

  function rowEl(it, idx) {
    if (it.g) {
      const g = it.g;
      const aggs = cols.map(f => aggLabel(f, g.aggs?.[f.key], V)).filter(Boolean).join(' · ');
      return h('div', { class: `gh ${it.lvl ? 'sub' : ''}`, style: `${wrap ? '' : `top:${idx * RH}px;`}width:${totalW}px`, onclick: () => { V.collapsed.has(it.gk) ? V.collapsed.delete(it.gk) : V.collapsed.add(it.gk); host.innerHTML = ''; renderTable(host, V); } },
        V.collapsed.has(it.gk) ? '▸' : '▾', groupLabel(g.key, it.lvl === 1, V), h('span', { class: 'ga' }, aggs || `${g.count}`));
    }
    const r = it.r;
    const el = h('div', { class: `r ${V.sel.has(r.id) ? 'sel' : ''} ${S.detail?.entity === ek && S.detail?.id === r.id ? 'act' : ''} ${r.col ? 'o-' + r.col + ' tint' : ''} ${r.m ? 'greyed' : ''}`, style: `${wrap ? '' : `top:${idx * RH}px;`}width:${totalW}px`, 'data-id': r.id, 'data-q': qRec(ek, r.id, r.t, hasThumb ? valOf(r, 'cover', V) : null) });
    el.append(V.ro ? h('div', { class: 'c ck frozen', style: 'left:0' }) : h('div', { class: 'c ck frozen', style: 'left:0', onclick: ev => { if (ev.target === ev.currentTarget) toggleSel(r.id, ev.shiftKey); } }, h('input', { type: 'checkbox', class: 'check', checked: V.sel.has(r.id), onclick: ev => { ev.stopPropagation(); toggleSel(r.id, ev.shiftKey); } })));
    if (hasThumb) { const tv = valOf(r, 'cover', V); el.append(h('div', { class: 'c th frozen', 'data-f': 'cover', 'data-q': tv ? qPay({ k: 'file', e: ek, id: r.id, name: tv }) : null, style: `left:34px;width:${TH_W}px` }, tv ? coverImg({ src: thumb(tv), loading: 'lazy', alt: '', title: t('table.image_view'), onclick: ev => { ev.stopPropagation(); thumbLightbox(ek, r.id, tv); } }) : null)); }
    cols.forEach((f, i) => {
      const v = valOf(r, f.key, V);
      const isTitle = f.key === e.title_field, isId = f.kind === 'auto_id';
      const opens = isTitle || isId;   // title opens on click; auto_id keeps data-href for modifier/middle/right/double click, plain click copies (below)
      const cls = `c ${NUMK.has(f.kind) ? 'num' : ''} ${i < frozenN ? 'frozen' : ''} ${isTitle ? 'title' : isId ? 'cpn' : ''} ${f.editable && !isTitle ? 'ed' : ''} ${wrapCol(f) ? 'w' : ''}${XRF(f)}`;
      const q = isTitle ? null : qCell(ek, f, v, r.id);
      const c = h('div', { class: cls, 'data-f': f.key, 'data-href': opens ? addrOf(ek, r.id) : null, 'data-q': q, style: `width:${width(f, V)}px;${i < frozenN ? `left:${lefts[i]}px` : ''}` });
      if (FLASH.size && flashed(ek, r.id, f.key)) c.classList.add('zw-flash');
      const node = isTitle ? (v || r.t || h('span', { class: 'muted' }, t('table.no_title'))) : renderVal(ek, f, v, true, r.id);
      if (node != null) c.append(...[node].flat());
      if (isTitle) c.addEventListener('click', ev => { if (ev.target.closest('.chip.rel')) return; openDetail(ek, r.id); });
      else if (isId) c.addEventListener('click', () => { if (v != null) copyLater(c, copyText(f, v)); });
      else if (f.editable && !V.trash && !V.ro) c.addEventListener('click', ev => { if (ev.target.closest('.chip.rel,a')) return; editCell(c, ek, r, f); });
      el.append(c);
    });
    xc.forEach(x => { const node = x.cell(r); el.append(h('div', { class: `c xc ${x.wrap ? 'w' : ''}`, 'data-x': x.key, style: `width:${x.width || 160}px` }, node == null ? null : [node].flat())); });
    return el;
  }
  let drawn = [-1, -1];
  function renderRows(force) {
    if (wrap) { if (force || drawn[0] === -1) { body.innerHTML = ''; items.forEach((it, i) => body.append(rowEl(it, i))); drawn = [0, items.length]; if (XR.on && !V.ro) xrayPaint(); } return; }
    const top = Math.max(0, tbl.scrollTop - 32); const vh = tbl.clientHeight || 800;
    const a = Math.max(0, Math.floor(top / RH) - 15), b = Math.min(items.length, Math.ceil((top + vh) / RH) + 15);
    if (!force && a === drawn[0] && b === drawn[1]) return;
    drawn = [a, b];
    const frag = document.createDocumentFragment();
    for (let i = a; i < b; i++) frag.append(rowEl(items[i], i));
    body.replaceChildren(frag);
    if (XR.on && !V.ro) xrayPaint();
  }
  tbl.addEventListener('scroll', () => requestAnimationFrame(() => renderRows(false)), { passive: true });
  host._rerender = () => renderRows(true);
  renderRows(true);
}
/** Header click = a temporary sort (S.hsort) on top of the saved view: never saved, dropped when the view is
 *  left (selectEntity) or the saved sort is edited. Cycle per column: asc → desc → off. */
function headerSort(k) {
  const s = structuredClone(S.hsort || S.cfg.sorts || []);
  const cur = s.find(x => x.field === k);
  let next;
  if (!cur) next = [{ field: k, dir: 'asc' }];
  else if (cur.dir === 'asc') { cur.dir = 'desc'; next = s; }
  else next = s.filter(x => x !== cur);
  S.hsort = JSON.stringify(next) === JSON.stringify(S.cfg.sorts || []) ? null : next;
  load();
}
let dragCol = null, colResizing = false;
/** Move column `from` to the place of column `to` in the view config; saved automatically. */
function moveCol(from, to) {
  if (!S.cfg.columns?.length) S.cfg.columns = visibleCols(S).map(c => ({ field: c.key }));
  const cs = S.cfg.columns; const i = cs.findIndex(c => c.field === from), j = cs.findIndex(c => c.field === to);
  if (i < 0 || j < 0 || i === j) return;
  cs.splice(j, 0, ...cs.splice(i, 1));
  render(); autoSave(t('col.order_saved')); renderBar();
}
function resizeCol(ev, f) {
  ev.preventDefault(); ev.stopPropagation(); colResizing = true;
  const x0 = ev.clientX, w0 = width(f, S);
  const move = e => { setW(f, Math.max(50, w0 + e.clientX - x0)); };
  const up = () => { colResizing = false; dragEndAt = Date.now(); document.removeEventListener('mousemove', move); document.removeEventListener('mouseup', up); render(); autoSave(t('col.width_saved')); renderBar(); };
  document.addEventListener('mousemove', move); document.addEventListener('mouseup', up);
}
function setW(f, w) {
  if (!S.cfg.columns?.length) S.cfg.columns = visibleCols(S).map(c => ({ field: c.key }));
  const c = S.cfg.columns.find(c => c.field === f.key); if (c) c.width = Math.round(w);
  $$(`.tbl .c`).forEach(() => {}); // live resize is cheap enough via full render on mouseup
}

/* ── gallery / list / board ──────────────────────────────────────────── */
/* Spoilage (view flag `spoil`): cards age out. Freshness comes from the row's created/edited anchors
   (only sent when the flag is on) and is computed here — constants tunable without a Rust rebuild.
   First glow_min minutes after creation: a border glow (--glow 1→0) marks the card as new while the
   ageing ramp stays paused (--fresh pinned to 1 = identity filter, no vignette). After that the
   linear ageing runs: an unedited card goes 100% fresh at creation to 0% (fully yellow) after
   span_days; each edit adds edit_bump freshness on top, ageing over the same span. A 60 s timer
   retargets `--fresh`/`--glow`; the CSS filter/opacity transitions fade continuously between ticks. */
const SPOIL = { span_days: 30, edit_bump: 0.3, glow_min: 20 };   // tunable; refine over time
function spoilFresh(r) {
  const cr = r.cr ? new Date(r.cr).getTime() : NaN;   // local ISO, no Z — server and browser share the Tower clock
  if (Number.isNaN(cr)) return null;                  // missing/unparseable → no effect
  const ed = r.ed ? new Date(r.ed).getTime() : NaN;
  const SPAN = SPOIL.span_days * 864e5, now = Date.now();
  const aged = ts => Math.max(0, 1 - Math.max(0, now - ts) / SPAN);   // 1 at the anchor → 0 after the span
  let f = aged(cr);
  if (!Number.isNaN(ed) && r.ed > r.cr) f += SPOIL.edit_bump * aged(ed);   // same ISO format: lexicographic = chronological
  return Math.min(1, Math.max(0, f));
}
/** Border-glow strength: 1 at creation, linear down to 0 at glow_min minutes; null when cr is unparseable. */
function spoilGlow(r) {
  const cr = r.cr ? new Date(r.cr).getTime() : NaN;
  if (Number.isNaN(cr)) return null;
  return Math.min(1, Math.max(0, 1 - (Date.now() - cr) / (SPOIL.glow_min * 60_000)));
}
let spoilTimer = 0;
function spoilStart() { if (!spoilTimer) spoilTimer = setInterval(spoilTick, 60_000); }
function spoilTick() {
  if (!(S.cfg.spoil && ['gallery', 'board'].includes(S.vtype)) || !document.querySelector('.card.spoil')) { clearInterval(spoilTimer); spoilTimer = 0; return; }
  document.querySelectorAll('.card.spoil').forEach(el => {
    const r = { cr: el.dataset.cr, ed: el.dataset.ed };
    const f = spoilFresh(r);
    if (f === null) return;
    const g = spoilGlow(r) ?? 0;
    el.style.setProperty('--fresh', (g > 0 ? 1 : f).toFixed(3));   // glow phase: the ramp is paused
    el.style.setProperty('--glow', g.toFixed(3));
  });
}
/** Card preview: legacy views (no `preview` key) show the cover when the entity has one. */
function previewMode(ek, V = S) { const p = V.cfg.preview; return ['none', 'cover', 'content'].includes(p) ? p : (V.cfg.cover || FLD(ek, 'cover')) ? 'cover' : 'none'; }
function cardEl(ek, r, cols, opts = {}, V = S) {
  const c = h('div', { class: `card ${V.sel.has(r.id) ? 'sel' : ''} ${r.col ? 'o-' + r.col + ' tint' : ''} ${r.m ? 'greyed' : ''}`, 'data-id': r.id, 'data-href': addrOf(ek, r.id), 'data-title': r.t || '', 'data-q': qRec(ek, r.id, r.t, colIdx('cover', V) >= 0 ? valOf(r, 'cover', V) : null), draggable: opts.drag ? 'true' : null, onclick: ev => { if (ev.target.closest('.ck,.chip.rel')) return; openDetail(ek, r.id); } });
  if (!V.ro) c.append(h('input', { type: 'checkbox', class: 'check ck', checked: V.sel.has(r.id), onclick: ev => { ev.stopPropagation(); toggleSel(r.id, ev.shiftKey); } }));
  if (V.cfg.spoil) {
    const f = spoilFresh(r);
    if (f !== null) {
      const g = spoilGlow(r) ?? 0;
      c.classList.add('spoil');
      c.style.setProperty('--fresh', (g > 0 ? 1 : f).toFixed(3));   // glow phase: the ramp is paused
      c.style.setProperty('--glow', g.toFixed(3));
      c.dataset.cr = r.cr || ''; c.dataset.ed = r.ed || '';
    }
    spoilStart();
  }
  const pm = previewMode(ek, V); const w = V.cfg.card_size === 'large' ? 640 : 160 * 2;
  if (pm === 'cover') { const cov = valOf(r, V.cfg.cover || 'cover', V); c.append(h('div', { class: `cov ${V.cfg.fit_image !== false ? 'fit' : ''}` }, cov ? coverImg({ src: thumb(cov, w), loading: 'lazy', alt: '' }, () => icoEl(ek, undefined, 'cov-ic')) : icoEl(ek, undefined, 'cov-ic'))); }
  else if (pm === 'content') {
    const img = /!\[[^\]]*\]\(\/f\/([^)\s?]+)/.exec(r.x || '')?.[1];
    const txt = (r.x || '').replace(/!\[[^\]]*\]\([^)]*\)/g, '').replace(/[#>*_`]/g, '').trim();
    c.append(h('div', { class: `cov ${V.cfg.fit_image !== false ? 'fit' : ''} ${img ? '' : 'txt'}` }, img ? coverImg({ src: thumb(img, w), loading: 'lazy', alt: '' }, () => icoEl(ek, undefined, 'cov-ic')) : txt ? h('div', { class: 'ctext' }, txt.slice(0, 300)) : ''));
  }
  const bd = h('div', { class: 'bd' }, h('div', { class: 'tt' }, r.t || t('table.no_title')));
  for (const f of cols) {
    if (f.key === ENT(ek).title_field) continue;
    const v = valOf(r, f.key, V); const node = renderVal(ek, f, v, true, r.id); if (node == null) continue;
    // each property line is its own pipette value + drop target (contract: value payload)
    const pa = { 'data-f': f.key, 'data-q': qCell(ek, f, v, r.id) }; const ed = f.editable && !V.trash && !V.ro ? ' ed' : '';
    // Gallery: a checkbox alone says nothing — name the property right of it ("[x] Active").
    if (f.kind === 'checkbox' && opts.ckLabel) { bd.append(h('div', { class: 'pv pck' + ed + XRF(f), ...pa }, node, h('span', { class: 'pck-l' }, f.label))); continue; }
    bd.append(h('div', { class: 'pv' + ed + (f.kind === 'auto_id' ? ' cpn' : '') + XRF(f), ...pa, onclick: f.kind === 'auto_id' ? ev => { ev.stopPropagation(); copyLater(ev.currentTarget, copyText(f, v)); } : null }, ...[node].flat()));
  }
  c.append(bd);
  return c;
}
const gkey = k => JSON.stringify(k ?? null);
/** Group options for select/status/checkbox fields (for "show empty groups" and the hide list). */
function groupOptionKeys(g, V = S) {
  const f = g && FLD(V.entity, g.field); if (!f) return [];
  if (['select', 'status'].includes(f.kind)) { const o = OPTS(V.entity, f.key).map(o => o.name); return g.dir === 'desc' ? o.reverse() : o; }
  if (f.kind === 'checkbox') return g.dir === 'desc' ? [1, 0] : [0, 1];
  return [];
}
/** Sort view items in place by a saved group order (`V.cfg[orderKey]`, e.g. `group_order`): listed keys
 *  (as gkey strings) keep their saved place, unlisted ones follow in their given relative order (stable
 *  sort). One rule for the group tree, the board swimlanes and the settings lists — like `board_order`. */
function sortByOrder(items, gkOf, V, orderKey) {
  const ord = (V.cfg[orderKey] || []).map(gkey); if (!ord.length) return items;
  const at = gk => { const i = ord.indexOf(gk); return i < 0 ? ord.length : i; };
  return items.sort((a, b) => at(gkOf(a)) - at(gkOf(b)));
}
/** Groups (and sub-groups) of the loaded rows, with hidden groups removed and, when
 *  `show_empty_groups` is set, empty option groups added. Sub-groups exist only with `sub_group`. */
function groupTree(V = S) {
  const hid = new Set((V.cfg.hidden_groups || []).map(gkey)), hidS = new Set((V.cfg.hidden_sub_groups || []).map(gkey));
  let i = 0; let out = V.data.groups.map(g => {
    const rows = V.data.rows.slice(i, i + g.count); const base = i; i += g.count;
    const gk = gkey(g.key); const t = { g, gk, rows };
    if (V.cfg.sub_group) {
      let j = base; t.subs = sortByOrder((g.subs || []).map(s => { const rs = V.data.rows.slice(j, j + s.count); j += s.count; return { g: s, gk: gk + '/' + gkey(s.key), rows: rs, k: gkey(s.key) }; }).filter(s => !hidS.has(s.k)), s => s.k, V, 'sub_group_order');
    }
    return t;
  });
  if (V.cfg.show_empty_groups && !V.search.trim()) {
    const have = new Set(out.map(t => t.gk));
    const opts = groupOptionKeys(V.cfg.group, V).filter(k => !have.has(gkey(k)) && !hid.has(gkey(k)) && (typeof k !== 'string' || filterAllows(V.cfg.filter, V.cfg.group.field, k)));
    if (opts.length) {
      const all = groupOptionKeys(V.cfg.group, V); const pos = k => { const p = all.findIndex(x => gkey(x) === k); return p < 0 ? 1e9 : p; };
      out = [...out, ...opts.map(k => ({ g: { key: k, count: 0, aggs: {} }, gk: gkey(k), rows: [], subs: V.cfg.sub_group ? [] : undefined }))].sort((a, b) => pos(a.gk) - pos(b.gk));
    }
  }
  sortByOrder(out, t => t.gk, V, 'group_order');
  return out.filter(t => !hid.has(t.gk));
}
function groupsOf(V = S) {
  if (!V.cfg.group) return [{ g: null, rows: V.data.rows }];
  return groupTree(V);
}
/** Collapsible group header for gallery/list (level 0 = group, 1 = sub-group). */
function gheadEl(t, lvl, rerender, V = S) {
  const shut = V.collapsed.has(t.gk);
  return h('div', { class: `ghead ${lvl ? 'sub' : ''}`, onclick: () => { shut ? V.collapsed.delete(t.gk) : V.collapsed.add(t.gk); rerender(); } }, h('span', { class: 'tw' }, shut ? '▸' : '▾'), groupLabel(t.g.key, lvl === 1, V), h('span', { class: 'ga' }, t.g.count));
}
/** Walk groups → sub-groups → row blocks, calling block(rows) for every visible leaf. */
function eachBlock(sc, block, rerender, V = S) {
  if (!V.cfg.group) { block(V.data.rows); return; }
  for (const t of groupTree(V)) {
    sc.append(gheadEl(t, 0, rerender, V)); if (V.collapsed.has(t.gk)) continue;
    if (t.subs) for (const s of t.subs) { sc.append(gheadEl(s, 1, rerender, V)); if (!V.collapsed.has(s.gk)) block(s.rows); }
    else block(t.rows);
  }
}
function renderGallery(host, V = S) {
  const sc = h('div', { class: 'scroll' }); const cols = visibleCols(V);
  const rerender = () => { const top = sc.scrollTop; host.innerHTML = ''; renderGallery(host, V); $('.scroll', host).scrollTop = top; };
  eachBlock(sc, rows => {
    const gal = h('div', { class: `gal ${V.cfg.card_size || 'medium'}` });
    let n = 0; const LIMIT = 300;
    const more = () => { const frag = document.createDocumentFragment(); rows.slice(n, n + LIMIT).forEach(r => frag.append(cardEl(V.entity, r, cols, { ckLabel: true }, V))); gal.append(frag); n += LIMIT; if (n < rows.length) gal.append(h('button', { class: 'btn', onclick: e => { e.target.remove(); more(); } }, t('gallery.load_more', { n: rows.length - n }))); };
    more(); sc.append(gal);
  }, rerender, V);
  host.append(sc);
}
function renderList(host, V = S) {
  const sc = h('div', { class: 'scroll list' }); const cols = visibleCols(V).slice(0, 6);
  const rerender = () => { const top = sc.scrollTop; host.innerHTML = ''; renderList(host, V); $('.scroll', host).scrollTop = top; };
  eachBlock(sc, rows => {
    for (const r of rows) {
      const cov = valOf(r, 'cover', V);
      const pv = h('div', { class: 'pv' }); cols.forEach(f => { if (f.key === ENT(V.entity).title_field) return; const v = valOf(r, f.key, V); const n = renderVal(V.entity, f, v, true, r.id); if (n != null) pv.append(h('span', { class: `pvi${f.editable && !V.trash && !V.ro ? ' ed' : ''}${f.kind === 'auto_id' ? ' cpn' : ''}${XRF(f)}`, 'data-f': f.key, 'data-q': qCell(V.entity, f, v, r.id), onclick: f.kind === 'auto_id' ? ev => { ev.stopPropagation(); copyLater(ev.currentTarget.querySelector('.mono') || ev.currentTarget, copyText(f, v)); } : null }, ...[n].flat())); });
      sc.append(h('div', { class: `li ${r.col ? 'o-' + r.col + ' tint' : ''} ${r.m ? 'greyed' : ''}`, 'data-id': r.id, 'data-href': addrOf(V.entity, r.id), 'data-title': r.t || '', 'data-q': qRec(V.entity, r.id, r.t, cov), onclick: () => openDetail(V.entity, r.id) }, colIdx('cover', V) >= 0 ? (cov ? coverImg({ src: thumb(cov), loading: 'lazy', alt: '' }, () => h('div', { class: 'ph' })) : h('div', { class: 'ph' })) : null, h('div', { class: 'tt' }, r.t || t('table.no_title')), pv));
    }
  }, rerender, V);
  host.append(sc);
}
let dragBoardCol = null;   // gkey of the board column being dragged
let dragBoardCard = null;  // row id of the board card being dragged (a JS variable: WebKitGTK drops custom dataTransfer types)
/** Move board column `from` to the place of column `to` (both gkeys); the full order goes to the view's board_order. */
function moveBoardCol(names, from, to) {
  const all = [...names];
  for (const n of [null, ...OPTS(S.entity, S.cfg.board_by).map(o => o.name)]) if (!all.some(x => gkey(x) === gkey(n))) all.push(n);
  const i = all.findIndex(n => gkey(n) === from), j = all.findIndex(n => gkey(n) === to);
  if (i < 0 || j < 0 || i === j) return;
  all.splice(j, 0, ...all.splice(i, 1));
  S.cfg.board_order = all;
  render(); autoSave(t('col.order_saved')); renderBar();
}
function renderBoard(host, V = S) {
  const ek = V.entity; const by = V.cfg.board_by; const f = FLD(ek, by);
  if (!f) { host.append(h('div', { class: 'empty-state' }, t('board.needs_field'))); return; }
  const sc = h('div', { class: 'scroll' }); const cols = visibleCols(V);
  const opts = OPTS(ek, by).map(o => o.name);
  const hid = new Set((V.cfg.hidden_groups || []).map(gkey));
  // empty columns show by default (Notion-like); ones the view filter rules out on this field stay hidden
  const hideEmpty = V.cfg.board_hide_empty ?? false;
  const colorOf = name => OPTS(ek, by).find(o => o.name === name)?.color || 'default';
  const bucket = rows => { const b = new Map([[null, []], ...opts.map(o => [o, []])]); for (const r of rows) { const v = valOf(r, by, V) ?? null; (b.get(v) || b.set(v, []).get(v)).push(r); } return b; };
  const names = [...bucket(V.data.rows)].filter(([name, rows]) => !(name === null && !rows.length) && !(!rows.length && (hideEmpty || V.search.trim() || !filterAllows(V.cfg.filter, by, name))) && !hid.has(gkey(name))).map(([n]) => n);
  // the view's own column order (dragged headers, saved in board_order); unlisted values keep the option order after it
  const ord = (V.cfg.board_order || []).map(gkey);
  if (ord.length) { const at = n => { const i = ord.indexOf(gkey(n)); return i < 0 ? ord.length : i; }; names.sort((a, b) => at(a) - at(b)); }
  // swimlanes = sub-group (rows arrive ordered by the sub-group key)
  const lanes = [];
  if (V.cfg.sub_group && FLD(ek, V.cfg.sub_group.field)) {
    const hidS = new Set((V.cfg.hidden_sub_groups || []).map(gkey));
    for (const r of V.data.rows) { const k = gkey(r.s); let l = lanes[lanes.length - 1]; if (!l || l.k !== k) lanes.push(l = { k, key: r.s ?? null, rows: [] }); l.rows.push(r); }
    for (let i = lanes.length - 1; i >= 0; i--) if (hidS.has(lanes[i].k)) lanes.splice(i, 1);
  } else lanes.push({ k: null, rows: V.data.rows });
  sortByOrder(lanes, l => l.k, V, 'sub_group_order');
  const rerender = () => { const top = sc.scrollTop; host.innerHTML = ''; renderBoard(host, V); $('.scroll', host).scrollTop = top; };
  for (const lane of lanes) {
    const lk = 'lane/' + lane.k;
    if (lane.k !== null) { const shut = V.collapsed.has(lk); sc.append(h('div', { class: 'ghead lane', onclick: () => { shut ? V.collapsed.delete(lk) : V.collapsed.add(lk); rerender(); } }, h('span', { class: 'tw' }, shut ? '▸' : '▾'), groupLabel(lane.key, true, V), h('span', { class: 'ga' }, lane.rows.length))); if (shut) continue; }
    const board = h('div', { class: `board ${V.cfg.card_size || 'medium'} ${lane.k !== null ? 'laned' : ''}` });
    const b = bucket(lane.rows);
    for (const name of names) {
      const rows = b.get(name) || [];
      const list = h('div', { class: 'cards' });
      rows.slice(0, 200).forEach(r => list.append(cardEl(ek, r, cols, { drag: f.editable && !V.ro }, V)));
      if (rows.length > 200) list.append(h('div', { class: 'muted' }, t('more.n', { n: rows.length - 200 })));
      const ch = h('div', { class: 'ch', draggable: V.ro ? null : 'true', title: V.ro ? null : t('board.drag_hint') }, h('span', { class: 'nm', 'data-q': name ? qOpt(ek, f, name) : null }, name ? chip(ek, by, name) : h('span', { class: 'muted' }, t('group.none', { name: f.label }))), h('span', { class: 'n' }, rows.length));
      // the column background names itself wherever the cursor finds no entity — on EVERY column, filled or not:
      // head = the option name (or "No <field>" in a None lane), body = the field label. bg: yields to any record
      // element under the cursor; at_cursor: shows by the pointer, not above the tall column box (ADR 0020).
      const colTip = { kind: 'object', head: name ?? t('group.none', { name: f.label }), body: f.label, bg: true, at_cursor: true };
      const col = h('div', { class: `col ${V.cfg.color_groups && name ? 'o-' + colorOf(name) + ' tint' : ''}`, 'data-v': name ?? '', tip: colTip, 'data-tip': '' }, ch, list);
      // drag a column header onto another column to move it there (saved in the view, like the table's column drag)
      const me = gkey(name);
      if (V.ro) { board.append(col); continue; }
      labelDrag(ch, () => { dragBoardCol = me; });
      ch.addEventListener('dragend', () => { dragBoardCol = null; $$('.board .col.dropat').forEach(x => x.classList.remove('dropat')); });
      col.addEventListener('dragover', e => {
        if (dragBoardCol) { e.preventDefault(); if (dragBoardCol !== me) col.classList.add('dropat'); } else if (dragBoardCard != null) { e.preventDefault(); col.classList.add('drop'); }
      });
      col.addEventListener('dragleave', e => { if (!col.contains(e.relatedTarget)) col.classList.remove('drop', 'dropat'); });
      col.addEventListener('drop', async e => {
        e.preventDefault(); col.classList.remove('drop', 'dropat');
        if (dragBoardCol) { const from = dragBoardCol; dragBoardCol = null; moveBoardCol(names, from, me); return; }
        // a card dropped on another column writes the board's group field (PATCH, version-checked, audited, undoable;
        // a 409 toasts and reloads in saveField). Same column → nothing to write.
        const id = dragBoardCard; dragBoardCard = null; const r = V.data.rows.find(r => r.id === id); if (!r) return;
        if (gkey(valOf(r, by, V) ?? null) === me) return;
        await saveField(ek, r, by, name || null);
      });
      board.append(col);
    }
    if (V.ro) { sc.append(board); continue; }
    // card drag: id in a JS variable + empty text/plain (WebKitGTK delivers 'drop' only with data, like labelDrag)
    board.addEventListener('dragstart', e => { const c = e.target.closest('.card'); if (!c || dragBoardCol) return; dragBoardCard = +c.dataset.id; e.dataTransfer.setData('text/plain', ''); e.dataTransfer.effectAllowed = 'move'; });
    board.addEventListener('dragend', () => { dragBoardCard = null; $$('.board .col.drop').forEach(x => x.classList.remove('drop')); });
    sc.append(board);
  }
  host.append(sc);
}

/* ── selection + bulk ────────────────────────────────────────────────── */
let lastSel = null;
function toggleSel(id, shift) {
  if (shift && lastSel != null) {
    const ids = S.data.rows.map(r => r.id); const a = ids.indexOf(lastSel), b = ids.indexOf(id);
    ids.slice(Math.min(a, b), Math.max(a, b) + 1).forEach(i => S.sel.add(i));
  } else S.sel.has(id) ? S.sel.delete(id) : S.sel.add(id);
  lastSel = id;
  $$('#view [data-id]').forEach(el => { const on = S.sel.has(+el.dataset.id); el.classList.toggle('sel', on); const cb = $('input.check', el); if (cb) cb.checked = on; });
  renderSel();
}
function renderSel() {
  const bar = $('#selbar'); const n = S.sel.size; bar.classList.toggle('on', n > 0); bar.innerHTML = ''; if (!n) return;
  const ek = S.entity; const editable = ENT(ek).fields.filter(f => f.editable);
  // a kernel pop menu, not a native <select>: the WebKitGTK select popup closed as soon as the pointer left an
  // option, and the SSE reload rebuilds this bar (innerHTML) under an open select — a body-level .pop survives both
  const fs = h('button', { class: 'btn', type: 'button', 'aria-haspopup': 'menu', onclick: ev => {
    const b = ev.currentTarget; if (openPop?._anchor === b) { closePop(); return; }
    pop(b, p => {
      p.classList.add('ctx'); p.setAttribute('role', 'menu');
      for (const f of editable) p.append(h('button', { class: 'mi', type: 'button', role: 'menuitem', onclick: e2 => { e2.stopPropagation(); closePop(); bulkEdit(b.isConnected ? b : ($('#selbar [aria-haspopup]') || b), f); } }, h('span', {}, FL(f))));
    });
  } }, t('sel.set_property'));
  bar.append(h('b', {}, t('sel.n_selected', { n })), fs,
    ...actionButtons(ek, 'selection', { get ids() { return [...S.sel]; }, n, live: !S.trash, after: () => load(true) }),
    S.trash ? h('button', { class: 'btn', onclick: () => trash(true) }, t('sel.restore')) : h('button', { class: 'btn danger', onclick: () => trash(false) }, t('sel.to_trash')),
    h('button', { class: 'btn', onclick: () => { S.sel.clear(); render(); renderSel(); } }, t('sel.clear')));
}
function bulkEdit(anchor, f) {
  const fake = { id: 0, v: null, c: [] };
  editor(anchor, S.entity, f, undefined, async val => {
    const r = await api(`/api/bulk/${S.entity}`, { body: { ids: [...S.sel], changes: { [f.key]: val } } }).catch(fail);
    if (r) { syncNewOptions(S.entity, f.key, val); pushUndo(r.batch, t('sel.set_n', { n: S.sel.size, field: f.label })); load(true); }
  }, fake);
}
async function trash(restore) {
  const ids = [...S.sel];
  if (!restore && !await ask(t('sel.to_trash_confirm', { n: ids.length }), t('sel.to_trash'))) return;
  const r = await api(`/api/trash/${S.entity}`, { body: { ids, restore } }).catch(fail);
  if (r) { S.sel.clear(); pushUndo(r.batch, restore ? t('sel.restored', { n: ids.length }) : t('sel.deleted_n', { n: ids.length })); load(true); }
}

/* ── editing ─────────────────────────────────────────────────────────── */
function pushUndo(batch, label) {
  if (!batch) return;
  S.undo.push(batch); if (S.undo.length > 50) S.undo.shift();
  toast(label, '', [t('undo.action'), () => doUndo(batch)]);
}
// An undo entry is a server batch id (core undo) or an async function (module-own undo, e.g. a Lab run delete).
// After every undo 'zw:undone' fires, so open overlays (Image Lab) can repaint.
async function doUndo(batch) {
  batch = batch ?? S.undo.pop(); if (!batch) { toast(t('undo.nothing')); return; }
  S.undo = S.undo.filter(b => b !== batch);
  if (typeof batch === 'function') {
    try { await batch(); } catch (e) { fail(e); return; }
    toast(t('undo.done'));
  } else {
    const r = await api('/api/undo', { body: { batch } }).catch(fail);
    if (!r) return;
    toast(t('undo.done_n', { n: r.undone })); api('/api/meta').then(m2 => { M.options = m2.options; });
  }
  load(true); if (S.detail) openDetail(S.detail.entity, S.detail.id, true);
  document.dispatchEvent(new CustomEvent('zw:undone'));
}
/** A save that typed a new select/multi value created that option on the server: refresh this tab's option
 *  list so the new tag shows in every dropdown (other tabs get it via SSE). */
function syncNewOptions(ek, key, val) {
  const f = FLD(ek, key); if (!f || !['select', 'multi'].includes(f.kind) || val == null) return;
  const have = new Set(OPTS(ek, key).map(o => o.name));
  if ((Array.isArray(val) ? val : [val]).some(v => typeof v === 'string' && v.trim() && !have.has(v.trim())))
    api('/api/meta').then(m2 => { M.options = m2.options; });
}
async function saveField(ek, row, key, val) {
  try {
    const r = await api(`/api/rows/${ek}/${row.id}`, { method: 'PATCH', body: { version: row.v, changes: { [key]: val } } });
    row.v = r.version; syncNewOptions(ek, key, val); pushUndo(r.batch, t('field.saved', { field: FLD(ek, key)?.label || t('view.note') }));
    if (ek === S.entity) load(true);
    if (S.detail && S.detail.entity === ek && S.detail.id === row.id) openDetail(ek, row.id, true);
    return true;
  } catch (e) { fail(e); if (e.status === 409) { load(true); if (S.detail) openDetail(S.detail.entity, S.detail.id, true); } return false; }
}
function editCell(cell, ek, row, f) {
  const cur = valOf(row, f.key);
  editor(cell, ek, f, cur, v => saveField(ek, row, f.key, v), row);
}
let openEditor = null;
// A multi-select editor sets openEditor._commit: closing it any way but „Leeren“ saves the picked set (0.10.41).
function closeEditor() { const c = openEditor?._commit; openEditor?.remove(); openEditor = null; c?.(); }
document.addEventListener('mousedown', e => { if (justDragged()) return; if (openEditor && !openEditor.contains(e.target)) closeEditor(); popToggle = null; if (openPop && !openPop.dataset.sticky && !openPop.contains(e.target) && !e.target.closest('.pop,.cell-editor')) { if (openPop._anchor?.contains(e.target)) popToggle = openPop._anchor; closePop(); } });
// A press on the button that opened the open popover closes it; swallow the click that follows so the button doesn't
// reopen it — except for hover-popped tools (data-hoverpop): their click is their own action, not a toggle.
let popToggle = null;
document.addEventListener('click', e => { if (popToggle?.contains(e.target) && !popToggle.matches('[data-hoverpop]')) { e.stopPropagation(); e.preventDefault(); } popToggle = null; }, true);

/** Generic value editor anchored at an element. commit(value) is called with the new value. */
function editor(anchor, ek, f, cur, commit, row) {
  closeEditor();
  const box = h('div', { class: 'cell-editor' });
  const rect = anchor.getBoundingClientRect();
  box.style.left = Math.min(rect.left, innerWidth - 400) + 'px';
  box.style.top = Math.min(rect.top, innerHeight - 340) + 'px';
  box.style.minWidth = Math.max(240, rect.width) + 'px';
  const done = v => { box._commit = null; closeEditor(); commit(v); };
  const k = f.kind;
  if (k === 'checkbox') { closeEditor(); commit(!cur); return; }
  // Phone: one input per number (stored one per line, write.rs); „+ Nummer“ adds one, ✕ removes one, Enter saves all.
  if (k === 'phone') {
    const list = h('div', { class: 'ph-list' });
    const save = () => done([...list.querySelectorAll('input')].map(i => i.value));
    const add = val => {
      const inp = h('input', { class: 'inp', type: 'tel' }); inp.value = val;
      inp.addEventListener('keydown', e => { if (e.key === 'Escape') closeEditor(); if (e.key === 'Enter') { e.preventDefault(); save(); } });
      const row = h('div', { class: 'ph-row' }, inp, h('button', { class: 'ms-x', type: 'button', title: t('ms.remove'), 'aria-label': t('ms.remove'), onmousedown: e => e.preventDefault(), onclick: () => { row.remove(); (list.querySelector('input') || add('')).focus(); } }, '✕'));
      list.append(row); return inp;
    };
    phonesOf(cur).forEach(add); if (!list.firstChild) add('');
    box.append(list, h('div', { class: 'row' }, h('button', { class: 'btn sm primary', onclick: save }, t('save')), h('button', { class: 'btn sm', onclick: () => add('').focus() }, t('phone.add')), h('button', { class: 'btn sm', onclick: () => done(null) }, t('ms.clear'))));
    document.body.append(box); openEditor = box; list.querySelector('input').focus();
    return;
  }
  if (TEXTK.has(k) || NUMK.has(k) || k === 'date') {
    const multiline = k === 'text';
    const inp = multiline ? h('textarea', { class: 'inp' }) : h('input', { class: 'inp', type: k === 'date' ? 'date' : 'text', inputmode: NUMK.has(k) ? 'decimal' : null });
    inp.value = cur == null ? '' : (k === 'date' ? String(cur).slice(0, 10) : NUMK.has(k) ? String(cur).replace('.', ',') : cur);
    inp.addEventListener('keydown', e => {
      if (e.key === 'Escape') closeEditor();
      if (e.key === 'Enter' && (!multiline || e.ctrlKey || e.metaKey)) { e.preventDefault(); done(inp.value); }
    });
    box.append(inp, h('div', { class: 'row' }, h('button', { class: 'btn sm primary', onclick: () => done(inp.value) }, t('save')), h('button', { class: 'btn sm', onclick: () => done(k === 'title' ? '' : null) }, t('ms.clear')), multiline ? h('span', { class: 'muted', style: 'font-size:var(--fs-xs)' }, zw.keys.display('dialog.submit')) : null));
    document.body.append(box); openEditor = box; inp.focus(); inp.select?.();
    return;
  }
  if (['select', 'status', 'multi'].includes(k)) {
    const multi = k === 'multi';
    let sel = new Set(multi ? (cur || []) : (cur ? [cur] : []));
    const inp = h('input', { class: 'inp', placeholder: k === 'status' ? t('ms.search') : t('ms.search_or_new') });
    const list = h('div', { class: 'opts' });
    let hl = 0;
    // Multi: the current values as chips with ✕, so one can be removed without hunting for it in the list.
    const chosen = multi ? h('div', { class: 'ms-chosen' }) : null;
    const draw = () => {
      if (chosen) {
        chosen.innerHTML = '';
        if (!sel.size) chosen.append(h('span', { class: 'muted', style: 'font-size:var(--fs-sm)' }, t('ms.none_chosen')));
        [...sel].forEach(name => {
          const c = chip(ek, f.key, name);
          c.classList.add('ms-chip');
          c.append(h('button', { class: 'ms-x', type: 'button', title: t('ms.remove'), 'aria-label': t('ms.remove_aria', { name }), onmousedown: e => e.preventDefault(), onclick: e => { e.stopPropagation(); sel.delete(name); draw(); inp.focus(); } }, '✕'));
          chosen.append(c);
        });
      }
      const q = inp.value.trim().toLowerCase();
      const opts = OPTS(ek, f.key).filter(o => !q || o.name.toLowerCase().includes(q));
      list.innerHTML = '';
      if (q && k !== 'status' && !OPTS(ek, f.key).some(o => o.name.toLowerCase() === q)) opts.push({ name: inp.value.trim(), color: 'default', isNew: true });
      opts.forEach((o, i) => list.append(h('div', { class: `opt ${i === hl ? 'hl' : ''}`, onclick: () => pick(o.name) }, multi ? h('input', { type: 'checkbox', class: 'check', checked: sel.has(o.name) }) : null, o.isNew ? t('ms.create_option', { name: o.name }) : chip(ek, f.key, o.name),
        // ✕ on every option = retire it (delete from the option list, strip it from all rows). Status options are
        // workflow states, so they get none. Removing a value from this field only: the chips above / click the row.
        // ⋯ = Notion's option menu: rename + colour (status: colour only).
        !o.isNew ? h('button', { class: 'ms-x opt-x opt-edit', type: 'button', title: t('ms.edit_option'), 'aria-label': t('ms.edit_option_aria', { name: o.name }), onmousedown: e => e.preventDefault(), onclick: e => { e.stopPropagation(); editOpt(o, e.currentTarget); } }, '⋯') : null,
        !o.isNew && k !== 'status' ? h('button', { class: 'ms-x opt-x', type: 'button', title: t('ms.delete_option'), 'aria-label': t('ms.delete_option_aria', { name: o.name }), onmousedown: e => e.preventDefault(), onclick: e => { e.stopPropagation(); retire(o.name); } }, '✕') : null)));
      list._opts = opts;
    };
    const retire = async name => {
      const url = `/api/options/${ek}/${f.key}/delete`;
      const d = await api(url, { body: { name, dry: true } }).catch(fail); if (!d) return;
      const where = d.rows ? t('opt.used_in', { n: d.rows, noun: d.rows === 1 ? ENT(ek).singular : ENT(ek).label }) : t('opt.unused');
      if (!await ask(t('ms.delete_option_confirm', { name, field: f.label, where }), t('delete'))) { inp.focus(); return; }
      const r = await api(url, { body: { name } }).catch(fail); if (!r) return;
      const key = `${ek}.${f.key}`; M.options[key] = (M.options[key] || []).filter(o => o.name !== name);
      // The open row carried it -> the server already stripped it and bumped the row version: close (saving now
      // would conflict) and reload the detail. Otherwise keep editing.
      if (sel.has(name)) { box._commit = null; closeEditor(); if (S.detail) openDetail(S.detail.entity, S.detail.id, true); } else { draw(); inp.focus(); }
      if (r.batch) pushUndo(r.batch, t('ms.option_deleted', { name, n: r.rows })); else toast(t('ms.option_deleted_0', { name }));
      if (ek === S.entity) load(true);
    };
    // Option menu (like Notion): name field + colour list. Rename rewrites every row carrying it and the saved
    // views (server, one undo step); colour applies at once. The menu replaces the option list until closed.
    const editOpt = (o, anchor) => {
      const src = f.options_from ? f.options_from : [ek, f.key];
      const url = `/api/options/${src[0]}/${src[1]}/edit`;
      const name = h('input', { class: 'inp', value: o.name, disabled: k === 'status' || !!f.options_from });
      let color = o.color || 'default';
      const save = async (body, close) => {
        const r = await api(url, { body: { name: o.name, ...body } }).catch(fail); if (!r) return false;
        const m2 = await api('/api/meta').catch(() => null); if (m2) M.options = m2.options;
        if (body.new_name) {
          const nn = body.new_name;
          if (sel.has(o.name)) { sel.delete(o.name); sel.add(nn); }
          if (r.batch) pushUndo(r.batch, t('ms.option_renamed_n', { old: o.name, new: nn, n: r.rows })); else toast(t('ms.option_renamed', { name: nn }));
          o = { ...o, name: nn };
          // the open row carried it -> its version moved on the server: close and reload instead of saving stale
          if (r.rows && S.detail) { box._commit = null; closeEditor(); openDetail(S.detail.entity, S.detail.id, true); if ((src[0]) === S.entity) load(true); return true; }
          if (src[0] === S.entity) load(true);
        } else if (src[0] === S.entity) load(true);
        if (close) back();
        return true;
      };
      const rename = () => { const nn = name.value.trim(); if (!nn || nn === o.name) return back(); save({ new_name: nn }, true); };
      name.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); rename(); } if (e.key === 'Escape') { e.stopPropagation(); back(); } });
      const colors = h('div', { class: 'opt-colors' });
      const drawColors = () => { colors.innerHTML = ''; NCOLORS.forEach(([c, l]) => colors.append(h('div', { class: `opt ${c === color ? 'hl' : ''}`, onclick: async () => { if (await save({ color: c })) { color = c; drawColors(); } } }, h('span', { class: `chip o-${c}`, style: 'width:14px;height:14px;padding:0' }), l, c === color ? h('span', { style: 'margin-left:auto' }, '✓') : null))); };
      drawColors();
      const menu = h('div', { class: 'opt-menu' },
        h('div', { class: 'rowf' }, h('button', { class: 'btn sm', onclick: () => back() }, '←'), h('b', {}, t('ms.edit_option'))),
        name, k === 'status' ? h('div', { class: 'muted small' }, t('ms.status_color_only')) : null,
        h('div', { class: 'muted small', style: 'margin-top:6px' }, t('ms.color')), colors,
        h('div', { class: 'row' }, k !== 'status' && !f.options_from ? h('button', { class: 'btn sm primary', onclick: rename }, t('view.rename')) : null,
          k !== 'status' ? h('button', { class: 'btn sm', onclick: () => { back(); retire(o.name); } }, t('delete')) : null));
      const back = () => { menu.remove(); [...box.children].forEach(c => c.style.display = ''); draw(); inp.focus(); };
      [...box.children].forEach(c => c.style.display = 'none');
      box.append(menu); name.focus(); name.select();
    };
    const pick = name => { if (!multi) return done(sel.has(name) ? null : name); sel.has(name) ? sel.delete(name) : sel.add(name); inp.value = ''; draw(); };
    inp.addEventListener('input', () => { hl = 0; draw(); });
    inp.addEventListener('keydown', e => {
      if (e.key === 'Escape') { if (multi) done([...sel]); else closeEditor(); }
      if (e.key === 'ArrowDown') { hl = Math.min(hl + 1, list._opts.length - 1); draw(); e.preventDefault(); }
      if (e.key === 'ArrowUp') { hl = Math.max(hl - 1, 0); draw(); e.preventDefault(); }
      if (e.key === 'Enter') { const o = list._opts[hl]; if (o) pick(o.name); else if (multi) done([...sel]); e.preventDefault(); }
    });
    if (chosen) box.append(chosen);
    box.append(inp, list, h('div', { class: 'row' }, h('button', { class: 'btn sm', onclick: () => done(multi ? [] : null) }, t('ms.clear'))));
    // Multi: no „Übernehmen“ button — clicking outside (or Esc/Enter) saves; unchanged picks save nothing.
    const orig = JSON.stringify([...sel].sort());
    if (multi) box._commit = () => { if (JSON.stringify([...sel].sort()) !== orig) commit([...sel]); };
    document.body.append(box); openEditor = box; draw(); inp.focus();
    return;
  }
  if (k === 'relation') {
    const many = f.rel.many;
    let cur2 = (cur || []).map(r => ({ id: r.id, t: r.t }));
    const chosen = h('div', {});
    const drawChosen = () => { chosen.innerHTML = ''; cur2.forEach(r => chosen.append(h('span', { class: 'chip', style: 'cursor:pointer', title: t('ms.remove'), onclick: () => { if (!many) return done(null); cur2 = cur2.filter(x => x.id !== r.id); drawChosen(); } }, r.t || '#' + r.id, ' ✕'))); };   // single: ✕ = remove + save (no Übernehmen there)
    const take = r => { if (many) { if (!cur2.some(x => x.id === r.id)) cur2.push(r); drawChosen(); } else done(r.id); };
    const { inp, list, search } = searchPicker({ entity: f.rel.target, onPick: take, create: true, clearOnPick: false });
    inp.addEventListener('keydown', e => { if (e.key === 'Escape') closeEditor(); });
    box.append(chosen, inp, list, h('div', { class: 'row' }, many ? h('button', { class: 'btn sm primary', onclick: () => done(cur2.map(r => r.id)) }, t('ms.apply')) : null, h('button', { class: 'btn sm', onclick: () => done(many ? [] : null) }, t('ms.clear'))));
    document.body.append(box); openEditor = box; drawChosen(); search(); inp.focus();
  }
}

/** Create a row of `ek` (default: the open entity) and open it. From a quickbar `create` slot `ek` may differ from the
 *  open list: then the list is not reloaded and S stays untouched — only the new record opens (ADR 0021). */
async function newRow(ek = S.entity) {
  const e = ENT(ek); if (!e) return;
  const values = {};
  if (e.title_field && FLD(ek, e.title_field)?.editable) {
    const name = await askText(t('name.prompt', { singular: e.singular })); if (name == null) return; values[e.title_field] = name;
  }
  const r = await api(`/api/rows/${ek}`, { body: { values } }).catch(fail);
  if (r) { pushUndo(r.batch, t('row.created', { singular: e.singular })); if (ek === S.entity && !S.review) await load(true); openDetail(ek, r.id, false, ''); }   // plain click-open → desktop window; '' title = fresh row, no label yet
}

/* ── popovers: filter / sort / group / columns / aggs ────────────────── */
let openPop = null;
function closePop() { openPop?.remove(); openPop = null; }
/** `sticky`: an outside click does NOT close it (running jobs, forms with typed input) — only its own
 *  Close/Abbrechen button, Esc, or opening another popover. */
function pop(anchor, build, sticky = false, at = null) {
  closePop();
  const p = h('div', { class: 'pop' }); if (sticky) p.dataset.sticky = '1'; build(p);
  if (at) {   // at the pointer (context menu, ADR 0013): kept inside the viewport once its size is known
    p.style.left = at.x + 'px'; p.style.top = at.y + 'px';
    document.body.append(p);
    p.style.left = Math.max(4, Math.min(at.x, innerWidth - p.offsetWidth - 4)) + 'px';
    p.style.top = Math.max(4, Math.min(at.y, innerHeight - p.offsetHeight - 4)) + 'px';
  } else {
    const r = anchor.getBoundingClientRect();
    p.style.left = Math.max(4, Math.min(r.left, innerWidth - 420)) + 'px';
    p.style.top = (r.bottom + 4) + 'px';
    document.body.append(p);
  }
  openPop = p; p._anchor = anchor; // a click on its own button toggles via the button, not this outside-click
  return p;
}

/* ── forms (ADR 0033) ────────────────────────────────────────────────────
   A module declares a form: zw.forms['<module>.<id>'] = { title: string | (params) => string, size: [w, h],
   build(host, params, done) }. params are strings (ids travel in the address — the form fetches its own rows);
   done(result) closes it, result = { batch, label, …form data } (or nothing). zw.form(id, params, onDone) opens one:
   onDone(result) runs in the window that asked (a job started from the result is watched there, not in the closing
   form window); desktop → a
   utility window of kind 'form' (#form=<id>&…, centred by the shell); browser → a centred modal running the same
   build(). Menus anchored to a button stay pop(). The result reaches the window that asked: it gets the undo toast
   (pushUndo) and every window repaints its table / open record (BroadcastChannel 'zw-form', same origin). */
zw.forms ||= {};
const FORM_SIZE = [400, 360];
const WIN_ID = Math.random().toString(36).slice(2, 10);   // this window, so a form window's result finds its opener
const formBus = window.BroadcastChannel ? new BroadcastChannel('zw-form') : null;
const formTitle = (spec, params) => (typeof spec.title === 'function' ? spec.title(params) : spec.title) || '';
function formRefresh() { if (!detailWin()) load(true); if (S.detail) openDetail(S.detail.entity, S.detail.id, true); }
const FORM_CB = new Map();   // request id → onDone of a form this window opened
let formSeq = 0;
function formResult(r, req) {
  const cb = req != null && FORM_CB.get(req); if (req != null) FORM_CB.delete(req);
  if (r?.batch) pushUndo(r.batch, r.label || '');
  if (r?.batch) formRefresh();
  if (cb) cb(r);
}
formBus?.addEventListener('message', ev => {
  const m = ev.data; if (m?.kind !== 'form-done' || S.win?.kind === 'form') return;
  if (m.opener === WIN_ID) formResult(m.result, m.req); else if (m.result?.batch) formRefresh();   // others: repaint only
});
zw.form = (id, params = {}, onDone = null) => {
  const spec = zw.forms[id]; if (!spec) { toast(t('form.unknown', { id }), 'err'); return; }
  closePop();
  const q = new URLSearchParams({ form: id });
  for (const [k, v] of Object.entries(params)) if (v != null && v !== '') q.set(k, Array.isArray(v) ? v.join(',') : String(v));
  const req = String(++formSeq); FORM_CB.set(req, onDone || null);
  if (TAURI) { q.set('opener', `${WIN_ID}.${req}`); openIn('#' + q, 'window', formTitle(spec, params), { size: spec.size || FORM_SIZE }); return; }
  q.delete('form'); formModal(spec, Object.fromEntries(q), req);   // the same string params as the window path
};
/** Browser path: a centred modal over the window (ADR 0029 §4). Esc / Cancel close it; the backdrop does not
 *  (typed input must not vanish on a stray click). */
function formModal(spec, params, req) {
  const prev = document.activeElement;
  let shut = false;
  const host = h('div', { class: 'zw-form', role: 'dialog', 'aria-modal': 'true' });
  const bg = h('div', { class: 'ask-bg form-bg' }, host);
  const done = r => { if (shut) return; shut = true; document.removeEventListener('keydown', k, true); bg.remove(); prev?.focus?.(); if (r) formResult(r, req); else FORM_CB.delete(req); };
  const k = e => { if (e.key === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); done(); } };
  const [w, hh] = spec.size || FORM_SIZE;
  host.style.width = `min(${w}px, 94vw)`; host.style.minHeight = `min(${Math.round(hh * 0.6)}px, 60vh)`;
  document.addEventListener('keydown', k, true);
  document.body.append(bg);
  spec.build(host, params, done);
}
/** Desktop path, at boot of a 'form' window: only the form fills the window. done() hands the result to the
 *  opener (bus) and closes this window — once (a second close_window would close the now-focused opener). */
function formWindow(q) {
  const id = q.get('form'), spec = zw.forms[id], [opener, req] = (q.get('opener') || '').split('.');
  const params = Object.fromEntries([...q].filter(([k]) => k !== 'form' && k !== 'opener'));
  const host = h('div', { class: 'zw-form' });
  document.body.append(host);
  if (!spec) { host.append(h('div', { class: 'muted' }, t('form.unknown', { id }))); return; }
  document.title = formTitle(spec, params);
  let shut = false;
  S.win.close = r => { if (shut) return; shut = true; if (r) formBus?.postMessage({ kind: 'form-done', opener, req, result: r }); closeRecWin(); };
  host.addEventListener('keydown', e => { if (e.key === 'Escape' && !e.defaultPrevented) { e.preventDefault(); e.stopPropagation(); S.win.close(); } });
  spec.build(host, params, S.win.close);
}
const CMPS = {
  text: [['contains', t('op.contains')], ['not_contains', t('op.not_contains')], ['eq', t('op.is')], ['starts', t('op.starts_with')], ['empty', t('op.is_empty')], ['not_empty', t('op.is_not_empty')]],
  num: [['eq', '='], ['neq', '≠'], ['gt', '>'], ['gte', '≥'], ['lt', '<'], ['lte', '≤'], ['empty', t('op.is_empty')], ['not_empty', t('op.is_not_empty')]],
  sel: [['is_any', t('op.is')], ['is_none', t('op.is_not')], ['group_is', t('op.group_is')], ['empty', t('op.is_empty')], ['not_empty', t('op.is_not_empty')]],
  multi: [['has_any', t('op.contains')], ['has_none', t('op.not_contains')], ['has_all', t('op.has_all')], ['empty', t('op.is_empty')], ['not_empty', t('op.is_not_empty')]],
  date: [['relative', t('op.period')], ['on', t('op.on')], ['before', t('op.before')], ['after', t('op.after')], ['on_or_after', t('op.from')], ['on_or_before', t('op.to')], ['empty', t('op.is_empty')], ['not_empty', t('op.is_not_empty')]],
  check: [['eq', t('op.is')]],
  rel: [['contains', t('op.contains_text')], ['rel_has', t('op.linked_to')], ['empty', t('op.is_empty')], ['not_empty', t('op.is_not_empty')]],
};
const REL_DATES = [['today', t('date.today')], ['yesterday', t('date.yesterday')], ['this_week', t('date.this_week')], ['last_week', t('date.last_week')], ['this_month', t('date.this_month')], ['last_month', t('date.last_month')], ['this_year', t('date.this_year')], ['last_year', t('date.last_year')], ['past_7_days', t('date.past_7_days')], ['past_30_days', t('date.past_30_days')], ['past_year', t('date.past_year')], ['next_7_days', t('date.next_7_days')], ['next_30_days', t('date.next_30_days')]];
function cmpsFor(f) {
  const k = f?.kind;
  if (TEXTK.has(k)) return CMPS.text; if (NUMK.has(k)) return CMPS.num;
  if (k === 'select' || k === 'status') return k === 'status' ? CMPS.sel : CMPS.sel.filter(c => c[0] !== 'group_is');
  if (k === 'multi') return CMPS.multi; if (['date', 'created', 'edited'].includes(k)) return CMPS.date;
  if (k === 'checkbox') return CMPS.check; if (k === 'relation') return CMPS.rel; return CMPS.text;
}
/** Filter tree editor (shared by the Filter popover, the settings panel and colour rules).
 *  Groups nest up to 3 levels below the root, like Notion. */
function filterEditor(root, apply) {
  const ek = S.entity;
  const fields = ENT(ek).fields.filter(f => f.kind !== 'image');
  const cond0 = () => { const f0 = fields[0]; return { field: f0.key, cmp: cmpsFor(f0)[0][0], value: null }; };
  const drawGroup = (g, depth) => {
    const wrap = h('div', { class: depth ? 'fgroup' : '' });
    g.items.forEach((it, i) => {
      const conj = i === 0 ? h('span', { class: 'muted', style: 'width:42px' }, t('filter.where_conj')) : i === 1 ? h('select', { class: 'inp', style: 'width:60px', onchange: e => { g.op = e.target.value; apply(); } }, h('option', { value: 'and', selected: g.op !== 'or' }, t('filter.and')), h('option', { value: 'or', selected: g.op === 'or' }, t('filter.or'))) : h('span', { class: 'muted', style: 'width:42px' }, g.op === 'or' ? t('filter.or') : t('filter.and'));
      if (it.items) { wrap.append(h('div', { class: 'rowf' }, conj, h('span', { class: 'muted' }, t('filter.group_n', { n: depth + 1 })), h('button', { class: 'btn sm', title: t('filter.remove_group'), onclick: () => { g.items.splice(i, 1); apply(); } }, '✕')), drawGroup(it, depth + 1)); return; }
      const f = FLD(ek, it.field);
      const fs = h('select', { class: 'inp', onchange: e => { it.field = e.target.value; it.cmp = cmpsFor(FLD(ek, it.field))[0][0]; it.value = null; apply(); } }, fields.map(x => h('option', { value: x.key, selected: x.key === it.field }, x.label)));
      const cs = h('select', { class: 'inp', onchange: e => { it.cmp = e.target.value; it.value = null; apply(); } }, cmpsFor(f).map(([c, l]) => h('option', { value: c, selected: c === it.cmp }, l)));
      const row = h('div', { class: 'rowf' }, conj, fs, cs);
      if (!['empty', 'not_empty'].includes(it.cmp)) row.append(valueInput(ek, f, it));
      row.append(h('button', { class: 'btn sm', title: t('filter.remove_cond'), onclick: () => { g.items.splice(i, 1); apply(); } }, '✕'));
      wrap.append(row);
    });
    wrap.append(h('div', { class: 'rowf' },
      h('button', { class: 'btn sm', onclick: () => { g.items.push(cond0()); apply(); } }, t('filter.add_cond')),
      depth < 3 ? h('button', { class: 'btn sm', onclick: () => { g.items.push({ op: 'or', items: [cond0()] }); apply(); } }, t('filter.add_group')) : null));
    return wrap;
  };
  return drawGroup(root, 0);
}
function ensureFilterRoot() {
  if (!S.cfg.filter) S.cfg.filter = { op: 'and', items: [] };
  if (!S.cfg.filter.items) S.cfg.filter = { op: 'and', items: [S.cfg.filter] };
  return S.cfg.filter;
}
function filterPop(anchor) {
  ensureFilterRoot();
  const build = p => { p.innerHTML = ''; p.append(h('div', { class: 'h' }, t('filter.where')), filterEditor(S.cfg.filter, apply)); };
  const apply = () => { build(openPop); load(); autoSave(); renderBarKeepPop(); };
  pop(anchor, build);
}
function valueInput(ek, f, it) {
  const k = f?.kind;
  const set = v => { it.value = v; clearTimeout(set.t); set.t = setTimeout(() => { load(); autoSave(); renderBarKeepPop(); }, 250); };
  if (k === 'checkbox') return h('select', { class: 'inp', onchange: e => set(e.target.value === 'true') }, h('option', { value: 'true', selected: it.value !== false }, t('filter.checked')), h('option', { value: 'false', selected: it.value === false }, t('filter.not_checked')));
  if (['select', 'status', 'multi'].includes(k) || (k === 'select')) {
    const opts = it.cmp === 'group_is' ? [...new Set(OPTS(ek, f.key).map(o => o.group).filter(Boolean))].map(g => ({ name: g })) : OPTS(ek, f.key);
    const cur = new Set(Array.isArray(it.value) ? it.value : it.value ? [it.value] : []);
    // one option per line; drag the ⋮⋮ grip or use ↑/↓ to change the option order (saved for the field everywhere)
    const box = h('div', { class: 'fvals' });
    const src = f.options_from || [ek, f.key];
    const canMove = it.cmp !== 'group_is';
    const move = (from, to) => {
      const a = [...OPTS(ek, f.key)]; if (to < 0 || to >= a.length || from === to) return;
      const [x] = a.splice(from, 1); a.splice(to, 0, x);
      M.options[src.join('.')] = a; draw();
      // redraw the view behind the popover: board columns + grouped tables follow the option order
      api(`/api/options/${src[0]}/${src[1]}/order`, { body: { names: a.map(o => o.name) } }).then(() => load(true)).catch(fail);
    };
    let dragI = null;
    const draw = () => {
      box.innerHTML = '';
      const list = it.cmp === 'group_is' ? opts : OPTS(ek, f.key);
      list.forEach((o, i) => {
        const row = h('div', { class: 'colrow fval' },
          canMove ? h('span', { class: 'grip muted', title: t('opt.drag_sort') }, '⋮⋮') : null,
          h('label', { class: 'grow fval-l', 'data-q': qOpt(ek, f, o.name) }, h('input', { type: 'checkbox', class: 'check', checked: cur.has(o.name), onchange: e => { e.target.checked ? cur.add(o.name) : cur.delete(o.name); set([...cur]); } }), it.cmp === 'group_is' ? o.name : chip(ek, f.key, o.name)),
          canMove ? h('button', { class: 'btn sm', title: t('move.up'), disabled: i === 0, onclick: () => move(i, i - 1) }, '↑') : null,
          canMove ? h('button', { class: 'btn sm', title: t('move.down'), disabled: i === list.length - 1, onclick: () => move(i, i + 1) }, '↓') : null);
        if (canMove) {
          row.draggable = true;
          row.addEventListener('dragstart', e => { dragI = i; e.dataTransfer.effectAllowed = 'move'; e.stopPropagation(); });
          row.addEventListener('dragover', e => { e.preventDefault(); row.classList.add('drop'); });
          row.addEventListener('dragleave', () => row.classList.remove('drop'));
          row.addEventListener('drop', e => { e.preventDefault(); e.stopPropagation(); row.classList.remove('drop'); if (dragI != null) move(dragI, i); dragI = null; });
        }
        box.append(row);
      });
    };
    draw();
    return box;
  }
  if (['date', 'created', 'edited'].includes(k)) {
    if (it.cmp === 'relative') { if (!it.value) it.value = 'this_month'; return h('select', { class: 'inp', onchange: e => set(e.target.value) }, REL_DATES.map(([v, l]) => h('option', { value: v, selected: it.value === v }, l))); }
    return h('input', { class: 'inp', type: 'date', value: it.value || '', onchange: e => set(e.target.value) });
  }
  if (k === 'relation' && it.cmp === 'rel_has') {
    const lab = h('button', { class: 'btn sm' }, it.value?.length ? t('ms.chosen_n', { n: it.value.length }) : t('choose'));
    lab.addEventListener('click', () => editor(lab, ek, { ...f, rel: { ...f.rel, many: true } }, (it.value || []).map(id => ({ id, t: '#' + id })), v => { set(v); lab.textContent = t('ms.chosen_n', { n: v.length }); }));
    return lab;
  }
  return h('input', { class: 'inp', value: it.value ?? '', style: 'width:140px', inputmode: NUMK.has(k) ? 'decimal' : null, oninput: e => set(NUMK.has(k) ? (e.target.value === '' ? null : +e.target.value.replace(',', '.')) : e.target.value) });
}
function renderBarKeepPop() { const p = openPop; openPop = null; renderBar(); openPop = p; }
function sortEditor(apply0) {
  const apply = () => { S.hsort = null; apply0(); };   // editing the saved sort drops a header-click sort
  const ek = S.entity; const fields = ENT(ek).fields.filter(f => f.kind !== 'image');
  const box = h('div', {});
  (S.cfg.sorts || []).forEach((s, i) => box.append(h('div', { class: 'rowf' },
    h('select', { class: 'inp', onchange: e => { s.field = e.target.value; apply(); } }, fields.map(f => h('option', { value: f.key, selected: f.key === s.field }, FL(f)))),
    h('select', { class: 'inp', onchange: e => { s.dir = e.target.value; apply(); } }, h('option', { value: 'asc', selected: s.dir !== 'desc' }, t('sort.asc')), h('option', { value: 'desc', selected: s.dir === 'desc' }, t('sort.desc'))),
    i > 0 ? h('button', { class: 'btn sm', title: t('move.up'), onclick: () => { const a = S.cfg.sorts; [a[i - 1], a[i]] = [a[i], a[i - 1]]; apply(); } }, '↑') : null,
    h('button', { class: 'btn sm', onclick: () => { S.cfg.sorts.splice(i, 1); apply(); } }, '✕'))));
  box.append(h('button', { class: 'btn sm', onclick: () => { (S.cfg.sorts ||= []).push({ field: fields[0].key, dir: 'asc' }); apply(); } }, t('sort.add')));
  return box;
}
function sortEditor(apply0) {
  const apply = () => { S.hsort = null; apply0(); };   // editing the saved sort drops a header-click sort
  const ek = S.entity; const fields = ENT(ek).fields.filter(f => f.kind !== 'image');
  const box = h('div', {});
  (S.cfg.sorts || []).forEach((s, i) => box.append(h('div', { class: 'rowf' },
    h('select', { class: 'inp', onchange: e => { s.field = e.target.value; apply(); } }, fields.map(f => h('option', { value: f.key, selected: f.key === s.field }, FL(f)))),
    h('select', { class: 'inp', onchange: e => { s.dir = e.target.value; apply(); } }, h('option', { value: 'asc', selected: s.dir !== 'desc' }, t('sort.asc')), h('option', { value: 'desc', selected: s.dir === 'desc' }, t('sort.desc'))),
    i > 0 ? h('button', { class: 'btn sm', title: t('move.up'), onclick: () => { const a = S.cfg.sorts; [a[i - 1], a[i]] = [a[i], a[i - 1]]; apply(); } }, '↑') : null,
    h('button', { class: 'btn sm', onclick: () => { S.cfg.sorts.splice(i, 1); apply(); } }, '✕'))));
  box.append(h('button', { class: 'btn sm', onclick: () => { (S.cfg.sorts ||= []).push({ field: fields[0].key, dir: 'asc' }); apply(); } }, t('sort.add')));
  return box;
}
function sortPop(anchor) {
  const build = p => { p.innerHTML = ''; p.append(h('div', { class: 'h' }, t('sort')), sortEditor(apply)); };
  const apply = () => { build(openPop); load(); autoSave(); renderBarKeepPop(); };
  pop(anchor, build);
}
/** Visible properties + order (drag, or ↑ on touch screens). Shared by the settings panel. */
function colEditor(apply) {
  const ek = S.entity; const all = ENT(ek).fields.filter(f => f.kind !== 'image');
  if (!S.cfg.columns?.length) S.cfg.columns = visibleCols().map(f => ({ field: f.key }));
  const box = h('div', {});
  const on = S.cfg.columns.map(c => c.field);
  const ordered = [...on.map(k => all.find(f => f.key === k)).filter(Boolean), ...all.filter(f => !on.includes(f.key))];
  let dragK = null;
  ordered.forEach(f => {
    const isOn = on.includes(f.key); const pos = on.indexOf(f.key);
    const ck = h('input', { type: 'checkbox', class: 'check', checked: isOn, onchange: e => { if (e.target.checked) S.cfg.columns.push({ field: f.key }); else S.cfg.columns = S.cfg.columns.filter(c => c.field !== f.key); apply(); } });
    // whole row toggles visibility (not only the box); the ↑ button keeps its own action
    const row = h('div', { class: 'colrow' + XRF(f), draggable: 'true', 'data-k': f.key, onclick: e => { if (!e.target.closest('input,button')) ck.click(); } }, h('span', { class: 'grip muted' }, '⋮⋮'), ck, h('span', { class: 'grow nm' }, FL(f)), f.computed ? h('span', { class: 'muted', style: 'font-size:var(--fs-xs)' }, t('computed')) : null,
      isOn && pos > 0 ? h('button', { class: 'btn sm', title: t('move.up'), onclick: () => { const a = S.cfg.columns; [a[pos - 1], a[pos]] = [a[pos], a[pos - 1]]; apply(); } }, '↑') : null);
    // labelDrag: WebKitGTK fires `drop` only with setData('text/plain') and draws a huge picture without a small drag icon
    labelDrag(row, () => { dragK = f.key; });
    row.addEventListener('dragover', e => { if (dragK == null) return; e.preventDefault(); row.classList.add('dropat'); });
    row.addEventListener('dragleave', () => row.classList.remove('dropat'));
    row.addEventListener('dragend', () => { dragK = null; box.querySelectorAll('.dropat').forEach(x => x.classList.remove('dropat')); });
    row.addEventListener('drop', e => {
      e.preventDefault(); row.classList.remove('dropat');
      const a = S.cfg.columns; const i = a.findIndex(c => c.field === dragK), j = a.findIndex(c => c.field === f.key); dragK = null;
      if (i < 0 || i === j) return;
      const [x] = a.splice(i, 1); a.splice(j < 0 ? a.length : j, 0, x); apply();   // onto a hidden property = to the end
    });
    box.append(row);
  });
  return box;
}
function aggPop(anchor, f) {
  const opts = [['', t('view.none')], ['count', t('agg.count')], ['count_empty', t('agg.empty_groups')], ['count_not_empty', t('agg.filled_groups')], ['percent_empty', t('agg.percent_empty')], ['percent_not_empty', t('agg.percent_filled')]];
  if (NUMK.has(f.kind)) opts.push(['sum', t('agg.sum')], ['avg', t('agg.average')], ['min', t('agg.minimum')], ['max', t('agg.maximum')]);
  if (f.kind === 'checkbox') opts.push(['checked', t('agg.checked')], ['percent_checked', t('agg.percent_checked')]);
  if (['date', 'created', 'edited'].includes(f.kind)) opts.push(['date_range', t('agg.date_range')]);
  pop(anchor, p => { p.append(h('div', { class: 'h' }, t('foot.label', { field: f.label }))); opts.forEach(([v, l]) => p.append(h('div', { class: 'colrow', onclick: () => { S.cfg.aggs ||= {}; if (v) S.cfg.aggs[f.key] = v; else delete S.cfg.aggs[f.key]; closePop(); changed(); } }, (S.cfg.aggs?.[f.key] || '') === v ? '● ' : '○ ', l))); });
  const p = openPop; const r = anchor.getBoundingClientRect(); p.style.top = Math.max(4, r.top - p.offsetHeight - 4) + 'px';
}

/** "+ Neu" button label per database (German article gender). */
/* ── detail page ─────────────────────────────────────────────────────── */
let detailSeq = 0;
/* 0.11.13 record-click rule (replaces 0.11.1's "plain desktop click = window"): every plain open shows the record
   in THIS window (open mode of the view, default full page). New window = double click or ⌘-click (click listeners
   near openIn). refresh=true redraws in place. */
function openDetail(ek, id, refresh = false, title = '', opt = {}) {
  // opt.chain: opened from inside the detail (relation chip, linked row) · opt.crumb: record crumb index (ADR 0015)
  const o = refresh ? {} : { ...opt, user: true, t: opt.t || title };
  // 0.11.13: no more window on a plain desktop click — the record opens here; a click-started open waits for a possible double click
  if (!refresh && Date.now() - clickOpenAt < 100) {
    clickOpenAt = 0; clearTimeout(pendingOpen);
    pendingOpen = setTimeout(() => { pendingOpen = null; openDetailPanel(ek, id, false, o); }, DBL_MS);
    return;
  }
  return openDetailPanel(ek, id, refresh, o);
}
async function openDetailPanel(ek, id, refresh = false, opt = {}) {
  if (refresh && (S.detail?.entity !== ek || S.detail?.id !== id)) return;   // a stale refresh must not cancel a newer open
  const trail = nextTrail(ek, id, opt);   // before S.detail changes: a chain open extends the chain of the record shown now
  const seq = ++detailSeq;
  const e = ENT(ek);
  const box = $('#detail'); const keepTop = refresh ? $('.db', box)?.scrollTop : 0;
  // open mode: kept while the page is open (relation clicks stay in the same frame)
  const mode = detailWin() ? 'side' : refresh || box.classList.contains('open') ? (box.dataset.mode || openMode()) : openMode();   // record window: always side (CSS makes it fill the window)
  if (!refresh) {   // instant feedback: the frame opens empty with the loader while the row loads
    box.innerHTML = ''; box.classList.add('open'); box.dataset.mode = mode;
    $('#peekbg').classList.toggle('open', mode === 'center');
    box.append(h('div', { class: 'dh' }, dhLead(mode), h('span', { class: 'muted' }, icoEl(ek, undefined, 'dico'), e.singular), crumbsRec(trail)), h('div', { class: 'db' }, waitBox()));
  }
  let d;
  try { d = await api(`/api/rows/${ek}/${id}`, opt.swr ? { swr: () => openDetailPanel(ek, id, true) } : {}); }
  catch (err) {
    if (seq !== detailSeq) return;
    if (err.offline && !refresh) { $('.db', box)?.replaceChildren(h('div', { class: 'muted pad' }, err.message)); return; }   // offline, never opened: the frame stays and says so
    if (detailWin() && !refresh) $('.db', box)?.replaceChildren(h('div', { class: 'muted' }, String(err?.message || err))); else if (!refresh) closeDetail();
    fail(err); return;
  }
  if (seq !== detailSeq || (!refresh && !box.classList.contains('open'))) return;   // superseded or closed meanwhile
  S.detail = { entity: ek, id, row: d };
  const pinned = sideSlots().find(x => sameSlot(x, { kind: 'record', id: `${ek}:${id}` }));   // a record pin's label follows the title (ADR 0010 amendment 6)
  if (pinned && d.title && pinned.label !== d.title) saveSide(sideSlots().map(x => x === pinned ? { ...x, label: d.title } : x));
  if (d.title) trail[trail.length - 1] = { ek, id, t: d.title };   // the loaded title names the current crumb
  markActive();
  box.innerHTML = ''; box.classList.add('open'); box.dataset.mode = mode;
  $('#peekbg').classList.toggle('open', mode === 'center');
  const setMode = m => { box.dataset.mode = m; $('#peekbg').classList.toggle('open', m === 'center'); openDetail(ek, id, true); };
  const row = { id, v: d.version };
  const modes = [['side', '◨', t('detail.mode_side')], ['center', '◻', t('detail.mode_center')], ['full', '⛶', t('detail.mode_full')]];
  const head = h('div', { class: 'dh', 'data-q': qRec(ek, id, d.title, d.images?.[0]?.name) },
    dhLead(mode),
    h('span', { class: 'muted' }, icoEl(ek, undefined, 'dico'), e.singular),
    crumbsRec(trail),   // ADR 0015: the walked record chain, after the kind label
    h('div', { style: 'flex:1' }),
    h('span', { class: 'modes' }, modes.map(([m, ic, t]) => h('button', { class: `btn sm ${m === mode ? 'on' : ''}`, title: t, 'data-mode': m, onclick: () => setMode(m) }, ic))),
    d.deleted_at ? h('span', { class: 'chip o-red' }, t('detail.in_trash')) : null,
    ...actionButtons(ek, 'row', { get ids() { return [id]; }, live: !d.deleted_at, after: () => openDetail(ek, id, true) }),
    ...zwHook('detailButtons', ek, d, id),
    (() => { const sl = { kind: 'record', id: `${ek}:${id}`, label: d.title || undefined }, on = isSidePinned(sl);
      return h('button', { class: `btn sm${on ? ' on' : ''}`, title: on ? t('widget.side_unpin') : t('widget.side_pin'), onclick: async () => { await toggleSide(sl); openDetail(ek, id, true); } }, on ? '📌' : '📍'); })(),
    h('button', { class: 'btn sm', title: t('ctx.copy_link'), onclick: () => { navigator.clipboard?.writeText(`${location.origin}/#e=${S.entity}&re=${ek}&row=${id}`); toast(t('toast.copied_link'), '', null, false); } }, '🔗'),
    d.deleted_at ? h('button', { class: 'btn sm', onclick: async () => { const r = await api(`/api/trash/${ek}`, { body: { ids: [id], restore: true } }).catch(fail); if (r) { pushUndo(r.batch, t('row.restored')); openDetail(ek, id, true); load(true); } } }, t('sel.restore'))
      : h('button', { class: 'btn sm danger', onclick: async () => { if (!await ask(t('sel.to_trash_q'), t('sel.to_trash'))) return; const r = await api(`/api/trash/${ek}`, { body: { ids: [id] } }).catch(fail); if (r) { if (detailWin()) { pushUndo(r.batch, t('row.deleted')); closeRecWin(t('row.trashed')); return; } pushUndo(r.batch, t('row.deleted')); closeDetail(); load(true); } } }, t('delete')));
  const body = h('div', { class: 'db', 'data-q': qRec(ek, id, d.title, d.images?.[0]?.name) });
  // title
  const tf = FLD(ek, e.title_field);
  const title = h('h2', { contenteditable: tf?.editable ? 'true' : 'false' }, d.title || t('table.no_title'));
  if (tf?.editable) {
    title.addEventListener('keydown', ev => { if (ev.key === 'Enter') { ev.preventDefault(); title.blur(); } });
    title.addEventListener('blur', () => { const t = title.textContent.trim(); if (t !== (d.title || '')) saveField(ek, row, e.title_field, t); });
  }
  body.append(title, h('div', { class: 'xr-only xr-panel', 'data-xr-panel': `${ek}:${id}` }, h('div', { class: 'muted small' }, t('xray.meta', { ek, id, version: d.version, images: (d.images || []).length, docs: (d.documents || []).length }))));
  zwHook('detailTop', ek, d, id).forEach(el => body.append(el));
  // images
  if (e.has_images) {
    const imgs = h('div', { class: 'imgs', 'data-f': 'cover' });
    const list = d.images || [];
    const send = (ids, first) => api(`/api/images/${first}`, { body: { op: 'order', order: ids, entity: ek } })
      .then(r => { pushUndo(r.batch, t('img.reordered')); openDetail(ek, id, true); load(true); }).catch(fail);
    (list).forEach((im, i) => imgs.append(h('div', { class: 'im', 'data-q': qPay({ k: 'file', e: ek, id, name: im.name }), ...stripReorderProps({ key: `img:${ek}:${id}`, sel: '.imgs', list, i, on: !d.deleted_at, out: imgDragProps(im), hint: t('img.reorder_hint'), icon: true, send }) },
      coverImg({ src: thumb(im.name, 640), loading: 'lazy', alt: im.alt || '', draggable: 'false', onclick: () => lightbox(d.images, i, { entity: ek, id, deleted: !!d.deleted_at }) }, () => h('div', { class: 'ph' }, icoEl(ek, undefined, 'cov-ic'))),
      h('div', { class: 'ia' },
        i > 0 ? h('button', { class: 'btn sm', title: t('img.set_cover'), onclick: () => api(`/api/images/${im.id}`, { body: { op: 'first', entity: ek } }).then(r => { pushUndo(r.batch, t('img.cover_set')); openDetail(ek, id, true); load(true); }).catch(fail) }, '★') : null,
        h('button', { class: 'btn sm danger', title: t('ms.remove'), onclick: async () => { if (await ask(t('img.remove_q'), t('ms.remove'))) api(`/api/images/${im.id}`, { body: { op: 'delete', entity: ek } }).then(r => { pushUndo(r.batch, t('img.removed')); openDetail(ek, id, true); load(true); }).catch(fail); } }, '✕')))));
    body.append(imgs);
  }
  const dz = h('div', { class: 'drop-zone', onclick: () => $('#filepick').click() }, t('img.add_hint', { kb: MOD }));
  dz.addEventListener('dragover', ev => { ev.preventDefault(); dz.classList.add('over'); });
  dz.addEventListener('dragleave', () => dz.classList.remove('over'));
  dz.addEventListener('drop', ev => { ev.preventDefault(); dz.classList.remove('over'); upload(ek, id, ev.dataTransfer.files); });
  body.append(dz);
  // properties
  const props = h('div', { class: 'props' });
  const groups = new Map();   // collapsed sections (field.group), e.g. "SEO & Übersetzung"
  for (const f of e.fields) {
    if (f.key === e.title_field || f.kind === 'image') continue;
    const v = d.values[f.key];
    let into = props;
    if (f.group) {
      if (!groups.has(f.group)) groups.set(f.group, { grid: h('div', { class: 'props' }), filled: 0 });
      const g = groups.get(f.group); into = g.grid; if (v != null && v !== '') g.filled++;
    }
    const node = renderVal(ek, f, v, false, id);
    // a filled relation row (key + value) is tinted in the target database's tone, so links stand out in the list
    const relRow = f.kind === 'relation' && node != null ? f.rel.target : null;
    const pv = h('div', { class: `pv ${f.editable && !d.deleted_at ? 'ed' : ''} ${node == null ? 'empty' : ''} ${relRow ? 'relrow' : ''}${XRF(f)}`, 'data-f': f.key, 'data-re': relRow, 'data-q': qCell(ek, f, v, id) });
    if (node != null) pv.append(...[node].flat());
    const ct = node != null && copyText(f, v); if (ct) pv.append(copyBtn(ct));
    // a filled relation is all chips (click = open the linked record) — this pencil opens its editor (change / remove)
    if (f.kind === 'relation' && node != null && f.editable && !d.deleted_at) pv.append(h('button', { class: 'pcopy pedit', type: 'button', title: t('detail.change_link'), onclick: ev => { ev.stopPropagation(); editor(pv, ek, f, v, val => saveField(ek, row, f.key, val), row); } }, '✎'));
    if (FLASH.size && flashed(ek, id, f.key)) pv.classList.add('zw-flash');
    if (f.editable && !d.deleted_at) pv.addEventListener('click', ev => { if (ev.target.closest('.chip.rel,a')) return; editor(pv, ek, f, v, val => saveField(ek, row, f.key, val), row); });
    into.append(h('div', { class: `pk ${relRow ? 'relrow' : ''}${XRF(f)}`, 'data-fk': f.key, 'data-re': relRow, title: f.computed ? t('computed') : '' }, FL(f), f.computed ? ' ƒ' : '', h('span', { class: 'xr-only xr-key' }, f.key + ' · ' + f.kind, h('a', { class: 'xr-wiki', href: '#', 'data-wiki': `field:${ek}.${f.key}`, 'data-wiki-rec': `${ek}:${id}`, title: t('ctx.wiki_explain_title', { kb: `${MOD}+${t('hint.middle_click')}` }) }, '→ Wiki'))), pv);
  }
  body.append(props);
  for (const [name, g] of groups) {
    const key = `${M.app.name}.sec.${ek}.${name}`;   // localStorage key: <app>.sec.<entity>.<section> — keep the format (open sections are remembered)
    const sec = h('details', { class: 'psec', open: localStorage.getItem(key) === '1' }, h('summary', {}, name, h('span', { class: 'muted' }, ` ${g.filled}/${g.grid.children.length / 2}`)), g.grid);
    sec.addEventListener('toggle', () => localStorage.setItem(key, sec.open ? '1' : '0'));
    body.append(sec);
  }
  // linked views
  for (const [te, fk, label, cols] of LINKED[ek] || []) {
    const sec = h('div', {}); body.append(sec);
    linkedView(sec, te, fk, id, label, cols);
  }
  // documents (any file type) — on every record page unless the app opted the entity out (NO_DOCS)
  if (!NO_DOCS.includes(ek)) body.append(docsSection(ek, id, d));
  // note — read mode is the default (clicking rendered text must never throw away a text
  // selection); edit mode only via the Edit button. 0.8.41 note-read-mode.
  const note = h('div', { class: 'note' });
  let noteMode = 'read';   // openDetail() re-renders the whole body → every open/refresh lands back in read mode
  // empty: a dashed "+ write a note" box (clicking it starts a note); filled: Read/Edit buttons top-right
  const md = h('div', { class: `md ${d.note_html ? '' : 'none'}`, html: d.note_html || (d.deleted_at ? t('note.empty') : t('note.write_placeholder')) });
  const editNote = () => {
    noteMode = 'edit';
    const ta = h('textarea', { class: 'inp' }); ta.value = d.note_md || '';
    // Auto-save (0.10.42): clicking outside the textarea saves, like the multi-select editor. Esc / Read discard.
    // A window-level blur (switching apps) is not a click outside: keep editing.
    let fin = false;
    const save = async () => { if (fin) return; fin = true; if (ta.value !== (d.note_md || '')) await saveField(ek, row, '_note', ta.value); else openDetail(ek, id, true); };
    const cancel = () => { fin = true; openDetail(ek, id, true); };
    const tools = h('span', { class: 'ntools' },
      h('button', { class: 'btn sm on', onmousedown: e => e.preventDefault(), onclick: cancel }, t('read')),
      h('button', { class: 'btn sm on', onmousedown: e => e.preventDefault() }, t('edit')));   // Edit stays highlighted; save = blur / Ctrl+Enter
    note.replaceChildren(h('div', { class: 'section-h' }, t('note.markdown'), h('span', { class: 'muted small' }, t('note.autosave_hint')), tools), ta);
    ta.addEventListener('keydown', k => { if (k.key === 'Enter' && (k.ctrlKey || k.metaKey)) { k.preventDefault(); save(); } if (k.key === 'Escape') { k.stopPropagation(); cancel(); } });
    ta.addEventListener('blur', () => setTimeout(() => { if (!fin && document.hasFocus() && document.activeElement !== ta) save(); }, 0));
    ta.focus();
  };
  md.addEventListener('click', ev => {
    if (ev.target.tagName === 'IMG') { const srcs = $$('img', md).map(i => i.getAttribute('src').replace('/f/', '').split('?')[0]); lightbox(srcs, srcs.indexOf(ev.target.getAttribute('src').replace('/f/', '').split('?')[0])); return; }
    if (ev.target.closest('a') || d.deleted_at) return;
    if (md.classList.contains('none')) editNote();   // empty placeholder: nothing to select — click starts a note
  });
  const noteTools = d.deleted_at ? null : h('span', { class: 'ntools' },
    h('button', { class: `btn sm ${noteMode === 'read' ? 'on' : ''}`, title: t('note.mode_read'), onclick: () => { if (noteMode === 'edit') openDetail(ek, id, true); } }, t('read')),
    h('button', { class: `btn sm ${noteMode === 'edit' ? 'on' : ''}`, title: t('note.edit'), onclick: () => { if (noteMode !== 'edit') editNote(); } }, t('edit')));
  note.append(h('div', { class: 'section-h' }, t('view.note'), noteTools), md);
  body.append(note);
  // history — Alt-View shows the whole log; the normal view keeps it short (5 newest lines, the rest
  // behind a toggle) so a long log never makes the page unwieldy
  if (d.history?.length) {
    const line = x => h('div', { class: actorCls(x.actor) }, `${fmtDate(x.ts)} · `, h('span', { class: 'who' }, x.actor), ` · ${x.action}${x.field ? ' ' + (FLD(ek, x.field)?.label || x.field) : ''}`, x.action === 'update' && x.field !== '_note' ? `: ${short(x.old)} → ${short(x.new)}` : '');
    const hist = h('div', { class: 'hist' });
    (XR.on ? d.history : d.history.slice(0, 5)).forEach(x => hist.append(line(x)));
    body.append(h('div', { class: 'section-h' }, t('detail.history')), hist);
    if (!XR.on && d.history.length > 5) {
      const rest = h('div', { class: 'hist', hidden: true });
      const more = h('button', { class: 'btn sm', type: 'button', style: 'margin:6px 0' });
      const paint = () => { more.textContent = rest.hidden ? `${t('detail.history.more')} (${d.history.length - 5})` : t('detail.history.less'); };
      paint();
      more.onclick = () => { rest.hidden = !rest.hidden; paint(); };
      d.history.slice(5).forEach(x => rest.append(line(x)));
      body.append(rest, more);
    }
  }
  body.append(h('div', { class: 'muted', style: 'font-size:var(--fs-sm);margin-top:14px' }, t('meta.created_edited', { created: fmtDate(d.created_at), edited: fmtDate(d.updated_at), version: d.version })));
  box.append(head, body);
  if (refresh) body.scrollTop = keepTop;
  if (XR.on) { XR.cache.delete(`${ek}:${id}`); xrayPaint(); }
  const url = `${baseHash()}&re=${ek}&row=${id}`;
  // record window: its first record replaces (nothing to go back to); later records push (zw.back counts the depth)
  // trail (ADR 0015) rides along in the same state object; a crumb jump pushes like any other open
  if (detailWin() && !S.win.shown) { S.win.shown = true; history.replaceState({ zwd: 1, trail }, '', url); }
  else if (location.hash !== url) history.pushState({ zwd: 1, trail }, '', url); else history.replaceState({ ...(history.state || {}), trail }, '', url);
}
/** The detail header's first control: a record shown as a page (full mode, record window) — its .dh IS the page
 *  header — gets the ← (ADR 0045 §4); a side / center panel gets ✕ only. */
const dhLead = mode => detailWin() || mode === 'full' ? zw.back.button() : h('button', { class: 'btn', title: t('detail.close'), onclick: leaveDetail }, '✕');
/** User closes the detail (←/✕/Esc/backdrop): step back in history when the open pushed an entry, so Back/Forward stay in sync. */
function leaveDetail() {
  if (detailWin()) { if (zw.back.can()) zw.back(); else closeRecWin(); return; }   // record window: back, else close the window (Esc)
  if (history.state?.zwd) history.back(); else closeDetail();
}
/** Close this utility window (record, page or form window — ADR 0029). window.close() is a no-op in a Tauri window, and the JS window API's
 *  getCurrentWindow() names the OPENER in a spawned window (closed main, 0.11.6/7) → own command
 *  `close_window` (desktop ≥ 0.11.8, Rust resolves the calling window). Older desktop → visible message. */
function closeRecWin(msg = '') {
  const stay = () => { window.close(); setTimeout(() => { if (!msg) return; $('#detail .dh')?.replaceChildren(); $('#detail .db')?.replaceChildren(h('div', { class: 'muted', style: 'padding:24px' }, msg, h('br'), t('window.close_titlebar'))); }, 150); };
  if (!TAURI) return stay();
  TAURI.invoke('close_window').catch(() => {});   // never await: in a spawned window the reply may never arrive (0.11.8 hung)
  setTimeout(() => { if (msg) stay(); }, 800);    // still here after 0.8 s → the app could not close it (desktop < 0.11.9)
}
/** History line tint by who did it: me (logged-in user), the other human, or a machine actor (mapping, mcp:*, lab, …). */
const actorCls = a => a === M.user ? 'by-me' : HUMANS.includes(a) ? 'by-human' : 'by-machine';
const short = v => { const s = Array.isArray(v) ? v.join(', ') : v == null ? '—' : String(v); return s.length > 40 ? s.slice(0, 40) + '…' : s; };
function closeDetail() { detailSeq++; $('#detail').classList.remove('open'); $('#peekbg').classList.remove('open'); S.detail = null; markActive(); history.replaceState(null, '', baseHash()); }
async function linkedView(sec, te, fk, id, label, cols) {
  const fields = [...cols, 'cover'].filter(k => FLD(te, k));
  const d = await api('/api/query', { read: true, body: { entity: te, config: { columns: fields.map(f => ({ field: f })), aggs: cols.includes('total') ? { total: 'sum' } : cols.includes('sale_price') ? { sale_price: 'sum' } : {}, sorts: FLD(te, 'date') ? [{ field: 'date', dir: 'desc' }] : [] }, extra: { field: fk, cmp: 'rel_has', value: [id] } } }).catch(() => null);
  if (!d || !d.rows.length) return;
  const box = h('div', { class: 'linked' });
  for (const r of d.rows.slice(0, 100)) {
    const cov = d.fields.includes('cover') ? r.c[d.fields.indexOf('cover')] : undefined;
    const pv = h('span', { class: 'pv' });
    cols.forEach(k => { const f = FLD(te, k); const v = f && r.c[d.fields.indexOf(k)]; const n = f && renderVal(te, f, v, true, r.id); if (n != null) { pv.append(h('span', { class: `pvi${f.editable ? ' ed' : ''}`, 'data-f': k, 'data-q': qCell(te, f, v, r.id) }, ...[n].flat())); pv.append(' '); } });
    box.append(h('div', { class: 'lr', 'data-href': addrOf(te, r.id), 'data-title': r.t || '', 'data-q': qRec(te, r.id, r.t, cov || null), onclick: ev => { if (!ev.target.closest('.chip.rel')) openDetail(te, r.id, false, r.t || '', { chain: true }); } }, cov !== undefined ? (cov ? coverImg({ src: thumb(cov), alt: '' }, () => h('div', { class: 'ph' })) : h('div', { class: 'ph' })) : null, h('span', { class: 'tt' }, r.t), pv));
  }
  const agg = Object.entries(d.aggs).map(([k, v]) => `${t('agg.sum')} ${eur.format(v || 0)}`).join(' · ');
  box.append(h('div', { class: 'lf' }, t('rows.n', { n: d.rows.length }) + (agg ? ' · ' + agg : '')));
  sec.append(h('div', { class: 'section-h' }, `${label} (${d.rows.length})`), box);
}
/** Full-size image viewer. `row` = {entity, id} (optional): when a module registered a row action
 *  flagged for the lightbox (today: Image Lab) on that entity, its button jumps straight there with
 *  the shown image preselected (ctx.image = position). `names` = file names or image objects from
 *  /api/rows (name, w, h, bytes, mime, orig_name, created) — objects fill the info bar; bare names
 *  fall back to the decoded pixel size. */
function lightbox(names, i, row) {
  if (!names.length) return;
  const meta = names.map(x => typeof x === 'string' ? { name: x } : x);
  names = meta.map(x => x.name);
  const img = h('img', { alt: '' });
  const info = h('div', { class: 'lb-info', onclick: e => e.stopPropagation() });
  const gcd = (a, b) => b ? gcd(b, a % b) : a;
  const fill = () => {
    const m = meta[i], w = m.w || img.naturalWidth, ht = m.h || img.naturalHeight;
    const segs = [];
    if (names.length > 1) segs.push(t('img.index', { i: i + 1, n: names.length }) + (row && i === 0 ? ' · ' + t('img.cover') : ''));
    if (w && ht) { const g = gcd(w, ht), r = w / ht; segs.push(`${w} × ${ht} px`, `${(w * ht / 1e6).toFixed(1)} MP`, (w / g <= 32 ? `${w / g}:${ht / g}` : `${r.toFixed(2)}:1`) + (r > 1.02 ? t('orient.landscape') : r < 0.98 ? t('orient.portrait') : t('orient.square'))); }
    if (m.bytes) segs.push(fmtBytes(m.bytes) + (m.mime ? ' ' + m.mime.replace('image/', '').toUpperCase() : ''));
    if (m.orig_name) segs.push(m.orig_name);
    if (m.created) segs.push(fmtDate(m.created));
    info.replaceChildren(...segs.flatMap((t, k) => k ? [h('span', { class: 'sep' }, '·'), h('span', {}, t)] : [h('span', {}, t)]),
      h('a', { href: `/f/${names[i]}`, title: t('img.open_new_window'), onclick: ev => { ev.preventDefault(); openIn(`/f/${names[i]}`, 'window'); } }, t('img.original')));
  };
  img.addEventListener('load', fill);
  const show = () => { img.src = `/f/${names[i]}`; fill(); };
  if (TAURI) {   // desktop app: drag the shown image out as a file (0.9.5)
    img.draggable = true;
    img.addEventListener('mouseenter', () => { const p = imgDragProps(meta[i]); p.onmouseenter && p.onmouseenter(); });
    img.addEventListener('dragstart', ev => { const p = imgDragProps(meta[i]); if (p.ondragstart) p.ondragstart(ev); });
  }
  const lb = h('div', { class: 'lightbox', onclick: e => { if (e.target === lb || e.target === img) lb.remove(); } }, img, info);
  if (row) {
    const lab = (M.actions || []).find(a => a.module === 'lab' && a.id === 'lab' && a.entity === row.entity && a.scope === 'row' && (a.visible_if !== 'live' || !row.deleted));
    const fn = lab && zw.modules.lab?.actions?.lab;
    if (fn) lb.append(h('div', { class: 'lb-acts' }, h('button', { class: 'btn', title: t('img.open_lab'), onclick: ev => { ev.stopPropagation(); lb.remove(); fn({ entity: row.entity, ids: [row.id], image: i, action: lab }); } }, '🎨 Image Lab')));
  }
  if (names.length > 1) {
    lb.append(h('div', { class: 'nv', style: 'left:0', onclick: e => { e.stopPropagation(); i = (i - 1 + names.length) % names.length; show(); } }, '‹'), h('div', { class: 'nv', style: 'right:0', onclick: e => { e.stopPropagation(); i = (i + 1) % names.length; show(); } }, '›'));
  }
  const k = e => { if (!document.body.contains(lb)) return document.removeEventListener('keydown', k); if (e.key === 'Escape') lb.remove(); if (e.key === 'ArrowRight') { i = (i + 1) % names.length; show(); } if (e.key === 'ArrowLeft') { i = (i - 1 + names.length) % names.length; show(); } };
  document.addEventListener('keydown', k);
  show(); document.body.append(lb);
}
/** Table thumbnail → lightbox on that row's images, starting at the cover (falls back to the cover alone). */
function thumbLightbox(ek, id, cover) {
  api(`/api/rows/${ek}/${id}`).then(d => {
    const names = (d.images || []).map(x => x.name);
    if (!names.length) return lightbox([cover], 0, ENT(ek)?.has_images ? { entity: ek, id, deleted: !!d.deleted_at } : null);
    lightbox(d.images, Math.max(0, names.indexOf(cover)), { entity: ek, id, deleted: !!d.deleted_at });
  }).catch(fail);
}
/* ── documents strip ─────────────────────────────────────────────────── */
const DOC_ACCEPT = '.pdf,.doc,.docx,.odt,.rtf,.txt,.md,.xls,.xlsx,.ods,.csv,.ppt,.pptx,.odp,.jpg,.jpeg,.png,.gif,.webp,.heic,.tif,.tiff,.svg,.zip,.eml,.msg,.mp4,.mov,.mp3,.dwg,.dxf,.stl,.f3d,.step,.stp,.skp';
const DOC_KIND = [   // [label, colour, extensions]
  ['PDF', '#d93025', ['pdf']],
  ['DOC', '#2b579a', ['doc', 'docx', 'odt', 'rtf', 'pages']],
  ['XLS', '#217346', ['xls', 'xlsx', 'ods', 'csv', 'numbers']],
  ['PPT', '#d24726', ['ppt', 'pptx', 'odp', 'key']],
  ['TXT', '#6b7280', ['txt', 'md']],
  ['IMG', '#8b5cf6', ['jpg', 'jpeg', 'png', 'gif', 'webp', 'heic', 'tif', 'tiff', 'svg', 'bmp']],
  ['ZIP', '#a16207', ['zip', 'rar', '7z']],
  ['MAIL', '#0e7490', ['eml', 'msg']],
  ['VID', '#be185d', ['mp4', 'mov', 'mp3', 'wav', 'm4a']],
  ['CAD', '#0f766e', ['dwg', 'dxf', 'stl', 'f3d', 'step', 'stp', '3mf', 'skp']],
];
function docIcon(ext) {
  const k = DOC_KIND.find(x => x[2].includes(ext)) || [ext.toUpperCase().slice(0, 4) || 'FILE', '#6b7280'];
  return h('div', { class: 'di', html: `<svg viewBox="0 0 40 50" width="40" height="50" aria-hidden="true"><path d="M3 1h24l10 10v36a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V3a2 2 0 0 1 2-2z" fill="var(--surface)" stroke="var(--line-strong)"/><path d="M27 1v10h10" fill="none" stroke="var(--line-strong)"/><rect x="1" y="30" width="34" height="12" rx="1.5" fill="${k[1]}"/><text x="18" y="39.2" text-anchor="middle" font-size="8.5" font-weight="700" fill="#fff" font-family="system-ui,sans-serif">${k[0]}</text></svg>` });
}
const fmtBytes = b => b < 1024 ? `${b} B` : b < 1048576 ? `${(b / 1024).toFixed(0)} KB` : `${(b / 1048576).toFixed(1)} MB`;
/* Drag-out of image docs (Safari → WhatsApp desktop). Safari's native <img> drag writes the image's decoded
   bitmap (TIFF, intrinsic size ≤4096 px) plus a file promise to the macOS pasteboard — as long as dragstart
   sets NO custom data (any setData switches WebKit to the "non-default pasteboard data" path and drops the
   bitmap). So: no dragstart handler; on hover, swap the 160 px thumb for the original once it has loaded, so
   the dragged bitmap is the full-quality photo. */
const DRAG_IMG_EXT = ['jpg', 'jpeg', 'png', 'gif', 'webp'];
/* Desktop app (0.9.3): every document drags out as a real file (file manager, mail, other apps). The page
   fetches the file (it holds the login cookie) and hands the bytes to the app's `drag_prepare`, which writes a
   temp copy; dragstart then starts a native file drag of that copy. Pre-warmed on hover, so the drag starts at
   once. In a browser none of this runs. */
const TAURI = window.__TAURI__ && window.__TAURI__.core;
const MAC = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);   // labels ⌘ vs Strg; Mac-app key/drag rules (0.10.27)
const MOD = MAC ? '⌘' : 'Strg';
const dragFiles = new Map();   // key (doc id, or "img<id>" for product images) → Promise<absolute temp path>
const dragReady = new Map();   // key → absolute temp path once written (dragstart must set data synchronously)
function prepDrag(doc, url) {
  const key = String(doc.id);
  if (!dragFiles.has(key)) {
    const p = fetch(url, { credentials: 'same-origin' }).then(r => { if (!r.ok) throw new Error(r.status); return r.arrayBuffer(); })
      .then(b => TAURI.invoke('drag_prepare', new Uint8Array(b), { headers: { 'x-zw-key': key, 'x-zw-name': encodeURIComponent(doc.name) } }));
    p.then(path => dragReady.set(key, path), () => dragFiles.delete(key));
    dragFiles.set(key, p);
  }
  return dragFiles.get(key);
}
/* Drag a product image onto another one to reorder (0.9.7). 0.9.9: the drag lives on the thumbnail BOX (the <img>
   is draggable=false), so every engine draws the drag picture at the shown size; the dragged index is kept in a JS
   variable (pattern of the filter-value reorder), never in a custom dataTransfer type — WebKitGTK drops custom
   types on the way through GTK. In the desktop app the same drag still carries the file (uri-list) for drag-out. */
/* 0.9.10: WebKitGTK draws the drag picture of a product image at the full image size, whatever element is
   dragged. So each tile gets a small pre-rendered copy (canvas → data URL, built on hover because dragstart cannot
   wait for an image to decode) at the size it is shown, used via setDragImage. */
function dragIcon(box) {
  if (box._dragIcon) return;
  const im = box.querySelector('img');
  if (!im || !im.complete || !im.naturalWidth || !im.clientWidth) return;
  const c = document.createElement('canvas');
  c.width = Math.round(im.clientWidth); c.height = Math.round(im.clientHeight);
  try { c.getContext('2d').drawImage(im, 0, 0, c.width, c.height); } catch (e) { return; }
  const ic = new Image();
  ic.src = c.toDataURL('image/jpeg', 0.8);
  box._dragIcon = ic;
}
let stripDrag = null;   // { key, from } while a strip tile (image or document) is dragged to reorder
/* Drag-to-reorder props for tile `i` of a strip (images 0.9.7, documents ADR 0040). `sel` = the strip's selector,
   `key` = strip + row, so a tile only lands in its own strip; `send(ids, firstId)` stores the new sequence.
   `out` = the tile's own drag-out props (desktop app), chained first. `icon`: pre-render the drag picture (image
   tiles, see dragIcon). `bare`: never touch dataTransfer and let the drag start on an inner element — document tiles
   keep the browser's own link / image drag, so a drag into another app still carries the file. */
function stripReorderProps({ key, sel, list, i, on, out = {}, hint = null, icon = false, bare = false, send }) {
  const reorder = on && list.length > 1;
  if (!reorder && !out.ondragstart) return {};
  const ours = () => reorder && stripDrag && stripDrag.key === key;
  const stripOf = ev => ev.currentTarget.closest(sel);
  return {
    draggable: 'true',
    title: out.title || (reorder ? hint : null),
    onmouseenter: ev => { if (icon) dragIcon(ev.currentTarget); if (out.onmouseenter) out.onmouseenter(ev); },
    ondragstart: ev => {
      if (!bare && ev.target !== ev.currentTarget) return;
      if (out.ondragstart) out.ondragstart(ev);
      if (ev.defaultPrevented) return;   // desktop fallback drag (copy not ready): no reorder this time
      const ic = ev.currentTarget._dragIcon, r = ev.currentTarget.getBoundingClientRect();
      if (ic && ic.complete && ic.naturalWidth) ev.dataTransfer.setDragImage(ic, Math.min(ev.clientX - r.left, ic.naturalWidth), Math.min(ev.clientY - r.top, ic.naturalHeight));
      if (reorder) stripDrag = { key, from: i };
      if (!out.ondragstart && !bare) { ev.dataTransfer.setData('text/plain', ''); ev.dataTransfer.effectAllowed = 'move'; }
      stripOf(ev)?.classList.add('dragging');
    },
    ondragend: ev => { stripDrag = null; stripOf(ev)?.classList.remove('dragging'); },
    ondragenter: ev => { if (ours()) ev.preventDefault(); },
    ondragover: ev => { if (!ours()) return; ev.preventDefault(); ev.currentTarget.classList.add('drop'); },
    ondragleave: ev => { if (!ev.currentTarget.contains(ev.relatedTarget)) ev.currentTarget.classList.remove('drop'); },
    ondrop: ev => {
      if (!ours()) return;
      ev.preventDefault(); ev.stopPropagation();
      ev.currentTarget.classList.remove('drop');
      stripOf(ev)?.classList.remove('dragging');
      const from = stripDrag.from; stripDrag = null;
      if (from === i) return;
      const ids = list.map(x => x.id);
      const [x] = ids.splice(from, 1); ids.splice(i, 0, x);
      send(ids, list[from].id);
    },
  };
}
/* Desktop app (0.9.5): product images drag out as real files too (file name = name it arrived with). */
function imgDragProps(im) {
  if (!TAURI || !im || !im.name) return {};
  const doc = { id: 'img' + (im.id || im.name.split('.')[0].slice(0, 24)), name: im.orig_name || im.name };
  const url = `/f/${im.name}`;
  return { draggable: 'true', onmouseenter: () => prepDrag(doc, url), ondragstart: ev => nativeDrag(ev, doc, url), title: t('drag.out_file') };
}
/* 0.9.6: the temp copy (pre-warmed on hover) rides WebKit's OWN drag as a file:// uri-list — a drag started
   separately through GTK (drag_start) shows the drag icon but drops nothing on Wayland/COSMIC. drag_start stays
   only as a fallback when the copy is not ready yet. No text/plain: file managers would save it as a .txt. */
function fileUri(path) { return 'file://' + path.split('/').map(encodeURIComponent).join('/'); }
function nativeDrag(ev, doc, url) {
  const ready = dragReady.get(String(doc.id));
  // Mac app (0.10.27): WKWebView's own drag carries a file:// uri-list as a URL, not a file — documents and the
  // lightbox start an AppKit file drag instead (drag crate, NSDraggingSession). Image tiles keep WebKit's drag so
  // the in-page reorder still works.
  if (MAC && !ev.currentTarget?.closest?.('.imgs')) {
    ev.preventDefault();
    prepDrag(doc, url).then(path => TAURI.invoke('drag_start', { path })).catch(e => fail(new Error('Ziehen fehlgeschlagen: ' + (e.message || e))));
    return;
  }
  if (ready && ev.dataTransfer) {
    ev.dataTransfer.clearData();
    ev.dataTransfer.setData('text/uri-list', fileUri(ready));
    ev.dataTransfer.effectAllowed = 'copy';
    return;
  }
  ev.preventDefault();
  prepDrag(doc, url).then(path => TAURI.invoke('drag_start', { path })).catch(e => fail(new Error('Ziehen fehlgeschlagen: ' + (e.message || e))));
}
function warmOriginal(img, url) {
  if (img.dataset.full) return;
  img.dataset.full = '1';
  const pre = new Image();
  pre.onload = () => { img.src = url; };
  pre.onerror = () => { delete img.dataset.full; };
  pre.src = url;
}
function docsSection(ek, id, d) {
  const docs = d.documents || [];
  const strip = h('div', { class: 'docs' });
  const imgDoc = x => !!x.thumb && DRAG_IMG_EXT.includes((x.ext || '').toLowerCase());
  const reorder = !TAURI && !d.deleted_at && docs.length > 1;   // desktop app: documents keep their file drag-out only
  const send = (ids, first) => api(`/api/docs/${first}`, { body: { op: 'order', order: ids } })
    .then(r => { pushUndo(r.batch, t('doc.reordered')); openDetail(ek, id, true); load(true); }).catch(fail);
  docs.forEach((doc, i) => {
    const url = `/d/${doc.id}/${encodeURIComponent(doc.name)}`;
    DOCS.set(String(doc.id), { doc, ek, id });
    const draggable = TAURI ? true : imgDoc(doc);
    strip.append(h('a', { ...stripReorderProps({ key: `doc:${ek}:${id}`, sel: '.docs', list: docs, i, on: reorder, bare: true, send }),
      class: 'doc' + (draggable ? ' drag' : ''), href: url, 'data-href': url, 'data-title': doc.name, onclick: ev => { ev.preventDefault(); openDoc(doc, url); },
      onmouseenter: TAURI ? (() => prepDrag(doc, url)) : draggable ? (ev => { const im = ev.currentTarget.querySelector('img.di'); if (im) warmOriginal(im, url); }) : null,
      ...(TAURI ? { ondragstart: ev => nativeDrag(ev, doc, url) } : {}),   // browser: the reorder props' own dragstart
      title: `${doc.name} · ${fmtBytes(doc.bytes)} · ${fmtDate(doc.created)}${TAURI ? ' · ' + t('drag.out_file') : draggable ? ' · ' + t('drag.share') : ''}${reorder ? ' · ' + t('doc.reorder_hint') : ''}` },
      doc.thumb ? coverImg({ class: 'di', src: thumb(doc.file, 160), loading: 'lazy', alt: '' }, () => docIcon(doc.ext)) : docIcon(doc.ext),
      h('div', { class: 'dn' }, doc.name),
      d.deleted_at ? null : h('button', { class: 'btn sm danger dx', title: t('doc.remove_title'), onclick: async ev => {
        ev.preventDefault(); ev.stopPropagation();
        if (await ask(t('doc.remove_q', { name: doc.name }), t('ms.remove'))) {
          const r = await api(`/api/docs/${doc.id}/delete`, { body: {} }).catch(fail);
          if (r) { pushUndo(r.batch, t('doc.removed')); openDetail(ek, id, true); load(true); }
        }
      } }, '✕')));
  });
  const pick = h('input', { type: 'file', multiple: true, hidden: true, accept: DOC_ACCEPT });
  pick.addEventListener('change', () => { uploadDocs(ek, id, pick.files); pick.value = ''; });
  if (!d.deleted_at) strip.append(h('div', { class: 'doc add', title: t('docs.add'), onclick: () => pick.click() }, h('div', { class: 'di plus' }, '+'), h('div', { class: 'dn' }, t('add'))));
  const sec = h('div', { class: 'docs-sec' }, h('div', { class: 'section-h' }, t('docs.title') + (docs.length ? ` · ${docs.length}` : '')), strip, pick);
  if (!d.deleted_at) {
    // a tile dragged inside the strip is a reorder, never an upload (an image drag may carry it as a file)
    sec.addEventListener('dragover', ev => { if (!stripDrag && [...(ev.dataTransfer?.types || [])].includes('Files')) { ev.preventDefault(); sec.classList.add('over'); } });
    sec.addEventListener('dragleave', ev => { if (!sec.contains(ev.relatedTarget)) sec.classList.remove('over'); });
    sec.addEventListener('drop', ev => { if (stripDrag) return; ev.preventDefault(); ev.stopPropagation(); sec.classList.remove('over'); uploadDocs(ek, id, ev.dataTransfer.files); });
  }
  return sec;
}
async function uploadDocs(ek, id, files) {
  files = [...files].filter(f => f.size); if (!files.length) return;
  const fd = new FormData(); files.forEach(f => fd.append('file', f, f.name || t('doc.default_name')));
  toast(t('docs.uploading', { n: files.length }));
  const r = await api(`/api/docs/${ek}/${id}`, { body: fd }).catch(fail);
  if (!r) return;
  const bs = r.batches || [];
  if (bs.length === 1) pushUndo(bs[0], t('docs.added', { n: r.added.length }));
  else if (bs.length) pushUndo(async () => { for (const b of [...bs].reverse()) await api('/api/undo', { body: { batch: b } }); }, t('docs.added', { n: r.added.length }));
  else toast(t('docs.added', { n: r.added.length }));
  openDetail(ek, id, true); load(true);
}
async function upload(ek, id, files) {
  files = [...files].filter(f => f.size); if (!files.length) return;
  const fd = new FormData(); files.forEach(f => fd.append('file', f, f.name || 'paste.png'));
  toast(t('files.uploading', { n: files.length }));
  const r = await api(`/api/upload/${ek}/${id}`, { body: fd }).catch(fail);
  if (!r) return;
  const bs = r.batches || [];
  if (bs.length === 1) pushUndo(bs[0], t('files.added', { n: r.added.length }));
  else if (bs.length) pushUndo(async () => { for (const b of [...bs].reverse()) await api('/api/undo', { body: { batch: b } }); }, t('files.added', { n: r.added.length }));
  else toast(t('files.added', { n: r.added.length }));
  openDetail(ek, id, true); load(true);
}
document.addEventListener('paste', e => {
  if (!S.detail || e.target.closest('input,textarea')) return;
  const files = [...(e.clipboardData?.files || [])]; if (files.length) { e.preventDefault(); upload(S.detail.entity, S.detail.id, files); }
});

/* ── History (Alt-View only, 0.10.41): the whole audit log, newest first, same lines as a detail's „Verlauf“ ── */
async function showHistory() {
  if (S.detail || $('#detail').classList.contains('open')) closeDetail();
  S.review = true; S.start = false; S.hist = true; S.doc = null; renderSide();
  pageHash('#history');
  pageTitle('history', t('history')); $('#tabs').innerHTML = ''; $('#bar').innerHTML = ''; $('#selbar').classList.remove('on'); $('#gear').hidden = true;
  const v = $('#view'); v.innerHTML = ''; v.append(waitBox());
  const sc = h('div', { class: 'scroll' }), list = h('div', { class: 'hist hist-all' });
  const more = h('button', { class: 'btn sm', style: 'margin:12px 0' }, t('history.more'));
  let before = null, n = 0;
  const page = async () => {
    more.disabled = true;
    const items = await api(`/api/history?limit=200${before ? `&before=${before}` : ''}`).catch(fail); if (!items || !S.hist) return;
    items.forEach(x => {
      const e = ENT(x.entity), lab = e ? x.title || `${e.singular} #${x.row_id}` : `${x.entity} #${x.row_id}`, ic = e ? icoEl(x.entity, undefined, 'dico') : null;
      const fl = x.field ? ' ' + ((e && FLD(x.entity, x.field)?.label) || x.field) : '';
      list.append(h('div', { class: actorCls(x.actor) }, `${fmtDate(x.ts)} · `, h('span', { class: 'who' }, x.actor), ' · ',
        e && !x.entity.startsWith('_') ? h('a', { href: '#', 'data-q': qRec(x.entity, x.row_id, x.title || ''), onclick: ev => { ev.preventDefault(); openDetail(x.entity, x.row_id, false, lab); } }, ic, lab) : [ic, lab],
        ` · ${x.action}${fl}`, x.action === 'update' && x.field !== '_note' ? `: ${short(x.old)} → ${short(x.new)}` : ''));
    });
    n += items.length; before = items.length ? items[items.length - 1].id : before;
    $('#bar').innerHTML = ''; $('#bar').append(h('span', { class: 'muted' }, t('rows.n', { n })));
    more.disabled = false; more.hidden = items.length < 200;
  };
  more.onclick = page;
  await page(); if (!S.hist) return;
  v.innerHTML = ''; sc.append(list, more); v.append(sc);
}

/* ── document viewer (ADR 0013 §4): #doc=<id>&of=<entity>:<row> ─────────────
   A document as a page, so it can live in a work tab, a window or `here` like a record. Data = the owning record's
   existing row (documents list); without `of` a HEAD on /d/ gives name and type. PDF/text = <iframe> on /d/ (the
   browser's / WebKitGTK's own viewer, no pdf.js), image inline (click = lightbox), audio/video native, SKP = its
   preview picture, anything else = type icon + system/download button. */
async function showDoc() {
  const want = location.hash, q = new URLSearchParams(want.slice(1));
  const did = q.get('doc'), [ek, rid] = (q.get('of') || '').split(':');
  if (S.doc?.id === did && S.doc.of === q.get('of')) return;
  if (S.detail || $('#detail').classList.contains('open')) { closeDetail(); history.replaceState(null, '', want); }
  S.review = true; S.start = false; S.hist = false; S.doc = { id: did, of: q.get('of'), name: t('doc.default_name') }; renderSide();
  $('#title').textContent = '📄 ' + t('doc.default_name'); renderCrumbs(); $('#tabs').innerHTML = ''; $('#bar').innerHTML = ''; $('#selbar').classList.remove('on'); $('#gear').hidden = true;
  const v = $('#view'); v.innerHTML = ''; v.append(waitBox());
  const mine = () => S.doc?.id === did && location.hash === want;
  let doc = null, row = null;
  if (ek && ENT(ek) && +rid) {
    row = await api(`/api/rows/${ek}/${+rid}`).catch(() => null);
    doc = row?.documents?.find(x => String(x.id) === did) || null;
    if (row?.title) S.doc.ofTitle = row.title;
    if (doc) DOCS.set(did, { doc, ek, id: +rid });
  }
  if (!doc) {   // unknown owner (pasted link, old address) or the record no longer lists it: read the file's headers
    const r = await fetch(`/d/${did}/x`, { method: 'HEAD', credentials: 'same-origin' }).catch(() => null);
    if (r?.ok) {
      const cd = r.headers.get('content-disposition') || '', m = /filename\*=UTF-8''([^;]+)/.exec(cd);
      const name = m ? decodeURIComponent(m[1]) : t('doc.default_name');
      doc = { id: +did, name, ext: (name.split('.').pop() || '').toLowerCase(), bytes: +r.headers.get('content-length') || 0, thumb: false };
    }
  }
  if (!mine()) return;
  v.innerHTML = '';
  if (!doc) { S.doc.name = t('doc.missing_short'); wtSoon(); v.append(h('div', { class: 'empty-state' }, t('doc.not_found'))); return; }
  S.doc.name = doc.name; $('#title').textContent = '📄 ' + doc.name; renderCrumbs(); wtSoon();
  const url = `/d/${doc.id}/${encodeURIComponent(doc.name)}`, ext = (doc.ext || '').toLowerCase();
  const head = h('div', { class: 'docv-h' },
    h('span', { class: 'muted' }, [fmtBytes(doc.bytes || 0), doc.created ? fmtDate(doc.created) : ''].filter(Boolean).join(' · ')),
    row ? h('span', { class: 'chip docv-of', 'data-href': addrOf(ek, +rid), 'data-title': row.title || '', title: t('doc.to_record'), onclick: () => openIn(addrOf(ek, +rid), 'here') }, icoEl(ek, undefined, 'dico'), row.title || `${ENT(ek).singular} #${rid}`) : null,
    h('span', { class: 'grow' }),
    h('button', { class: 'btn sm', onclick: () => openIn(url, 'system') }, TAURI ? t('ctx.open_with') : t('ctx.download')),
    h('button', { class: 'btn sm', title: t('ctx.copy_link'), onclick: () => copyToClipboard(absLink(url), t('toast.copied_link')) }, '🔗 ' + t('ctx.copy_link')));
  let body;
  if (ext === 'pdf' || ext === 'txt' || ext === 'md' || ext === 'csv') body = h('iframe', { src: url, title: doc.name });
  else if (DRAG_IMG_EXT.includes(ext)) body = h('img', { src: url, alt: doc.name, title: doc.file ? t('doc.fullscreen') : null, onclick: doc.file ? () => lightbox([doc.file], 0) : null });
  else if (ext === 'mp3' || ext === 'wav' || ext === 'm4a') body = h('audio', { src: url, controls: true });
  else if (ext === 'mp4' || ext === 'mov') body = h('video', { src: url, controls: true });
  else if (ext === 'skp' && doc.thumb && doc.file) body = h('div', { class: 'docv-skp' }, h('img', { src: thumb(doc.file, 640), alt: doc.name }), h('div', { class: 'muted' }, t('doc.sketchup_model', { name: doc.name, size: fmtBytes(doc.bytes || 0) })));
  else body = h('div', { class: 'docv-other' }, docIcon(ext), h('div', {}, doc.name), h('button', { class: 'btn', onclick: () => openIn(url, 'system') }, TAURI ? t('ctx.open_with') : t('ctx.download')));
  v.append(h('div', { class: 'docv' }, head, h('div', { class: `docv-b docv-${body.tagName.toLowerCase()}` }, body)));
}

/* ── Start page (ADR 0010) ───────────────────────────────────────────────
   The user's own landing page: a list of slots in user_prefs "dashboard" ({slots: [{kind, id, label?}]}), from
   /api/meta.me.prefs. Slots only reference: kind view → id = view id; kind record → id = "<entity>:<row id>".
   A slot the viewer cannot see (deleted / foreign private view, unknown kind) is skipped silently. Shown instead
   of Aufträge only when the user has slots; pinned from the view ⚙ menu ("Auf Startseite"). */
const startSlots = () => M?.me?.prefs?.dashboard?.slots || [];
async function saveSlots(slots) {
  ((M.me ||= {}).prefs ||= {}).dashboard = slots.length ? { slots } : undefined;
  await api('/api/prefs/dashboard', { method: 'PUT', body: slots.length ? { slots } : null }).catch(fail);
}
const isPinned = id => startSlots().some(s => s.kind === 'view' && s.id === id);
async function togglePin(v) {
  const had = isPinned(v.id);
  await saveSlots(had ? startSlots().filter(s => !(s.kind === 'view' && s.id === v.id)) : [...startSlots(), { kind: 'view', id: v.id }]);
  toast(had ? t('start.unpinned') : t('start.pinned')); renderSide();
}
/* Sidebar pins (ADR 0010 part 4, amendment 6): user_prefs "sidebar" = {slots: [{kind, id, label?}]} — the Start and
   quickbar slot kinds view · record · module · link, rendered under ⌂ Start in the user's order (drag to reorder);
   independent of the Start list. Anything with an address can be pinned (slotOfHref). */
const sideSlots = () => M?.me?.prefs?.sidebar?.slots || [];
const sameSlot = (a, b) => a.kind === b.kind && String(a.id) === String(b.id);
const isSidePinned = sl => sideSlots().some(x => sameSlot(x, sl));
/** An address → the sidebar slot it pins, or null (Start, a front door, a form, external). The one rule of what is
 *  pinnable (ADR 0010 amendment 6). `label` names records and plain addresses; views and doors keep their live name. */
function slotOfHref(href, label = '') {
  if (!href) return null;
  const lab = label ? { label } : {};
  const did = docIdOf(href);
  if (did) return { kind: 'link', id: docAddr(did), ...lab };
  if (!href.startsWith('#')) return null;   // external, another path
  const q = new URLSearchParams(href.slice(1));
  if (q.has('form')) return null;
  const wiki = /(?:^#|&)wiki=([^&]*)/.exec(href);
  if (wiki) return { kind: 'link', id: `#wiki=${wiki[1]}`, ...lab };   // the entry only: pinned from two pages = one slot
  if (q.get('doc')) return { kind: 'link', id: `#doc=${q.get('doc')}` + (q.get('of') ? `&of=${q.get('of')}` : ''), ...lab };
  const row = +q.get('row'), re = q.get('re');
  if (row && ENT(re)) return { kind: 'record', id: `${re}:${row}`, ...lab };
  const doors = M.app?.nav || [], pg = pageOf(href);
  if (pg === 'start') return null;
  if (pg) return pg !== 'history' && href === `#${pg}` ? (doors.includes(pg) ? null : { kind: 'module', id: pg }) : { kind: 'link', id: href, ...lab };
  const ek = q.get('e'), v = +q.get('v'); if (!ENT(ek)) return null;
  if (v > 0) return { kind: 'view', id: v };
  return doors.includes(ek) ? null : { kind: 'module', id: ek };
}
/* Windows of one browser / desktop app share the pin list (ADR 0010 amendment 6): a write in a record window
   repaints the base window's sidebar instead of being overwritten by its stale copy on the next toggle. */
const prefsBus = window.BroadcastChannel ? new BroadcastChannel('zw-prefs') : null;
prefsBus?.addEventListener('message', e => { if (e.data?.key !== 'sidebar' || !M) return; ((M.me ||= {}).prefs ||= {}).sidebar = e.data.value || undefined; if (!S.win) renderSide(); });
async function saveSide(slots) {
  const value = slots.length ? { slots } : null;
  ((M.me ||= {}).prefs ||= {}).sidebar = value || undefined;
  prefsBus?.postMessage({ key: 'sidebar', value });
  if (!S.win) renderSide();   // utility windows have no sidebar (ADR 0029)
  await api('/api/prefs/sidebar', { method: 'PUT', body: value }).catch(fail);
}
async function toggleSide(sl) {
  const had = isSidePinned(sl);
  await saveSide(had ? sideSlots().filter(x => !sameSlot(x, sl)) : [...sideSlots(), { kind: sl.kind, id: sl.id, ...(sl.label ? { label: sl.label } : {}) }]);
  toast(had ? t('side.unpinned') : t('side.pinned'));
}
let pinDragI = null;   // index in sideSlots() of the pin being dragged (a variable, not a dataTransfer type: WebKitGTK)
/** Sidebar pins reorder by drag (ADR 0010 amendment 6) — the Start card pattern (showStart dragWire). `i` = the
 *  slot's index in the FULL sideSlots() list, so slots the viewer cannot see keep their place. */
function pinDrag(el, i) {
  el.querySelectorAll('img').forEach(im => { im.draggable = false; });   // header layout: an icon image must not start its own drag (labelDrag ignores drags whose target is not el)
  labelDrag(el, () => { pinDragI = i; });
  el.addEventListener('dragend', () => { pinDragI = null; $$('#side .nav.pin.dropat').forEach(x => x.classList.remove('dropat')); });
  el.addEventListener('dragenter', e => { if (pinDragI != null) e.preventDefault(); });
  el.addEventListener('dragover', e => { if (pinDragI != null && pinDragI !== i) { e.preventDefault(); el.classList.add('dropat'); } });
  el.addEventListener('dragleave', () => el.classList.remove('dropat'));
  el.addEventListener('drop', e => {
    e.preventDefault(); el.classList.remove('dropat');
    const from = pinDragI; pinDragI = null; if (from == null || from === i) return;
    const a = [...sideSlots()]; a.splice(i, 0, ...a.splice(from, 1)); saveSide(a);
  });
}
/** Highlight the pins of what is shown: the page under the detail, its door and the open record (ADR 0010 amendment 6). */
function pinsOn() {
  const door = S.start ? null : !S.review ? S.entity : !S.hist && !S.doc ? S.page : null;   // a record open over Start lights its own pin only
  const here = [slotOfHref(baseHash()), door ? { kind: 'module', id: door } : null, S.detail ? { kind: 'record', id: `${S.detail.entity}:${S.detail.id}` } : null].filter(Boolean);
  $$('#side .nav.pin').forEach(el => el.classList.toggle('on', here.some(x => `${x.kind}:${x.id}` === el.dataset.slot)));
}
/** Resolve a slot for this viewer → {icon | key, title, sub, subKey?, href, go, count?} or null (not visible →
 *  dropped). key = the door whose icon the slot wears (icoEl); subKey = the door named in a view slot's sub line.
 *  One resolver for Start, sidebar and quickbar (ADR 0010 amendment 6, ADR 0011). */
function slotTarget(s) {
  if (s.kind === 'view') {
    const v = M.views.find(x => x.id === s.id); if (!v || !ENT(v.entity)) return null;
    const e = ENT(v.entity);
    return { icon: VICON[v.type] || '▦', title: s.label || v.name, sub: `${e.label}${v.owner ? ' · ' + window.t('view.only_mine') : ''}`, subKey: v.entity, href: `#e=${v.entity}&v=${v.id}`, go: () => { S.review = false; selectEntity(v.entity, v.id); }, view: v };
  }
  if (s.kind === 'record') {
    const [ek, id] = String(s.id).split(':'); const e = ENT(ek); if (!e || !+id) return null;
    return { key: ek, title: s.label || `${e.singular} #${id}`, sub: e.label, href: addrOf(ek, +id), go: () => openDetail(ek, +id, false, s.label || `${e.singular} #${id}`) };
  }
  if (s.kind === 'module') {
    if (s.id === HOME_ID) return { key: HOME_ID, title: s.label || window.t('start'), sub: M.app?.name || '', href: '#start', go: () => goHome() };   // app name / Start nav (qHome)
    const e = ENT(s.id); if (e) return { key: s.id, title: e.label, sub: window.t('qs.database'), href: `#e=${s.id}`, go: () => { S.review = false; selectEntity(s.id); } };
    const pg = zw.pages[s.id]; return pg ? { icon: modGlyph(s.id) || '▤', key: s.id, title: pg.title, sub: M.app?.name || '', href: `#${s.id}`, go: () => pg.show() } : null;
  }
  if (s.kind === 'link') {   // a plain address: a module page's sub-address, a document, a wiki page, History
    const addr = String(s.id), pg = pageOf(addr), wiki = /(^#|&)wiki=/.test(addr), page = !wiki && zw.pages[pg] ? pg : null, doc = /(^#|&)doc=/.test(addr);
    const key = page || (wiki ? 'wiki' : pg === 'history' ? 'history' : null);
    return { icon: s.icon || (doc ? '📄' : modGlyph(key) || '↗'), key: s.icon ? null : key, title: s.label || addr,
      sub: page ? zw.pages[page].title : key === 'wiki' ? 'Wiki' : key === 'history' ? window.t('history') : doc ? window.t('doc.default_name') : '', href: addr,
      // a module page: push the address, then show() — the page reads its state from the hash (a plain hash write is
      // skipped by the kernel listener when the click handler already cleared S.start and the page id did not change)
      go: page ? () => { if (location.hash !== addr) history.pushState(null, '', addr); zw.pages[page].show(); } : () => openIn(addr, 'here') };
  }
  return null;
}
/** Start's module row, only when the app's home is Start (AppSpec.home = HOME_ID): every front door (AppSpec.nav)
 *  as icon + label in the wiki's inline slot style (.wk-row / .wk-slots, wiki → Modules); a click opens the door
 *  like its nav entry, Ctrl/⌘/middle click a tab or window (data-href), right click its settings (data-door),
 *  pipette = the nav entry's `module` slot. */
function startDoors() {
  const keys = M.app?.home === HOME_ID ? (M.app.nav || []).filter(k => ENT(k) || zw.pages[k]) : [];
  if (!keys.length) return null;
  return h('div', { class: 'wk-row sdoors' }, h('div', { class: 'wk-sg' }, t('start.modules')),
    h('div', { class: 'wk-slots' }, keys.map(k => {
      const pg = !ENT(k) && zw.pages[k], label = doorLabel(k);
      return h('button', { class: 'wk-slot', type: 'button', 'data-href': pg ? `#${k}` : `#e=${k}`, 'data-door': k, 'data-wiki': pg ? `module:${k}` : null, 'data-title': label, 'data-q': qPay({ k: 'module', id: k, t: label }),
        onclick: () => { if (pg) pg.show(); else { S.review = false; selectEntity(k); } } }, icoEl(k, undefined, 'wk-ic'), h('span', { class: 'wk-nm' }, label));
    })));
}
/** One icon row (door settings dialog, settings hub → Modules / Icons): the icon shown, Upload image…, Default icon
 *  (only while an upload replaces the built-in icon). An uploaded picture (button or a file dropped on the row;
 *  PNG/JPEG/GIF/WebP, stored as a square PNG) replaces the door's icon on every surface and in every layout — or,
 *  with `slot` (an `icons()` entry of door `k`), that icon slot's built-in icon wherever it is drawn.
 *  `label` leads the row; `changed()` runs after a change landed (before repaintDoors). */
function doorIconRow(k, label, changed, slot) {
  const key = slot ? k : iconKey(k), skey = slot ? `icon:${slot.slot}` : 'icon', shown = h('span', { class: 'ds-ico' });
  const file = h('input', { type: 'file', accept: 'image/png,image/jpeg,image/gif,image/webp', hidden: true, onchange: () => { const f = file.files[0]; file.value = ''; if (f) setIcon(f); } });
  const resetB = h('button', { class: 'btn', type: 'button', onclick: () => setIcon(null) }, t('door.icon_reset'));
  const paint = () => { shown.replaceChildren(slot ? slotIcon(key, slot) : icoEl(k)); resetB.hidden = !M.door_settings?.[key]?.[skey]; };
  async function setIcon(f) {
    let opt = { method: 'DELETE' };
    if (f) { const fd = new FormData(); fd.append('file', f, f.name || 'icon'); opt = { body: fd }; }
    const r = await api(`/api/doors/${encodeURIComponent(key)}/icon${slot ? `/${encodeURIComponent(slot.slot)}` : ''}`, opt).catch(fail); if (!r) return;
    M.door_settings = r.door_settings; paint(); changed?.(); repaintDoors();
  }
  const el = h('div', { class: 'ds-row', 'data-door-row': slot ? `${key}:${slot.slot}` : key,
      ondragover: e => { if (e.dataTransfer?.types.includes('Files')) e.preventDefault(); },
      ondrop: e => { const f = e.dataTransfer?.files?.[0]; if (!f) return; e.preventDefault(); e.stopPropagation(); setIcon(f); } },
    h('div', { class: 'ds-lbl' }, label), shown,
    h('button', { class: 'btn', type: 'button', onclick: () => file.click() }, t('door.icon_upload')), resetB, file);
  paint();
  return { el, setIcon };
}
/* ── icon slots ──────────────────────────────────────────────────────────
   An element a module draws with a replaceable icon (a state, a level, a kind …), customizable in the settings hub's
   Icons section like the doors' icons in Modules. The module registers its slots with the `icons()` hook →
   `[{door, slot, label, glyph?}]` — `door` = its door key (the slots are listed under it), `slot` = `[a-z0-9_-]`,
   `label` = the slot's row, `glyph` = the built-in icon shown there (text, or `() => element`). It draws the element as
   `<span data-zw-icon="<door>:<slot>">built-in content</span>` (server HTML or JS) and calls `zw.icons.paint(root)`
   once it is in the DOM: an uploaded picture (/api/meta.door_settings[door]['icon:<slot>']) replaces the content with
   an `img.ico-img` (sized by the module's CSS); without one the built-in content stays. An upload or reset in any
   window repaints every slot in the document (SSE `doors` → repaintDoors). */
const slotFile = (door, slot) => M?.door_settings?.[door]?.[`icon:${slot}`];
const iconSlots = () => zwHook('icons').filter(s => /^[a-z0-9_-]{1,64}$/.test(s?.door) && /^[a-z0-9_-]{1,64}$/.test(s.slot) && s.label);
/** A slot's icon in its settings row: the uploaded picture, else the built-in glyph. */
function slotIcon(door, s) {
  const f = slotFile(door, s.slot);
  return f ? h('img', { class: 'ico-img', src: `/f/${f}`, alt: '' }) : typeof s.glyph === 'function' ? s.glyph() : (s.glyph ?? '');
}
/** Every [data-zw-icon] element under `root`: the uploaded picture, else back to the element's built-in content. */
function paintIcons(root = document) {
  for (const el of root.querySelectorAll('[data-zw-icon]')) {
    const [door, slot] = el.dataset.zwIcon.split(':'), f = slotFile(door, slot);
    if (el.__zwIcon == null) el.__zwIcon = el.innerHTML;
    if (f) {
      const src = `/f/${f}`;
      if (el.firstElementChild?.getAttribute('src') !== src) el.replaceChildren(h('img', { class: 'ico-img', src, alt: '' }));
    } else if (el.innerHTML !== el.__zwIcon) el.innerHTML = el.__zwIcon;
  }
}
zw.icons = { paint: paintIcons };
/** The centred modal (.ask-bg / .ask) of the door settings dialog and the settings hub: Esc, the backdrop or Close
 *  shut it and give the focus back. `cls` = the .ask's own class, `body` = its children above the Close button,
 *  `gone()` runs once it is shut. Returns the .ask element. */
function settingsModal(cls, label, body, gone) {
  const prev = document.activeElement;
  const done = () => { document.removeEventListener('keydown', kd, true); bg.remove(); gone?.(); prev?.focus?.(); };
  const kd = e => { if (e.key === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); done(); } };
  const closeB = h('button', { class: 'btn primary', type: 'button', onclick: done }, t('door.close'));
  const box = h('div', { class: `ask ${cls}`, role: 'dialog', 'aria-modal': 'true', 'aria-label': label }, ...body, h('div', { class: 'ask-btns' }, closeB));
  const bg = h('div', { class: 'ask-bg', onclick: e => { if (e.target === bg) done(); } }, box);
  document.addEventListener('keydown', kd, true);
  document.body.append(bg); closeB.focus();
  return box;
}
/** Door settings: right click on a door (data-door — a nav entry, a Start module button; Shift+right-click keeps the
 *  native menu) opens its settings in the centred modal. App-wide (/api/meta.door_settings, shared by every user),
 *  every change reaches every open window (SSE `doors` → repaintDoors). One setting so far — Icon (doorIconRow); a
 *  file dropped anywhere on the dialog sets it too. The settings hub's Modules section lists the same row per door. */
function doorSettings(k) {
  closePop();
  const head = h('span', { class: 'ds-hico' });
  const paintHead = () => head.replaceChildren(icoEl(k, undefined, 'dico'));
  const row = doorIconRow(k, t('door.icon'), paintHead);
  paintHead();
  const box = settingsModal('door-set', `${doorLabel(k)} · ${t('door.settings')}`, [
    h('div', { class: 'ds-head' }, head, h('span', {}, doorLabel(k)), h('span', { class: 'muted' }, t('door.settings'))),
    row.el, h('div', { class: 'ds-hint muted' }, t('door.icon_hint'))]);
  box.addEventListener('dragover', e => { if (e.dataTransfer?.types.includes('Files')) e.preventDefault(); });
  box.addEventListener('drop', e => { const f = e.dataTransfer?.files?.[0]; if (!f) return; e.preventDefault(); row.setIcon(f); });
}
/* ── settings hub ────────────────────────────────────────────────────────
   One window for every setting: the corner's ☰ opens it, so do "All settings…" in the header ☰ pop and the sidebar
   footer (no corner: phones, tablets, the sidebar layout). Sections on the left, the chosen one on the right
   (remembered per device, localStorage zw-settings). Kernel sections: General (rank 0 — footBox: user, module foot
   lines, font size, Light/Dark, Sign out), Modules (rank 10 — every door's icon, the row of its right-click
   settings) and Icons (rank 20 — every icon slot, grouped by door; only while a module registers one). A module adds
   a section with the `settings()` hook → `[{id, title, rank?, build()}]` (rank default 50):
   `build()` returns the section's element, called on every show of the section and on `zw.settings.refresh(id)`.
   `zw.settings.open(id?)` opens the hub (at section `id`, else the last one shown). */
let hubOpen = null;   // the open hub: { show(id), refresh(id?) }
const settingsSections = () => [
  { id: 'general', rank: 0, title: t('settings.general'), build: () => footBox(false) },
  { id: 'doors', rank: 10, title: t('settings.doors'), build: settingsDoors },
  iconSlots().length && { id: 'icons', rank: 20, title: t('settings.icons'), build: settingsIcons },
  ...zwHook('settings'),
].filter(s => s?.id && s.title && typeof s.build === 'function').sort((a, b) => (a.rank ?? 50) - (b.rank ?? 50));
/** Modules section: Start (when the app has it) and every front door (AppSpec.nav), one icon row each. */
function settingsDoors() {
  const keys = [...(hasStart() ? [HOME_ID] : []), ...(M.app?.nav || []).filter(k => ENT(k) || zw.pages[k])];
  return h('div', { class: 'sh-doors' }, h('div', { class: 'ds-hint muted' }, t('settings.doors_hint')),
    ...keys.map(k => doorIconRow(k, doorLabel(k)).el));
}
/** Icons section: every icon slot, under its door's icon + label, in registration order. */
function settingsIcons() {
  const slots = iconSlots(), doors = [...new Set(slots.map(s => s.door))];
  return h('div', { class: 'sh-doors' }, h('div', { class: 'ds-hint muted' }, t('settings.icons_hint')),
    ...doors.flatMap(d => [h('div', { class: 'sh-grp' }, icoEl(d, undefined, 'dico'), doorLabel(d)),
      ...slots.filter(s => s.door === d).map(s => doorIconRow(d, s.label, null, s).el)]));
}
function settingsOpen(id) {
  closePop();
  if (hubOpen) { if (id) hubOpen.show(id); return; }
  const secs = settingsSections();
  const nav = h('div', { class: 'sh-nav', role: 'tablist' }), pane = h('div', { class: 'sh-pane', role: 'tabpanel' });
  let cur = null;
  const show = sid => {
    const s = secs.find(x => x.id === sid) || secs[0];
    cur = s.id; localStorage.setItem('zw-settings', cur);
    for (const b of nav.children) { const on = b.dataset.sec === cur; b.classList.toggle('on', on); b.setAttribute('aria-selected', String(on)); }
    pane.replaceChildren(s.build() || ''); pane.scrollTop = 0;
  };
  secs.forEach(s => nav.append(h('button', { class: 'sh-tab', type: 'button', role: 'tab', 'data-sec': s.id, onclick: () => show(s.id) }, s.title)));
  hubOpen = { show, refresh: sid => { if (sid && sid !== cur) return; const y = pane.scrollTop; show(cur); pane.scrollTop = y; } };
  settingsModal('shub', t('settings.title'), [h('div', { class: 'ds-head' }, h('span', {}, t('settings.title'))), h('div', { class: 'sh-body' }, nav, pane)], () => { hubOpen = null; });
  show(id || localStorage.getItem('zw-settings'));
}
zw.settings = { open: id => { if (M) settingsOpen(id); }, refresh: id => hubOpen?.refresh(id) };
/** A door setting changed: this window's door surfaces show it now — nav, corner tools, quickbar, work tabs, Start's
 *  module row, the page title, every icon slot and an open settings hub's Modules / Icons section; every other
 *  surface picks it up on its next render. */
function repaintDoors() {
  if (!S.win) { renderSide(); cornerIcons(); zw.q?.paint(); wtRender(); const d = S.start && $('#view .sdoors'); if (d) d.replaceWith(startDoors()); }
  const ti = $('#title > .dico'); if (ti && pageTitle.key != null) ti.replaceWith(icoEl(pageTitle.key, undefined, 'dico'));
  paintIcons();
  hubOpen?.refresh('doors'); hubOpen?.refresh('icons');
}
async function showStart() {
  if (S.detail || $('#detail').classList.contains('open')) closeDetail();
  S.review = true; S.start = true; S.hist = false; S.doc = null; renderSide();
  pageHash('#start');
  pageTitle(HOME_ID); $('#tabs').innerHTML = ''; $('#bar').innerHTML = ''; $('#selbar').classList.remove('on'); $('#gear').hidden = true;
  const box = $('#view'); box.innerHTML = '';
  const slots = startSlots();
  const shown = slots.map((s, i) => [s, i, slotTarget(s)]).filter(x => x[2]);
  const doors = startDoors();
  if (!shown.length) { box.append(doors ? h('div', { class: 'scroll' }, doors) : h('div', { class: 'empty-state' }, t('start.empty'))); return; }
  const grid = h('div', { class: 'start' }); let dragI = null;
  const dragWire = (el, i) => {
    labelDrag(el, () => { dragI = i; });
    el.addEventListener('dragend', () => { dragI = null; });
    el.addEventListener('dragenter', e => { if (dragI != null) e.preventDefault(); });
    el.addEventListener('dragover', e => { if (dragI != null) e.preventDefault(); });
    el.addEventListener('drop', async e => { e.preventDefault(); if (dragI == null || dragI === i) return; const a = [...slots]; a.splice(i, 0, ...a.splice(dragI, 1)); dragI = null; await saveSlots(a); showStart(); });
  };
  // ⚙ widget menu: sidebar pin · inline/card (views only) · remove from Start
  const gear = (s, i, t) => h('button', { class: 'btn sm sgear', title: window.t('widget.settings'), onclick: ev => {
    ev.stopPropagation();
    const act = (icon, label, fn) => h('div', { class: 'vs-item', onclick: async () => { closePop(); await fn(); } }, h('span', { class: 'ic' }, icon), h('span', { class: 'grow' }, label));
    pop(ev.currentTarget, p => p.append(
      act(isSidePinned(s) ? '📌' : '📍', isSidePinned(s) ? window.t('widget.side_unpin') : window.t('widget.side_pin'), () => toggleSide(s)),
      t.view ? act(s.display === 'inline' ? '▦' : '☰', s.display === 'inline' ? window.t('widget.as_card') : window.t('widget.inline'), async () => {
        const a = slots.map((x, j) => j !== i ? x : x.display === 'inline' ? (({ display, limit, ...r }) => r)(x) : { ...x, display: 'inline' });
        await saveSlots(a); showStart(); }) : null,
      t.view && s.display === 'inline' ? limitRow(s, i, slots) : null,
      h('div', { class: 'sep' }),
      act('✕', window.t('widget.start_remove'), async () => { await saveSlots(slots.filter((_, j) => j !== i)); showStart(); })));
  } }, '⚙');
  // inline → card in one visible click (the ⚙ only shows on hover, so the way back was hard to find)
  const asCard = i => h('button', { class: 'btn sm scardbtn', title: window.t('widget.as_card'), 'aria-label': window.t('widget.as_card'), onclick: async ev => {
    ev.stopPropagation();
    await saveSlots(slots.map((x, j) => j !== i ? x : (({ display, limit, ...r }) => r)(x))); showStart(); } }, '▦');
  for (const [s, i, t] of shown) {
    if (t.view && s.display === 'inline') { const sec = inlineSection(s, t, asCard(i), gear(s, i, t)); dragWire($('.sih', sec), i); grid.append(sec); continue; }
    const n = h('span', { class: 'n muted' }, t.view ? '…' : '');
    const card = h('div', { class: 'scard', draggable: 'true', title: t.title, 'data-href': t.href || null, 'data-title': t.title, onclick: t.go },
      t.key ? icoEl(t.key, undefined, 'ic') : h('span', { class: 'ic' }, t.icon), h('div', { class: 'grow' }, h('div', { class: 'nm' }, t.title), h('div', { class: 'muted small' }, t.subKey ? icoEl(t.subKey, undefined, 'dico') : null, t.sub)), n,
      gear(s, i, t));
    dragWire(card, i);
    if (t.view) api('/api/query', { read: true, body: { entity: t.view.entity, config: t.view.config } }).then(d => { n.textContent = `${d.rows?.length ?? ''}`; }).catch(() => { n.textContent = ''; });
    grid.append(card);
  }
  box.append(h('div', { class: 'scroll' }, doors, grid));
}

/* Inline widget: full-width section — header (name, total, link to the full view) + the view's first `limit` rows
   drawn in the view's own layout (table / gallery / list / board) by the same renderers as the open view, through
   a read-only context (renderLayout). `limit` per slot, set in the ⚙ menu (limitRow); unset = INLINE_LIMIT. */
const INLINE_LIMIT = 20, INLINE_MAX = 80;
/** ⚙ menu row: max rows of an inline widget — range slider (1…INLINE_MAX, default ≈ ¼) + typed number, kept in sync;
 *  saved on release / Enter / blur. The popover stays open while the Start page redraws. */
function limitRow(s, i, slots) {
  const cur = s.limit || INLINE_LIMIT;
  const rng = h('input', { type: 'range', class: 'lim-rng', min: '1', max: String(INLINE_MAX), step: '1', value: String(Math.min(cur, INLINE_MAX)) });
  const num = h('input', { type: 'number', class: 'inp lim-num', min: '1', max: '999', step: '1', value: String(cur) });
  let saved = cur;
  const save = async n => {
    n = Math.max(1, Math.min(999, Math.round(+n) || INLINE_LIMIT)); num.value = n; rng.value = Math.min(n, INLINE_MAX);
    if (n === saved) return; saved = n; slots[i] = { ...slots[i], limit: n };
    await saveSlots([...slots]); const p = openPop; showStart(); if (p) openPop = p;
  };
  rng.addEventListener('input', () => { num.value = rng.value; });
  rng.addEventListener('change', () => save(rng.value));
  num.addEventListener('input', () => { if (+num.value >= 1) rng.value = Math.min(+num.value, INLINE_MAX); });
  num.addEventListener('change', () => save(num.value));
  num.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); save(num.value); } });
  return h('div', { class: 'vs-lim', title: t('widget.limit_title') },
    h('span', { class: 'ic' }, '#'), h('span', {}, t('widget.limit_label')), rng, num);
}
/** First n rows of a query result; group (and sub-group) counts trimmed to match, so grouped layouts stay aligned. */
function capRows(d, n) {
  if (d.rows.length <= n) return d;
  const cut = (gs, left) => { const out = []; for (const g of gs || []) { if (left <= 0) break; const c = Math.min(g.count, left); out.push({ ...g, count: c, ...(g.subs ? { subs: cut(g.subs, c) } : {}) }); left -= c; } return out; };
  return { ...d, rows: d.rows.slice(0, n), groups: cut(d.groups, n) };
}
/** Read-only kernel table over an arbitrary id set (ADR 0028 §1) — a module's report section draws through the
 *  same renderLayout as any view (thumbnails, renderers, AD-number opens the record, pipette, tooltips).
 *  spec = {entity, ids, columns: [field keys | {field, width}], sorts?, wrap_cols?, extra?: [{key, label, width, wrap?,
 *  cell(row) → node}], missing?(ids) → node}. Rows keep the order of `ids` unless `sorts` is given; ids the query
 *  does not return (trashed, deleted) go to `missing` (default: a muted line above the table). `host` must be a
 *  positioned box with a height (`.tbl` is absolute, inset 0). Returns {reload()}; `rows` = the last query rows. */
function rowTable(host, spec) {
  const out = { rows: [], reload: () => draw() };
  async function draw() {
    const ids = (spec.ids || []).map(Number).filter(Number.isFinite);
    const columns = (spec.columns || []).map(c => typeof c === 'string' ? { field: c } : c);
    const cfg = { columns, wrap_cols: spec.wrap_cols || [], frozen: spec.frozen ?? 1, ...(spec.sorts ? { sorts: spec.sorts } : {}) };
    let d = { fields: [], rows: [], aggs: {}, groups: [] };
    if (ids.length) {
      try { d = await api('/api/query', { read: true, body: { entity: spec.entity, config: cfg, extra: { field: '_ids', cmp: '', value: ids } } }); }
      catch { host.replaceChildren(h('div', { class: 'muted pad' }, t('load.failed'))); return; }
    }
    if (!spec.sorts) { const pos = new Map(ids.map((id, i) => [id, i])); d.rows.sort((a, b) => (pos.get(a.id) ?? 1e9) - (pos.get(b.id) ?? 1e9)); }
    out.rows = d.rows;
    const got = new Set(d.rows.map(r => r.id)), miss = ids.filter(id => !got.has(id));
    host.replaceChildren(); host.classList.add('rt-host');
    const mnode = miss.length ? (spec.missing ? spec.missing(miss) : h('div', { class: 'rt-miss muted small' }, t('rowtable.missing', { n: miss.length, ids: miss.join(', ') }))) : null;
    if (mnode) host.append(mnode);
    if (!d.rows.length) { if (!mnode) host.append(h('div', { class: 'muted pad' }, t('table.no_rows_dot'))); return; }
    const box = h('div', { class: 'rt-box' }); host.append(box);
    renderLayout(box, { entity: spec.entity, cfg, vtype: 'table', data: d, sel: new Set(), collapsed: new Set(), search: '', trash: false, ro: true, extra: spec.extra || [] });
  }
  draw();
  return out;
}
zw.rowTable = rowTable;
function inlineSection(s, t, cardBtn, gearBtn) {
  const v = t.view, n = h('span', { class: 'n muted' }, '…'), lim = s.limit || INLINE_LIMIT;
  const body = h('div', { class: 'sbody' }, h('div', { class: 'muted pad' }, loader()));
  const sec = h('div', { class: `sinline lay-${v.type || 'table'}` },
    h('div', { class: 'sih', draggable: 'true' },
      h('span', { class: 'ic' }, t.icon),
      h('span', { class: 'nm', 'data-href': t.href, 'data-title': t.title, onclick: t.go }, t.title),
      h('span', { class: 'muted small' }, icoEl(t.subKey, undefined, 'dico'), t.sub), n, h('span', { class: 'grow' }),
      h('span', { class: 'all', 'data-href': t.href, 'data-title': t.title, onclick: t.go }, window.t('view.all')), cardBtn, gearBtn),
    body);
  const vcfg = structuredClone(v.config || {}), vtype = v.type || 'table';
  const ctx = d => ({ entity: v.entity, cfg: vcfg, vtype, data: d, sel: new Set(), collapsed: new Set(), search: '', trash: false, ro: true });
  if (isChart({ vtype, cfg: vcfg })) {
    chartData(v.entity, vcfg).then(c => {
      n.textContent = `${c.rows}`; body.innerHTML = '';
      renderChart(body, { ...ctx({ fields: [], rows: [], chart: c }), small: true });
    }).catch(() => { body.innerHTML = ''; body.append(h('div', { class: 'muted pad' }, window.t('load.failed'))); });
    return sec;
  }
  api('/api/query', { read: true, body: { entity: v.entity, config: v.config } }).then(d => {
    n.textContent = `${d.rows.length}`; body.innerHTML = '';
    if (!d.rows.length) { body.append(h('div', { class: 'muted pad' }, window.t('table.no_rows_dot'))); return; }
    renderLayout(body, ctx(capRows(d, lim)));
    if (d.rows.length > lim) body.append(h('div', { class: 'lf', 'data-href': t.href, 'data-title': t.title, onclick: t.go }, window.t('more.n', { n: d.rows.length - lim })));
  }).catch(() => { body.innerHTML = ''; body.append(h('div', { class: 'muted pad' }, window.t('load.failed'))); });
  return sec;
}

/* ── quick switcher ──────────────────────────────────────────────────── */
let qsHits = [], qsHl = 0;
function openQS() { $('#qs').classList.add('open'); const i = $('#qsi'); i.placeholder = t('qs.placeholder', { kb: zw.keys.display('search.open_alt') }); i.value = ''; $('#qsr').innerHTML = ''; i.focus(); }
function closeQS() { $('#qs').classList.remove('open'); }
$('#qs')?.addEventListener('mousedown', e => { if (e.target.id === 'qs') closeQS(); });
$('#qsi')?.addEventListener('input', () => { clearTimeout(openQS.t); openQS.t = setTimeout(qsSearch, 120); });
$('#qsi')?.addEventListener('keydown', e => {
  if (e.key === 'Escape') closeQS();
  if (e.key === 'ArrowDown') { qsHl = Math.min(qsHl + 1, qsHits.length - 1); drawQS(); e.preventDefault(); }
  if (e.key === 'ArrowUp') { qsHl = Math.max(qsHl - 1, 0); drawQS(); e.preventDefault(); }
  if (e.key === 'Enter') { const x = qsHits[qsHl]; if (x) { closeQS(); x.go(); } }
});
async function qsSearch() {
  const q = $('#qsi').value.trim();
  const nav = [];
  const ql = q.toLowerCase();
  for (const e of M.entities) if (!ql || e.label.toLowerCase().includes(ql)) nav.push({ t: e.label, key: e.key, e: t('qs.database'), href: `#e=${e.key}`, go: () => { S.review = false; selectEntity(e.key); } });
  // module pages (`zw.pages`) and module tools (hook `commands()`) register themselves here, so ⌘O reaches every
  // module page and tool without a sidebar click; match on title, id and optional `keywords`
  const hit = (...xs) => !ql || xs.some(x => String(x || '').toLowerCase().includes(ql));
  for (const [id, pg] of Object.entries(zw.pages)) if (pg.search !== false && hit(pg.title, id, pg.keywords) && !M.entities.some(e => e.label === pg.title)) nav.push({ t: pg.title, key: id, e: t('qs.module'), href: `#${id}`, go: () => pg.show() });
  for (const v of M.views) if (ql && v.name.toLowerCase().includes(ql)) nav.push({ t: v.name, e: t('qs.view', { label: ENT(v.entity).label }), href: `#e=${v.entity}&v=${v.id}`, go: () => { S.review = false; selectEntity(v.entity, v.id); } });
  for (const c of zwHook('commands')) if (c?.title && c.run && hit(c.title, c.id, c.keywords)) nav.push({ t: c.title, icon: c.icon, e: c.sub || t('qs.tool'), go: () => c.run() });
  const rows = q.length >= 2 ? await api(`/api/search?q=${encodeURIComponent(q)}`).catch(() => []) : [];
  const wk = (await zw.wiki?.search(q, 6).catch(() => [])) || [];   // ADR 0014: group "Wiki"
  if ($('#qsi').value.trim() !== q) return;   // a newer keystroke won
  qsHits = [...rows.map(r => ({ t: r.title || '#' + r.id, cover: r.cover, e: ENT(r.entity).singular, href: addrOf(r.entity, r.id), go: () => openDetail(r.entity, r.id, false, r.title || '') })), ...nav].slice(0, 34)
    .concat(wk.map(x => ({ t: x.name, key: wikiDoor(x.key), icon: x.icon, e: x.subgroup, grp: 'Wiki', wiki: true, href: zw.wiki.addr(x.key), go: () => zw.wiki.open(x.key) })));
  qsHl = 0; drawQS();
}
/** One hit: thumbnail (a record's cover), else the box with the hit's icon — a door's through icoEl (`key`), else
 *  its own glyph (`icon`: a tool, a wiki entry that is no door) — then the plain label. */
function drawQS() {
  const r = $('#qsr'); r.innerHTML = '';
  qsHits.forEach((x, i) => (x.grp && x.grp !== qsHits[i - 1]?.grp ? r.append(h('div', { class: 'qs-g' }, x.grp)) : 0, r.append(h('div', { class: `hit ${i === qsHl ? 'hl' : ''} ${x.wiki ? 'wk-hit' : ''}`, 'data-href': x.href || null, 'data-title': x.t, onclick: () => { closeQS(); x.go(); } },
    x.cover ? coverImg({ src: thumb(x.cover), alt: '' }, () => h('div', { class: 'ph' }, x.key ? icoEl(x.key, x.icon || undefined, 'qic') : x.icon || null)) : h('div', { class: 'ph' }, x.key ? icoEl(x.key, x.icon || undefined, 'qic') : x.icon || null), x.t, h('span', { class: 'e' }, x.e)))));
}

/* ── find on page (desktop app only: WebKitGTK has no find bar; browsers keep their own) ── */
let findBar = null, findHits = [], findAt = -1;
function findText() {
  const q = $('input', findBar).value.toLowerCase();
  findHits = []; findAt = -1;
  if (q) {
    const tw = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT, { acceptNode: n => (n.parentElement.closest('#zfind,script,style') || !n.parentElement.getClientRects().length) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT });
    for (let n; (n = tw.nextNode());) {
      const t = n.data.toLowerCase();
      for (let i = t.indexOf(q); i >= 0; i = t.indexOf(q, i + q.length)) { const r = new Range(); r.setStart(n, i); r.setEnd(n, i + q.length); findHits.push(r); }
    }
  }
  CSS.highlights.set('zf', new Highlight(...findHits));
  findStep(1);
}
function findStep(d) {
  if (findHits.some(r => !r.startContainer.isConnected)) { findAt = -1; return findText(); }   // page re-rendered
  findAt = findHits.length ? (findAt + d + findHits.length) % findHits.length : -1;
  const cur = findHits[findAt];
  CSS.highlights.set('zf-cur', cur ? new Highlight(cur) : new Highlight());
  cur?.startContainer.parentElement.scrollIntoView({ block: 'center', inline: 'nearest' });
  $('.n', findBar).textContent = $('input', findBar).value ? (findHits.length ? `${findAt + 1}/${findHits.length}` : '0/0') : '';
}
function openFind() {
  if (!findBar) {
    const inp = h('input', { placeholder: t('find.placeholder'), autocomplete: 'off' });
    inp.addEventListener('input', findText);
    inp.addEventListener('keydown', e => {
      if (e.key === 'Enter') { e.preventDefault(); findStep(e.shiftKey ? -1 : 1); }
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeFind(); }
    });
    findBar = h('div', { id: 'zfind' }, inp, h('span', { class: 'n' }),
      h('button', { class: 'btn sm', title: t('find.prev'), onclick: () => findStep(-1) }, '↑'),
      h('button', { class: 'btn sm', title: t('qs.next'), onclick: () => findStep(1) }, '↓'),
      h('button', { class: 'btn sm', title: t('qs.close'), onclick: closeFind }, '✕'));
    document.body.append(findBar);
  }
  findBar.classList.add('open');
  const i = $('input', findBar); i.focus(); i.select(); if (i.value) findText();
}
function closeFind() { findBar?.classList.remove('open'); CSS.highlights.delete('zf'); CSS.highlights.delete('zf-cur'); findHits = []; }

/* ── X-Ray (ADR 0008) ─────────────────────────────────────────────────────
   Tap Opt/Alt → toggles the X-ray layer: technical detail (field keys, versions, ids) + insight marks painted onto
   table cells and detail property keys (labels). Tap again turns it off.
   Two extension points, both cheap:
   1. Marks (data): `POST /api/insight/{entity} {ids}` → [{row, field, state, group, note}] — core adds field
      provenance (who wrote it last), each module adds its own via `Module::insights` (Rust). field '' = row line.
      Two channels (0.10.12): ORIGIN = cell fill (where the value came from: info = a person, no fill · research blue ·
      enrich violet · legacy grey (old mapping tool / Notion import) · agent brown (other job)); READINESS = cell frame
      (missing red · warn amber · ok green). Row lines (field '') keep filled dots/pills.
   2. Markup: any element with class `xr-only` is shown only while X-ray is on — put technical details there.
   A module script can also register `zw.registerModule({id, xray: (ctx) => void})`; it runs after every
   paint with ctx = {marks, entity, detail}. */
const XR = { on: false, cache: new Map(), seq: 0 };
const XR_RANK = { missing: 3, warn: 2, ok: 1 };                     // readiness → frame
const XR_ORIGIN = ['info', 'research', 'enrich', 'legacy', 'agent']; // origin → fill
const XR_WIKI_HINT = t('xray.wiki_hint', { kb: `${MOD}+${t('hint.middle_click')}` });   // ADR 0014
function xraySet(on) {
  if (XR.on === on) return;
  XR.on = on; document.body.classList.toggle('xray', on);
  requestAnimationFrame(fitTabs);   // Alt-View scope labels widen the tabs
  if (on) xrayPaint(); else xrayClear();
  if (S.detail && $('#detail').classList.contains('open')) openDetail(S.detail.entity, S.detail.id, true);   // the open record re-renders for the new mode (e.g. the history section)
}
function xrayClear() {
  document.querySelectorAll('[data-xm]').forEach(el => {
    el.classList.remove('xm-missing', 'xm-warn', 'xm-ok', ...XR_ORIGIN.map(o => 'xo-' + o));
    if ('xot' in el.dataset) { el.title = el.dataset.xot; delete el.dataset.xot; }
    delete el.dataset.xm; delete el.dataset.xo;
  });
  document.querySelectorAll('.xr-dots, .xr-lines').forEach(x => x.remove());
  document.querySelectorAll('.xr-sold').forEach(x => x.classList.remove('xr-sold'));
}
async function xrayMarks(ek, ids) {
  const want = ids.filter(id => !XR.cache.has(`${ek}:${id}`));
  if (want.length) {
    const r = await api(`/api/insight/${ek}`, { body: { ids: want } }).catch(() => null);
    if (!r) return null;
    want.forEach(id => XR.cache.set(`${ek}:${id}`, []));
    for (const m of r.marks) XR.cache.get(`${ek}:${m.row}`)?.push(m);
  }
  return ids.flatMap(id => XR.cache.get(`${ek}:${id}`) || []);
}
function xrayMark(el, m) {
  if (!('xm' in el.dataset)) { el.dataset.xot = el.title || ''; el.title = ''; el.dataset.xm = ''; }
  if (XR_ORIGIN.includes(m.state)) { el.classList.add('xo-' + m.state); el.dataset.xo = m.state; }
  else {
    const cur = el.dataset.xm;
    if (!cur || XR_RANK[m.state] > XR_RANK[cur]) { if (cur) el.classList.remove('xm-' + cur); el.classList.add('xm-' + m.state); el.dataset.xm = m.state; }
  }
  el.title = (el.title ? el.title.replace(XR_WIKI_HINT, '') + '\n' : '') + `${m.group}: ${m.note}` + XR_WIKI_HINT;
}
async function xrayPaint() {
  const seq = ++XR.seq;
  const jobs = [];
  if (S.data && S.vtype !== 'board') jobs.push([S.entity, S.data.rows.slice(0, 2000).map(r => r.id), 'table']);
  if (S.detail) jobs.push([S.detail.entity, [S.detail.id], 'detail']);
  const got = await Promise.all(jobs.map(([ek, ids]) => xrayMarks(ek, ids)));
  if (seq !== XR.seq || !XR.on) return;
  xrayClear();
  jobs.forEach(([ek, , where], i) => {
    const marks = got[i] || [];
    const rows = new Map();
    for (const m of marks) { if (!rows.has(m.row)) rows.set(m.row, []); rows.get(m.row).push(m); }
    if (where === 'table') {
      for (const [id, ms] of rows) {
        const r = document.querySelector(`#view .tbl .r[data-id="${id}"]`); if (!r) continue;
        for (const m of ms) { if (!m.field) continue; const c = r.querySelector(`.c[data-f="${m.field}"]`); if (c) xrayMark(c, m); }
        if (ms.some(m => !m.field && m.state === 'sold')) r.classList.add('xr-sold');   // sold product → whole row greyed
        const lines = ms.filter(m => !m.field && m.state !== 'sold');
        if (lines.length) {
          const t = r.querySelector('.c.title') || r.querySelector('.c[data-f]');
          t?.prepend(h('span', { class: 'xr-dots', title: lines.map(m => `${m.group}: ${m.note}`).join('\n') }, lines.map(m => h('i', { class: 'xm-' + m.state }, m.group[0]))));
        }
      }
    } else {
      const box = $('#detail'); const ms = rows.get(S.detail.id) || [];
      // detail: the mark goes on the property KEY (label), not the value; image strip has no key → strip itself
      for (const m of ms) { if (!m.field) continue; const ks = box.querySelectorAll(`.pk[data-fk="${m.field}"]`); (ks.length ? ks : box.querySelectorAll(`.imgs[data-f="${m.field}"]`)).forEach(el => xrayMark(el, m)); }
      const panel = box.querySelector(`[data-xr-panel="${ek}:${S.detail.id}"]`);
      if (panel) {
        const groups = new Map();
        for (const m of ms) { if (!m.field) { if (!groups.has(m.group)) groups.set(m.group, []); groups.get(m.group).push(m); } }
        panel.append(h('div', { class: 'xr-lines' }, [...groups].map(([g, ls]) => h('div', {}, h('b', {}, g + ' '), ls.map(m => h('span', { class: 'xr-pill xm-' + m.state }, m.note))))));
      }
    }
    for (const mod of Object.values(zw.modules)) try { mod.xray?.({ marks, entity: ek, detail: where === 'detail' }); } catch (e) { console.warn('xray', mod.id, e); }
  });
}
function xrayKeys() {
  // a bare Alt tap (press + release, no other key in between) toggles X-Ray; Alt+←/→ etc. does not
  let armed = false;
  document.addEventListener('keydown', e => { armed = e.key === 'Alt' && !e.repeat ? true : (e.key === 'Alt' ? armed : false); }, true);
  document.addEventListener('keyup', e => {
    if (e.key !== 'Alt') return;
    e.preventDefault();   // no browser menu bar on a bare Alt tap
    if (armed) xraySet(!XR.on);
    armed = false;
  }, true);
  window.addEventListener('blur', () => { armed = false; });
}

/* ── keyboard ────────────────────────────────────────────────────────── */
/* Every global app-shell binding as a registry entry (ADR 0020 §7) — keys.js owns the mechanism and the bubble-phase
   dispatcher; this fills it once per boot. The registration SEQUENCE is the sequence of the old keys() if-chain, so
   the short-circuit semantics are byte-identical: ⌘K/⌘O search, ⌘R pull, desktop nav, ⌘F, ⌘Enter dialog submit before
   the work-tab keys, then the not-typing half (⌘Z, Escape, bare n / / with their typing, record-window and
   review guards). App state (TAURI, MAC, S, openEditor, openPop) is referenced inside when/run — those only evaluate
   at keypress time, long after this file's top level ran. The capture-phase dialog listeners above and the Q/X-Ray/
   wiki handlers stay untouched: capture runs first and their stopPropagation keeps them winning over this dispatcher.
   preventDefault stays inside each run body exactly as in the old chain (Escape never had one). Bare 1–8 belong to the quickbar (quickbar.js). */
function appKeys() {
  const typing = e => e.target.closest?.('input,textarea,[contenteditable="true"]');   // the old line 2661 guard
  const notTyping = e => !typing(e);
  const tabbed = () => !!TAURI && !S.win;   // work tabs: desktop only — in a browser these keys belong to the browser
  zw.keys.register({ id: 'search.open', combo: 'mod+k', run: () => openQS() });
  zw.keys.register({ id: 'search.open_alt', combo: 'mod+o', run: () => openQS() });   // ⌘O = global search (0.11.16)
  zw.keys.register({ id: 'app.reload', combo: 'mod+r', run: () => location.reload() });   // the ⤓ pull button (0.10.36)
  zw.keys.register({ id: 'nav.back', combo: 'alt+ArrowLeft', when: () => TAURI && !MAC, run: () => zw.back() });
  zw.keys.register({ id: 'nav.forward', combo: 'alt+ArrowRight', when: () => TAURI && !MAC, run: () => zw.back.forward() });
  zw.keys.register({ id: 'nav.back_mac', combo: 'mod+[', when: () => TAURI && MAC, run: () => zw.back() });   // ⌘[ / ⌘] like Safari/Finder (Mac app)
  zw.keys.register({ id: 'nav.forward_mac', combo: 'mod+]', when: () => TAURI && MAC, run: () => zw.back.forward() });
  // the same on a German Mac keyboard: '[' / ']' are ⌥5 / ⌥6 there, so ⌘[ arrives as ⌘⌥5 (e.altKey set) and the
  // ⌘[ binding above never matches; plus the US '[' key position (⌘ü on German) — what a Logi Options+ shortcut
  // recorded on a US-mapped device may play back (0.7.7)
  zw.keys.register({ id: 'nav.back_mac_de', combo: 'mod+alt+Digit5', when: () => TAURI && MAC, run: () => zw.back() });
  zw.keys.register({ id: 'nav.forward_mac_de', combo: 'mod+alt+Digit6', when: () => TAURI && MAC, run: () => zw.back.forward() });
  zw.keys.register({ id: 'nav.back_mac_pos', combo: 'mod+BracketLeft', when: () => TAURI && MAC, run: () => zw.back() });
  zw.keys.register({ id: 'nav.forward_mac_pos', combo: 'mod+BracketRight', when: () => TAURI && MAC, run: () => zw.back.forward() });
  zw.keys.register({ id: 'app.find', combo: 'mod+f', when: () => TAURI && window.CSS?.highlights, run: () => openFind() });
  zw.keys.register({ id: 'dialog.submit', combo: 'mod+Enter', when: e => !e.defaultPrevented, run: e => {   // frontmost dialog: inline editor › popover › Image Lab
    const scope = openEditor || openPop || document.querySelector('.zw-form') || document.querySelector('#view [data-submit-scope]');   // .zw-form: form window / modal (ADR 0033)
    const b = scope && (scope.querySelector('[data-submit]') || scope.querySelector('.btn.primary'));
    if (b && !b.disabled) { e.preventDefault(); b.click(); }
  } });
  zw.keys.register({ id: 'tabs.close_rec', combo: 'mod+w', when: () => !!TAURI && !!S.win, run: () => S.win.close ? S.win.close() : closeRecWin() });   // every utility window kind
  zw.keys.register({ id: 'tabs.new', combo: 'mod+t', label: 'tabs.new', when: tabbed, run: e => { e.preventDefault(); wtNew(); } });
  zw.keys.register({ id: 'tabs.close', combo: 'mod+w', label: 'tabs.close', when: tabbed, run: () => { if (WT.tabs.length < 2) closeRecWin(); else wtClose(WT.active); } });   // last tab → close the window
  zw.keys.register({ id: 'tabs.step', combo: 'mod+Tab', when: tabbed, run: e => { e.preventDefault(); wtStep(e.shiftKey ? -1 : 1); } });
  for (let d = 1; d <= 9; d++) zw.keys.register({ id: `tabs.jump${d}`, combo: `mod+${d}`, when: tabbed, run: e => { e.preventDefault(); wtJump(d); } });
  zw.keys.register({ id: 'edit.undo', combo: 'mod+z', when: notTyping, run: e => { e.preventDefault(); doUndo(); } });
  zw.keys.register({ id: 'app.escape', combo: 'Escape', when: notTyping, run: () => { if (openEditor) closeEditor(); else if (openPop) closePop(); else if ($('#qs').classList.contains('open')) closeQS(); else if (S.detail) leaveDetail(); else if (S.sel.size) { S.sel.clear(); render(); renderSel(); } else if (S.win?.kind === 'form') S.win.close?.(); else if (S.win?.kind === 'page' && !(S.review && zw.pages[S.page]?.ownsEsc)) closeRecWin(); } });   // page window: Esc closes it unless the page owns Esc (zw.pages[id].ownsEsc)
  const free = e => notTyping(e) && !detailWin() && !S.review;   // record window + review pages (the wiki too): n, / belong to the page
  zw.keys.register({ id: 'row.new', combo: 'n', when: free, run: e => { e.preventDefault(); newRow(); } });
  zw.keys.register({ id: 'search.focus', combo: '/', when: free, run: e => { e.preventDefault(); $('#bar input.inp')?.focus(); } });
}

/* ── live refresh ────────────────────────────────────────────────────── */
let sseDown = false;   // the stream broke: its reconnect re-syncs what was missed meanwhile (ADR 0048)
function sse() {
  const es = new EventSource('/api/events');
  let pending = null;
  es.onopen = () => { const was = sseDown; sseDown = false; if (OFF.on) setOnline(); else if (was) resync(); };
  es.onmessage = m => {
    let ev; try { ev = JSON.parse(m.data); } catch { return; }
    if (ev.kind === 'views') { api('/api/meta').then(m2 => { M.views = m2.views; M.options = m2.options; M.me = m2.me; if (detailWin()) return; if (!S.win) zw.q?.paint(); if (S.start) showStart(); if (!S.review) { if (S.viewId != null && !curView()) { selectEntity(S.entity); return; } renderTabs(); if (vsOpen?.() && vsPage === 'views') drawVS(vsOpen()); openPop?._redraw?.(); } if (ev.options && ev.actor !== M.user && !S.review && !openEditor) load(true); }); return; }
    if (ev.kind === 'doors') { M.door_settings = ev.door_settings; repaintDoors(); return; }
    if (ev.kind !== 'rows') return;
    (ev.ids || []).forEach(id => { XR.cache.delete(`${ev.entity}:${id}`); zw.tip?.forget(ev.entity, id); });   // record tooltip: no TTL, dropped on change
    if (ev.entity === S.entity && !S.review && !detailWin() && !openEditor) { clearTimeout(pending); pending = setTimeout(() => load(true), 150); }
    if (S.detail && ev.entity === S.detail.entity && ev.ids.includes(S.detail.id) && ev.actor && ev.actor !== M.user) {
      toast(t('row.changed_by', { actor: ev.actor }), 'warn'); openDetail(S.detail.entity, S.detail.id, true);
    }
    if (ev.actor && ev.actor !== M.user) api('/api/meta').then(m2 => { M.options = m2.options; zwHook('metaRefresh', m2); });
  };
  es.onerror = () => { sseDown = true; es.close(); setTimeout(sse, 3000); };
}

/* ── page dispatch (must stay last — see note near the top) ──────────── */
if (PAGE === 'login') {
  // The login page renders before /api/meta: the language comes from <html lang="{{LANG}}"> (ADR 0018).
  S.lang = document.documentElement.lang || 'de';
  for (const el of document.querySelectorAll('[data-t]')) {
    const vars = el.dataset.tVars ? JSON.parse(el.dataset.tVars) : undefined;
    const s = t(el.dataset.t, vars);
    if (el.dataset.tAttr) el.setAttribute(el.dataset.tAttr, s); else el.textContent = s;
  }
  const appName = $('h1')?.textContent?.trim();
  if (appName) document.title = `${appName} · ${t('login.title')}`;
  $('#f').addEventListener('submit', async e => {
    e.preventDefault();
    const fd = new FormData(e.target);
    const r = await fetch('/api/login', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ user: fd.get('user'), password: fd.get('password') }) });
    if (r.ok) { await wipeCaches(); location.href = '/'; }
    else $('#err').textContent = (await r.json().catch(() => ({}))).error || t('err.generic');
  });
} else boot();
