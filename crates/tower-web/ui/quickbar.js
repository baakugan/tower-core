/* Pipette (Q) + cursor ghost + clipboard token — ADR 0011 C2 + C4, contract `platform/quickbar-contract.md`.
   Loaded after app.js (shares its globals: h, t, S, M, ENT, thumb, toast, zw). CSP: no inline handlers.
   Desktop only: under the mobile media query (same as quickbar.css) Q does nothing and nothing is shown.

   Q over a `[data-q]` element arms the pipette: S.q = the payload (read from the DOM at press time — virtualised rows
   recycle under a stationary cursor), its token goes to the clipboard, and a half-transparent ghost of the held thing
   follows the pointer at its bottom-left. While armed, a capture-phase click handler swallows the next click and
   hands it to the drop resolver (C3: bind / link / copy value / run action / app drops via zw.registerDrop). Esc / right-click / a click with no drop
   target clears and releases the swallow, as do a paste and returning to the window after leaving it. Cmd/Ctrl+click on a drop target applies it and keeps the pipette armed. */
'use strict';
(() => {
  const MOBILE = '(hover: none), (pointer: coarse), (max-width: 820px)';
  const mq = window.matchMedia ? window.matchMedia(MOBILE) : { matches: false };
  const DX = 6, DY = 10;   // ghost offset from the pointer hotspot: its right edge DX px left, its top DY px below (tuned at gate 5)
  const ICONS = new Set(['record', 'token', 'file', 'value', 'action', 'create']);
  let px = -1, py = -1, raf = 0, ghost = null;

  /** The clipboard token of a payload — grammar v2 (ADR 0021): `@<app>/…`, app = `/api/meta` app.name = the app's MCP
   *  server name; null = nothing to copy (actions, create, a link without `tok`). view → `@<app>/view:<id> "name"`,
   *  entity module → `@<app>/<entity> "label"`, page module → `@<app>/page:<id> "title"`, wiki → `@<app>/wiki:<key> "name"`. */
  const tl = p => (p.t ? ' ' + JSON.stringify(String(p.t)) : '');   // the optional trailing title
  function token(p) {
    const ns = M?.app?.name ? `${M.app.name}/` : '';
    switch (p?.k) {
      case 'record': return `@${ns}${p.e}:${p.id}${tl(p)}`;
      case 'token': return String(p.t);
      case 'file': return `@${ns}file:${String(p.name || '').replace(/\.[^.]*$/, '')}`;
      case 'value': return `@${ns}${p.e}${p.id != null ? ':' + p.id : ''}.${p.f}:${JSON.stringify(String(p.v))}`;
      case 'link': return p.tok != null ? String(p.tok) : null;   // the page decides what a copy means (Files: the path)
      // views, sidebar entries and wiki pages copy too — view → MCP `find {view: id}`, entity → `find {database}`
      case 'view': return `@${ns}view:${p.id}${tl(p)}`;
      case 'module': return ENT(p.id) ? `@${ns}${p.id}${tl(p)}` : `@${ns}page:${p.id}${tl(p)}`;
      case 'wiki': return `@${ns}wiki:${p.key}${tl(p)}`;
      default: return null;
    }
  }

  /** Short human label of the held thing (ghost chip, toast). */
  function label(p) {
    switch (p.k) {
      case 'record': return p.t || `${ENT(p.e)?.singular || p.e} #${p.id}`;
      case 'token': return String(p.t);
      case 'value': return String(p.v);
      case 'action': return p.l || p.a;
      case 'create': return p.t || `+ ${ENT(p.e)?.singular || p.e}`;
      case 'view': case 'module': return p.t || String(p.id);
      case 'link': return p.t || String(p.href);
      case 'wiki': return p.t || String(p.key);
      default: return '';
    }
  }

  const icon = k => h('span', { class: `q-ic q-ic-${ICONS.has(k) ? k : 'any'}` });
  const cut = s => (s.length > 28 ? s.slice(0, 27) + '…' : s);

  /** Ghost content per payload kind (ADR 0011 amendment 4). */
  function ghostBody(p) {
    if (p.k === 'file' && p.name) return [h('img', { class: 'q-thumb', src: thumb(p.name, 160), alt: '' })];
    if (p.k === 'record' && p.c) return [h('img', { class: 'q-thumb', src: thumb(p.c, 160), alt: '' }), h('span', { class: 'q-chip' }, cut(label(p)))];
    if (p.k === 'record') return [h('span', { class: 'q-box' }, icon('record'), modGlyph(p.e) || navImg(p.e) ? icoEl(p.e, undefined, 'q-emoji') : null), h('span', { class: 'q-chip' }, cut(label(p)))];
    // a front door (nav item, app name, quickbar module slot): its module icon — the header bar's image when it has one
    if (p.k === 'module') return [h('span', { class: 'q-box' }, modGlyph(p.id) || navImg(p.id) ? icoEl(p.id, undefined, 'q-emoji solo') : icon('any')), h('span', { class: 'q-chip' }, cut(label(p)))];
    if (p.k === 'action') return [h('span', { class: 'q-box' }, p.i ? h('span', { class: 'q-emoji solo' }, p.i) : icon('action')), h('span', { class: 'q-chip' }, cut(label(p)))];
    if (p.k === 'value') return [h('span', { class: 'q-chip q-val' }, cut(label(p)))];
    if (p.k === 'link') return [h('span', { class: 'q-box' }, p.i ? h('span', { class: 'q-emoji solo' }, p.i) : icon('link')), h('span', { class: 'q-chip' }, cut(label(p)))];
    if (p.k === 'create') return [h('span', { class: 'q-box' }, icon('create'), modGlyph(p.e) || navImg(p.e) ? icoEl(p.e, undefined, 'q-emoji') : null), h('span', { class: 'q-chip' }, cut(label(p)))];
    if (p.k === 'wiki') return [h('span', { class: 'q-box' }, icoEl('wiki', undefined, 'q-emoji solo')), h('span', { class: 'q-chip' }, cut(label(p)))];
    return [h('span', { class: 'q-box' }, icon(p.k)), h('span', { class: 'q-chip mono' }, cut(label(p)))];
  }

  function place() {
    raf = 0;
    if (ghost) ghost.style.transform = `translate(calc(${px - DX}px - 100%), ${py + DY}px)`;
    if (S.q) mark();
  }

  let hold = false;   // Cmd/Ctrl+click drop: the verb's own clear() is skipped, the pipette stays armed for the next row
  function clear() {
    if (!S.q || hold) return;
    S.q = null;
    ghost?.remove(); ghost = null;
    document.body.classList.remove('q-armed', 'q-no');
  }

  /** Copy `text` as text/plain. navigator.clipboard needs a secure context; plain-http sandboxes fall back to
   *  execCommand('copy') (still inside the keydown gesture). */
  async function copy(text) {
    try { if (navigator.clipboard?.writeText) { await navigator.clipboard.writeText(text); return true; } } catch { /* fall through */ }
    const ta = h('textarea', { class: 'q-clip', readonly: true }); ta.value = text;
    const prev = document.activeElement;
    document.body.append(ta); ta.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch { ok = false; }
    ta.remove(); prev?.focus?.();
    return ok;
  }

  function grab(p) {
    clear();
    S.q = p;
    document.body.classList.add('q-armed');
    ghost = h('div', { id: 'qghost', class: `q-${p.k}`, 'aria-hidden': 'true' }, ...ghostBody(p));
    document.body.append(ghost);
    place();
    const tok = token(p);
    if (tok) copy(tok).then(ok => toast(ok ? t('q.copied', { token: tok }) : t('q.clip_failed'), ok ? '' : 'warn'));
  }

  /** The payload under the pointer, parsed now; null if none. The nearest `data-q` (on the element or around it)
   *  wins — a title cell's address never shadows its row's record; only outside any `data-q` does an address count. */
  function under() {
    if (px < 0) return null;
    const at = document.elementFromPoint(px, py);
    const qe = at?.closest('[data-q]');
    if (qe) { try { return JSON.parse(qe.dataset.q); } catch { return null; } }
    const he = at?.closest('[data-href]');
    return he ? hrefPay(he.dataset.href, he.dataset.title) : null;
  }

  /** An element that opens something (data-href, app.js) but stamps no data-q — Start cards, sidebar pins, crumbs,
   *  document chips, quick-search hits, every wiki slot and link — is grabbable by its address: record
   *  `#e=<e>&re=<e>&row=<id>`, view `#e=<e>&v=<id>`, entity `#e=<e>`, module page `#<page>`, wiki entry
   *  `#wiki=<key>` (app.js wikiPay). Anything else (the wiki index, documents, external) → null. */
  function hrefPay(href, title) {
    const a = /^#(.*)$/.exec(href || ''); if (!a) return null;
    const q = new URLSearchParams(a[1]), t = String(title || '');
    if (q.has('wiki')) return wikiPay(q.get('wiki'));
    const re = q.get('re'), row = +q.get('row'), e = q.get('e'), v = +q.get('v');
    if (re && row && ENT(re)) return { k: 'record', e: re, id: row, t };
    if (e && v && M.views?.some(x => x.id === v)) return { k: 'view', id: v, t: M.views.find(x => x.id === v).name };
    if (e && ENT(e) && [...q.keys()].length === 1) return { k: 'module', id: e, t: ENT(e).label };
    const pg = /^[a-z]+$/.test(a[1]) && zw.pages[a[1]];
    return pg ? { k: 'module', id: a[1], t: pg.title } : null;
  }

  /** Q must not fire while Philip types or a dialog/editor owns the keyboard. */
  function busy(e) {
    if (e.target.closest?.('input,textarea,select,[contenteditable="true"]')) return true;
    if (typeof openEditor !== 'undefined' && openEditor) return true;
    return !!document.querySelector('.ask-bg, .lightbox, .lab-overlay, #qs.open');
  }

  /* ── quickbar strip (C1): 8 slots bottom-right, user_prefs "quickbar" = {slots: [slot|null × 8]} ──────────
     slot = {kind: view|record|module|action|create, id, label?, icon?}; record id = "<entity>:<id>", action id = "<module>.<action>",
     create id = "<entity>" (click = new row of it, ADR 0021), link id = a module-page address "#<page>&k=v…" (click =
     go there; the page's own hashchange handling opens the target, e.g. one file on #files).
     Q + click a slot = bind (replace) · Cmd/Ctrl+right-click = clear · click = navigate / pick up the action. */
  const N = 8;
  const slots = () => { const s = M?.me?.prefs?.quickbar?.slots; return Array.from({ length: N }, (_, i) => s?.[i] || null); };
  async function saveBar(a) {
    const body = a.some(Boolean) ? { slots: a } : null;
    ((M.me ||= {}).prefs ||= {}).quickbar = body || undefined;
    paint();
    await api('/api/prefs/quickbar', { method: 'PUT', body }).catch(fail);
  }
  /** Held payload → slot, or null when it is no navigation target / named action (values, files, tokens). */
  function slotOf(p) {
    switch (p.k) {
      case 'record': return { kind: 'record', id: `${p.e}:${p.id}`, label: p.t || undefined };
      case 'view': return { kind: 'view', id: p.id, label: p.t };
      case 'module': return { kind: 'module', id: p.id, label: p.t };
      case 'action': return { kind: 'action', id: `${p.m}.${p.a}`, label: p.l, icon: p.i };
      case 'create': return { kind: 'create', id: p.e, label: p.t };
      case 'link': return linkPage(p.href) ? { kind: 'link', id: p.href, label: p.t || undefined, icon: p.i } : null;
      default: return null;
    }
  }
  /** The module page a `link` address belongs to (`#<page>` or `#<page>&…`, page registered in zw.pages), else null. */
  const linkPage = href => { const pg = typeof href === 'string' ? pageOf(href) : null; return pg && zw.pages[pg] ? pg : null; };
  /** Slot → {icon?, key?, title, go} for this viewer, or null (deleted / not visible → rendered dimmed). `key` = the
   *  door whose icon the slot shows (app.js icoEl: the header bar's image when it has one, else its glyph; `icon`
   *  only where the door has none). */
  function resolve(s) {
    if (s.kind === 'view') { const r = slotTarget(s); return r && { icon: r.icon, title: r.title, go: r.go }; }
    if (s.kind === 'record') { const r = slotTarget(s); return r && { key: r.key, title: r.title, go: r.go }; }
    if (s.kind === 'module' && !ENT(s.id) && !pageOk(s.id)) return null;   // ADR 0052: a hidden module's page slot is not a live door (entity doors follow meta.entities)
    if (s.kind === 'module' || s.kind === 'link') { const r = slotTarget(s); return r && { icon: r.icon, key: r.key, title: r.title, go: r.go }; }   // one resolver with Start and the sidebar (app.js)
    if (s.kind === 'action') {
      const [m, a] = String(s.id).split('.');
      const act = (M.actions || []).find(x => x.module === m && x.id === a && !x.hidden);
      if (!act) return null;
      const l = act.label.replace('{n}', '').trim();
      const pay = { k: 'action', a, m, e: act.entity, l, ...(act.icon ? { i: act.icon } : {}) };
      return { icon: act.icon || '⚡', title: l, pay, go: () => grab(pay) };
    }
    if (s.kind === 'create') {
      const e = ENT(s.id); if (!e) return null;
      const pay = JSON.parse(qCreate(s.id));
      return { icon: e.icon || '+', key: s.id, title: pay.t, pay, go: () => newRow(s.id) };
    }
    return null;
  }
  /** Slot → pipette payload (6b: Q over a filled slot picks its thing up, the slot keeps it); null = dimmed/empty. */
  function slotPay(s, r) {
    if (!s || !r) return null;
    if (s.kind === 'record') { const [e, id] = String(s.id).split(':'); return { k: 'record', e, id: +id, t: r.title }; }
    if (s.kind === 'view' || s.kind === 'module') return { k: s.kind, id: s.id, t: r.title };
    if (s.kind === 'action' || s.kind === 'create') return r.pay;
    if (s.kind === 'link') return { k: 'link', href: s.id, t: r.title, ...(s.icon ? { i: s.icon } : {}) };   // no tok: a slot copies nothing
    return null;
  }
  function paint() {
    if (!M || S.win) return;   // utility windows (ADR 0029) have no quickbar
    let bar = document.getElementById('qbar');
    if (!bar) {
      bar = h('div', { id: 'qbar', role: 'toolbar', 'aria-label': t('q.bar') });
      bar.addEventListener('click', e => {   // not armed (armed clicks never get here: the capture handler binds)
        const el = e.target.closest('.qslot'); const s = el && slots()[+el.dataset.slot]; const r = s && resolve(s);
        if (r) { if (s.kind !== 'create') S.start = false; r.go(); }   // create opens the new record over the page you are on
      });
      bar.addEventListener('contextmenu', e => {
        const el = e.target.closest('.qslot'); if (!el) return;
        // clearing a slot takes the mod key (Mac ⌘, else Ctrl) — plain right-click falls through to the native menu
        if (!(/Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent) ? e.metaKey : e.ctrlKey)) return;
        e.preventDefault();
        const a = slots(); const i = +el.dataset.slot; if (!a[i]) return;
        a[i] = null; saveBar(a); toast(t('q.slot_cleared', { n: i + 1 }));
      });
      document.body.append(bar);
    }
    bar.replaceChildren(...slots().map((s, i) => {
      const r = s && resolve(s); const q = slotPay(s, r);
      return h('div', { class: `qslot ${s ? (r ? 'full' : 'dim') : 'empty'}`, 'data-slot': i, 'data-q': q ? JSON.stringify(q) : null,
        title: s ? (r ? r.title : t('q.slot_gone', { label: s.label || s.id })) : t('q.slot_empty') },
        h('span', { class: 'qn' }, i + 1), s ? (r?.key ? icoEl(r.key, r.icon, 'qi') : h('span', { class: 'qi' }, r?.icon || s.icon || '·')) : null);
    }));
  }
  function bind(i, p) {
    const s = slotOf(p);
    clear();
    if (!s) { toast(t('q.not_bindable'), 'warn'); return; }
    const a = slots(); a[i] = s; saveBar(a);
    toast(t('q.slot_bound', { n: i + 1, label: s.label || s.id }));
  }

  /* ── drops (C3): legality from descriptors, matrix in the contract § Drop matrix ──────────────────────────── */
  const DROPS = new Map();   // "<payloadEntity>→<targetEntity>" → (payload, target) => Promise<void>
  /** App-side business drop (ADR 0011 amendment): checked before the generic matrix. target = {entity, id, el}. */
  function registerDrop(pe, te, fn) { DROPS.set(`${pe}→${te}`, fn); }

  const pq = el => { try { return JSON.parse(el.dataset.q); } catch { return null; } };
  /** The record a click target belongs to: a table row / card / list item / linked row of the record panel, or the open record panel. */
  function recordAt(el) {
    const r = el.closest('.r[data-q], .card[data-q], .li[data-q], .lr[data-q]'); const p = r && pq(r);
    if (p?.k === 'record') return { entity: p.e, id: +p.id, el: r };
    const d = el.closest('#detail');
    if (d && S.detail) return { entity: S.detail.entity, id: +S.detail.id, el: d };
    return null;
  }
  /** After a drop wrote into `entity #id`: refresh what shows it. */
  function refresh(entity, id, el) {
    if (entity === S.entity) load(true);
    if (S.detail && ((S.detail.entity === entity && +S.detail.id === id) || el?.closest?.('#detail'))) openDetail(S.detail.entity, S.detail.id, true);   // a linked row redraws with its panel
  }
  async function link(tg, f, p) {
    try {
      const r = await api(`/api/rel/${tg.entity}/${tg.id}`, { body: { field: f.key, target: p.id } });
      if (!r.batch) { toast(t('q.link_exists', { label: label(p), field: f.label })); return; }
      pushUndo(r.batch, t('q.linked', { label: label(p), field: f.label }));
      refresh(tg.entity, tg.id);
    } catch (e) { fail(e); }
  }
  async function putValue(tg, f, p) {
    try {
      let v = p.v;
      if (f.kind === 'multi') {   // one option onto a multi field = add it (once), never replace the set
        const cur = (await api(`/api/rows/${tg.entity}/${tg.id}`)).values?.[f.key];
        const have = Array.isArray(cur) ? cur : cur != null && cur !== '' ? [cur] : [];
        if (have.includes(p.v)) { toast(t('q.link_exists', { label: label(p), field: f.label })); return; }
        v = [...have, p.v];
      }
      const r = await api(`/api/rows/${tg.entity}/${tg.id}`, { method: 'PATCH', body: { version: null, changes: { [f.key]: v } } });
      syncNewOptions(tg.entity, f.key, v);
      pushUndo(r.batch, t('q.value_set', { field: f.label, value: label(p) }));
      refresh(tg.entity, tg.id, tg.el);
    } catch (e) { fail(e); }
  }
  /** Option set a select/multi field draws from (`options_from` or its own). */
  const optSet = (ek, f) => (f.options_from ? f.options_from.join('.') : `${ek}.${f.key}`);
  /** Held value kind → target field kind: same kind, or a single option (select / one multi chip) onto a multi field of the same option set. */
  const fits = (src, se, f, te) => f.kind === src.kind ? true : f.kind === 'multi' && src.kind === 'select' && optSet(se, src) === optSet(te, f);
  /** Run the held action on one record, through the module's own handler (same call as its row button). */
  function runOn(p, tg) {
    const act = (M.actions || []).find(x => x.module === p.m && x.id === p.a && !x.hidden);
    const fn = act && zw.modules[act.module]?.actions?.[act.id];
    if (!fn) { toast(t('q.action_gone', { label: label(p) }), 'warn'); return; }
    fn({ entity: tg.entity, ids: [tg.id], after: () => refresh(tg.entity, tg.id), anchor: tg.el, action: act });
  }
  const ILLEGAL = 'illegal';
  /** Drop resolver: the verb for (held payload × click target) — a function, ILLEGAL (✗ cursor, click does nothing),
   *  or null (no drop target: the click clears). Pure: also called on every pointer frame for the cursor. */
  function dropFor(p, target) {
    if (!target?.closest) return null;
    const slotEl = target.closest('#qbar .qslot');
    if (slotEl) {
      const i = +slotEl.dataset.slot; const s = slots()[i];
      if (p.k === 'record' && s?.kind === 'action') {   // record onto an action slot = run that action on it
        const [m, a] = String(s.id).split('.');
        const act = (M.actions || []).find(x => x.module === m && x.id === a && !x.hidden);
        if (act && act.entity === p.e) return () => { clear(); runOn({ k: 'action', m, a, l: act.label }, { entity: p.e, id: +p.id, el: slotEl }); };
      }
      return () => bind(i, p);
    }
    if (target.closest('#qbar')) return null;
    const tg = recordAt(target);
    if (!tg) return null;
    const live = tg.el.id === 'detail' ? !S.detail?.row?.deleted_at : !S.trash;
    const ent = ENT(tg.entity);
    if (p.k === 'record') {
      const reg = DROPS.get(`${p.e}→${tg.entity}`);
      if (reg) return () => { clear(); Promise.resolve(reg(p, tg)).catch(fail); };
      if (!ent || !live) return ILLEGAL;
      const rels = ent.fields.filter(f => f.kind === 'relation' && f.editable && f.rel?.target === p.e);
      const cellKey = target.closest('[data-f]')?.dataset.f;
      const f = rels.find(x => x.key === cellKey) || (rels.length === 1 ? rels[0] : null);
      if (!f || (p.e === tg.entity && +p.id === tg.id)) return ILLEGAL;
      return () => { clear(); link(tg, f, p); };
    }
    if (p.k === 'value') {
      const cell = target.closest('.c[data-f], .pv[data-f], .pvi[data-f]');
      if (!cell) return ILLEGAL;
      const f = ent?.fields.find(x => x.key === cell.dataset.f);
      const src = FLD(p.e, p.f);
      if (!f || !src || !live || !cell.classList.contains('ed') || f.computed || !fits(src, p.e, f, tg.entity)) return ILLEGAL;
      return () => { clear(); putValue(tg, f, p); };
    }
    if (p.k === 'action') {
      if (p.e !== tg.entity || !live) return ILLEGAL;
      return () => { clear(); runOn(p, tg); };
    }
    return ILLEGAL;
  }
  /** ✗ cursor while the pointer is over a target the held thing cannot drop on. */
  function mark() {
    const el = S.q && px >= 0 ? document.elementFromPoint(px, py) : null;
    document.body.classList.toggle('q-no', !!el && dropFor(S.q, el) === ILLEGAL);
  }

  document.addEventListener('pointermove', e => {
    px = e.clientX; py = e.clientY;
    if (ghost && !raf) raf = requestAnimationFrame(place);
  }, { passive: true, capture: true });

  /* ── digit keys 1–8 → quickbar slot N: whatever a click on the slot does when it stands on its own (module/view/record
     open, create = new row) runs; an action needs a target row, so it is picked up as the pipette instead.
     Empty slot: when() is false and the digit does nothing (the bare view jumps 1–9 are gone since v0.7.11). */
  const PICK = new Set(['action']);
  for (let d = 1; d <= N; d++) zw.keys.register({
    id: `qbar.slot${d}`, combo: `${d}`,
    when: e => !mq.matches && !S.win && !busy(e) && !!slots()[d - 1],
    run: e => {
      e.preventDefault();
      const s = slots()[d - 1], r = resolve(s);
      if (!r) { toast(t('q.slot_gone', { label: s.label || s.id }), 'warn'); return; }
      if (PICK.has(s.kind)) { const p = slotPay(s, r); if (p) grab(p); return; }
      clear(); if (s.kind !== 'create') S.start = false; r.go();   // same as the click handler
    },
  });

  /* Escape lets go of a text field: the focused input/textarea/select/contenteditable is blurred, so the digit keys
     1–8 above work again without a click somewhere else first (the prompt page focuses its field when it opens).
     Last in line: bubble phase on window + `defaultPrevented` = every other Escape owner (ask/editor dialogs, the
     wiki, the pipette above) has run and claimed the key first — the pipette's Escape handler runs in capture and
     preventDefaults, so the guard below skips it either way. */
  window.addEventListener('keydown', e => {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    const el = document.activeElement;
    if (el?.closest?.('input,textarea,select,[contenteditable="true"]')) el.blur();
  });

  window.addEventListener('keydown', e => {
    if (S.q && e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); clear(); return; }
    if (e.key !== 'q' && e.key !== 'Q') return;
    if (e.ctrlKey || e.metaKey || e.altKey || e.repeat || mq.matches || busy(e)) return;
    const p = under();
    if (!p) { clear(); return; }
    e.preventDefault(); e.stopPropagation();
    grab(p);
  }, true);

  document.addEventListener('click', e => {
    if (!S.q) return;
    e.preventDefault(); e.stopPropagation(); e.stopImmediatePropagation();
    const verb = dropFor(S.q, e.target);
    if (verb === ILLEGAL) return;   // ✗: the click does nothing, the pipette stays armed
    if (!verb) { clear(); return; }
    hold = e.metaKey || e.ctrlKey;   // Cmd/Ctrl held = apply and keep the pipette (repeat the drop on more rows)
    try { verb(); } finally { hold = false; }
  }, true);

  document.addEventListener('contextmenu', e => {
    if (!S.q) return;
    e.preventDefault(); e.stopPropagation();
    clear();
  }, true);

  /* Pasting drops what is held: once the token is pasted somewhere, the pipette is not wanted any more. A paste inside
     this window clears at once. A Cmd+V in another app is invisible to the page, so coming BACK to the window after
     it lost focus clears too (2026-11-27): a que carried out of the window was pasted there. Leaving alone keeps it,
     so the ghost stays visible while away. Focus moving into an own iframe also fires window blur, hence the
     hasFocus() check on the next tick — only a real app/window switch counts as away. */
  document.addEventListener('paste', () => clear(), true);
  let away = false;
  window.addEventListener('blur', () => setTimeout(() => { away = !document.hasFocus(); }));
  window.addEventListener('focus', () => { if (away) { away = false; clear(); } });

  // a mobile switch (window narrowed below the breakpoint) drops whatever is held
  mq.addEventListener?.('change', () => { if (mq.matches) clear(); });

  zw.q = { grab, clear, token, held: () => S.q, paint, dropFor };
  zw.registerDrop = registerDrop;
})();
