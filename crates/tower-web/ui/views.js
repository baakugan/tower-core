/* View settings — the ⚙ panel at the right end of #top (Notion's "Ansichtseinstellungen").
   Loaded after app.js and uses its globals (h, S, M, api, pop, load, render, …). Every change edits
   S.cfg live and the view saves itself (debounced vsSave; app.js autoSave does the same for table edits). */
'use strict';
let vsPage = null;
const NCOLORS = [['default', t('color.default')], ['gray', t('color.gray')], ['brown', t('color.brown')], ['orange', t('color.orange')], ['yellow', t('color.yellow')], ['green', t('color.green')], ['blue', t('color.blue')], ['purple', t('color.purple')], ['pink', t('color.pink')], ['red', t('color.red')]];
const LAYOUTS = [['table', t('view.table'), '▦'], ['gallery', t('view.gallery'), '▣'], ['list', t('view.list'), '☰'], ['board', t('view.board'), '▥'], ['chart', t('view.chart'), '▤']];
const DATEK = new Set(['date', 'created', 'edited']);
const GROUPABLE = f => ['select', 'status', 'date', 'created', 'edited', 'checkbox', 'relation', 'text', 'number', 'money'].includes(f.kind) && !f.rel?.many;
const BOARDABLE = f => ['select', 'status'].includes(f.kind);

function viewSettings(anchor) {
  if (openPop?.dataset.kind === 'vs') { closePop(); return; }
  if (!curView()) return;
  vsPage = null;
  const p = pop(anchor, drawVS);
  p.dataset.kind = 'vs'; p.classList.add('vs');
  const r = anchor.getBoundingClientRect();
  p.style.left = Math.max(4, Math.min(r.right - p.offsetWidth, innerWidth - p.offsetWidth - 4)) + 'px';
}
const vsOpen = () => openPop?.dataset.kind === 'vs' ? openPop : null;
/** A setting changed: re-query (or just re-render for client-only settings), redraw, and persist the view
 *  (debounced) — panel changes save themselves like Notion's; before 0.6.5 they were lost on refresh unless
 *  "Ansicht speichern" was clicked. */
function vsApply(reload = true) {
  dirty = true; renderBarKeepPop();
  clearTimeout(vsApply.t); vsApply.t = setTimeout(vsSave, 400);
  const pr = reload ? load() : (S.data && render(), null);
  if (vsOpen()) drawVS(vsOpen());
  pr?.then(() => { const p = vsOpen(); if (p && !p.contains(document.activeElement)) drawVS(p); });
}
async function vsSave() {
  const v = curView(); if (!v || !dirty) return;
  const cfg = structuredClone(S.cfg), type = S.vtype;
  const ok = await api(`/api/views/${v.id}`, { method: 'PUT', body: { config: cfg, type } }).then(() => true).catch(fail);
  const now = curView();   // the 'views' SSE event may have replaced M.views meanwhile
  if (!ok || now?.id !== v.id) return;
  now.config = cfg; now.type = type;
  if (JSON.stringify(S.cfg) === JSON.stringify(cfg) && S.vtype === type) {
    dirty = false; renderBarKeepPop(); renderTabs();
    if (autoSave.msg) { toast(autoSave.msg); autoSave.msg = null; }
  }
}
function setOpt(k, v) { if (v) S.cfg[k] = v; else delete S.cfg[k]; }
const vsH = t => h('div', { class: 'h' }, t);
function vsToggle(label, on, set, reload = true) {
  return h('label', { class: 'vs-tog' }, h('span', { class: 'grow' }, label), h('input', { type: 'checkbox', class: 'check', checked: on, onchange: e => { set(e.target.checked); vsApply(reload); } }));
}
function vsSelect(opts, cur, set, reload = true) {
  return h('select', { class: 'inp vs-sel', onchange: e => { set(e.target.value); vsApply(reload); } }, opts.map(([v, l]) => h('option', { value: v, selected: String(cur) === String(v) }, l)));
}
function vsChoice(opts, cur, set, reload = true) {
  return h('div', { class: 'vs-choice' }, opts.map(([v, l]) => h('div', { class: `colrow ${cur === v ? 'on' : ''}`, 'data-v': v, onclick: () => { set(v); vsApply(reload); } }, h('span', { class: 'rad' }, cur === v ? '●' : '○'), l)));
}

function drawVS(p) {
  p.innerHTML = '';
  const page = VS_PAGES[vsPage];
  if (!page) { vsMain(p); return; }
  p.append(h('div', { class: 'vs-head' }, h('button', { class: 'btn sm vs-back', title: t('back'), onclick: () => { vsPage = null; drawVS(p); } }, '←'), h('b', {}, page[0])));
  const body = h('div', { class: 'vs-body' }); page[1](body); p.append(body);
}
function groupSummary() {
  if (S.vtype === 'board') return FLD(S.entity, S.cfg.board_by)?.label || '';
  return S.cfg.group ? FLD(S.entity, S.cfg.group.field)?.label || '' : '';
}
function vsMain(p) {
  const v = curView(); const cfg = S.cfg;
  p.append(h('div', { class: 'vs-head' }, h('b', {}, t('view.settings'))));
  p.append(h('input', { class: 'inp vs-name', value: v.name, title: t('view.name_title'), onchange: async ev => {
    const name = ev.target.value.trim(); if (!name || name === v.name) return;
    await renameView(v, name);
  } }));
  const item = (key, icon, label, val) => h('div', { class: 'vs-item', 'data-page': key, onclick: () => { vsPage = key; drawVS(p); } },
    h('span', { class: 'ic' }, icon), h('span', { class: 'grow' }, label), h('span', { class: 'muted val' }, val ?? ''), h('span', { class: 'muted' }, '›'));
  const act = (cls, icon, label, fn) => h('div', { class: `vs-item ${cls}`, onclick: fn }, h('span', { class: 'ic' }, icon), h('span', { class: 'grow' }, label));
  const nF = countFilters(cfg.filter), nC = cfg.colors?.length || 0, nM = countFilters(cfg.muted), chart = isChart(S);
  p.append(...nn([
    item('layout', VICON[S.vtype] || '▦', t('view.layout'), (LAYOUTS.find(l => l[0] === S.vtype) || [0, t('chart.name')])[1]),
    item('props', '☷', t('view.properties'), t('view.props_visible', { n: visibleCols().length })),
    item('filter', '⚲', t('filter.where'), nF ? `${nF}` : ''),
    chart ? null : item('sort', '⇅', t('sort'), cfg.sorts?.length ? `${cfg.sorts.length}` : ''),
    // a chart groups through Y axis → Group by (Layout page)
    chart ? null : item('group', '▤', t('view.group'), groupSummary()),
    chart ? null : item('sub', '▥', t('view.sub_group'), cfg.sub_group ? FLD(S.entity, cfg.sub_group.field)?.label : ''),
    chart ? null : item('color', '◐', t('view.cond_color'), nC ? t(nC > 1 ? 'view.colors_n' : 'view.colors_one', { n: nC }) : ''),
    chart ? null : item('mute', '◌', t('view.grey_out'), nM ? `${nM}` : ''),
    item('tip', '◔', t('view.tip'), tipLabel()),
    item('views', '☰', t('view.all_views'), `${viewsOf(S.entity).length}`),
    h('div', { class: 'sep' }),
    act('pin', isPinned(S.viewId) ? '★' : '☆', isPinned(S.viewId) ? t('view.unpin') : t('view.pin'), () => { closePop(); const v = curView(); if (v) togglePin(v); }),
    act('sidepin', isSidePinned({ kind: 'view', id: S.viewId }) ? '📌' : '📍', isSidePinned({ kind: 'view', id: S.viewId }) ? t('widget.side_unpin') : t('widget.side_pin'), () => { closePop(); toggleSide({ kind: 'view', id: S.viewId }); }),
    act('dup', '⧉', t('view.dup_title'), dupView),
    act('link', '🔗', t('view.copy_link'), copyViewLink),
    chart ? act('svg', '⤓', t('chart.download_svg'), () => { closePop(); chartSvgDownload(); }) : null,
    act('del danger', '🗑', t('view.delete_title'), deleteView)]));
}

/* ── pages ───────────────────────────────────────────────────────────── */
function vsLayout(b) {
  const cfg = S.cfg, ek = S.entity;
  b.append(h('div', { class: 'vs-layouts' }, LAYOUTS.map(([k, l, ic]) => h('button', { class: `btn ${S.vtype === k ? 'on' : ''}`, 'data-layout': k, onclick: () => setLayout(k) }, h('span', { class: 'big' }, ic), l))));
  if (isChart(S)) { chartSettings(b); b.append(vsH(t('layout.open_in')), vsChoice([['side', t('open.side')], ['center', t('open.center')], ['full', t('open.full')]], openMode(), v => { cfg.open_in = v; }, false)); return; }
  if (S.vtype === 'chart') b.append(h('div', { class: 'muted small' }, t('chart.notion_note')));
  if (['table', 'chart'].includes(S.vtype)) {
    const wrapped = f => !!cfg.wrap || (cfg.wrap_cols || []).includes(f.key);
    const cols = visibleCols();
    b.append(vsH(t('layout.wrap_text')), h('div', { class: 'rowf' },
      h('button', { class: 'btn sm', onclick: () => { cfg.wrap = true; delete cfg.wrap_cols; vsApply(false); } }, t('wrap.all')),
      h('button', { class: 'btn sm', onclick: () => { cfg.wrap = false; delete cfg.wrap_cols; vsApply(false); } }, t('view.none'))));
    for (const f of cols) b.append(vsToggle(f.label, wrapped(f), on => {
      // legacy `wrap: true` = every column; touching one column turns it into the per-column list
      const s = new Set(cfg.wrap ? cols.map(c => c.key) : cfg.wrap_cols || []);
      on ? s.add(f.key) : s.delete(f.key);
      cfg.wrap = false; if (s.size) cfg.wrap_cols = [...s]; else delete cfg.wrap_cols;
    }, false));
    b.append(vsH(t('layout.frozen_cols')), vsSelect([[0, t('view.none')], [1, t('layout.cols_one')], [2, t('layout.cols_n', { n: 2 })], [3, t('layout.cols_n', { n: 3 })]], cfg.frozen ?? 1, v => { cfg.frozen = +v; }, false));
  }
  if (['gallery', 'board'].includes(S.vtype)) {
    b.append(vsH(t('layout.card_preview')), vsSelect([['none', t('view.none')], ['cover', t('img.cover')], ['content', t('layout.page_content')]], previewMode(ek), v => { cfg.preview = v; }));
    b.append(vsH(t('layout.card_size')), h('div', { class: 'vs-seg' }, [['small', t('size.small')], ['medium', t('size.medium')], ['large', t('size.large')]].map(([v, l]) => h('button', { class: `btn sm ${(cfg.card_size || 'medium') === v ? 'on' : ''}`, 'data-size': v, onclick: () => { cfg.card_size = v; vsApply(false); } }, l))));
    b.append(vsToggle(t('layout.fit_image'), cfg.fit_image !== false, on => { if (on) delete S.cfg.fit_image; else S.cfg.fit_image = false; }, false));
    b.append(vsToggle(t('layout.spoil'), !!cfg.spoil, on => setOpt('spoil', on)));
  }
  if (S.vtype === 'board') b.append(vsH(t('view.group_by')), vsSelect(ENT(ek).fields.filter(BOARDABLE).map(f => [f.key, f.label]), cfg.board_by, v => { cfg.board_by = v; delete cfg.hidden_groups; delete cfg.board_order; }));
  b.append(vsH(t('layout.open_in')), vsChoice([['side', t('open.side')], ['center', t('open.center')], ['full', t('open.full')]], openMode(), v => { cfg.open_in = v; }, false));
}
function setLayout(k) {
  const cfg = S.cfg;
  S.vtype = k;
  if (k === 'board' && !cfg.board_by) cfg.board_by = ENT(S.entity).fields.find(BOARDABLE)?.key;
  // a view switched to Chart without a v1 chart (new, or an imported Notion definition) starts from a seed
  if (k === 'chart' && cfg.chart?.v !== 1) cfg.chart = chartSeed(S.entity);
  if (k !== 'table' && !cfg.cover && FLD(S.entity, 'cover')) cfg.cover = 'cover';
  vsApply();
}
function vsProps(b) { b.append(h('div', { class: 'muted small' }, t('props.hint')), colEditor(vsApply)); }
function vsFilter(b) { ensureFilterRoot(); b.append(h('div', { class: 'muted small' }, t('filter.hint')), filterEditor(S.cfg.filter, vsApply)); }
function vsSort(b) { b.append(sortEditor(vsApply)); }

/** Keys present in the loaded rows (prop 'g' = group, 's' = sub-group), option order first. */
function keysFor(g, prop) {
  const seen = new Map();
  for (const k of groupOptionKeys(g)) seen.set(gkey(k), k);
  for (const r of S.data?.rows || []) { const k = r[prop] ?? null; if (!seen.has(gkey(k))) seen.set(gkey(k), k); }
  if (!seen.has('null')) seen.set('null', null);
  return [...seen.values()];
}
/** All group keys as rows (option order first): `ck` = the hidden list's cfg key, `label` = the row's label.
 *  `orderKey` (group_order / sub_group_order / board_order): rows are drag-sortable and the list shows the
 *  view's group order — what you drag is what the view renders; a drop writes the full order. */
function groupVisList(keys, ck, label, orderKey) {
  const cfg = S.cfg; const hid = new Set((cfg[ck] || []).map(gkey));
  const all = [...keys]; for (const k of cfg[ck] || []) if (!all.some(x => gkey(x) === gkey(k))) all.push(k);
  if (orderKey) sortByOrder(all, k => gkey(k), S, orderKey);
  const box = h('div', { class: 'vs-groups' });
  box.append(h('div', { class: 'rowf' },
    h('button', { class: 'btn sm', onclick: () => { delete cfg[ck]; vsApply(false); } }, t('groups.show_all')),
    h('button', { class: 'btn sm', onclick: () => { cfg[ck] = all; vsApply(false); } }, t('groups.hide_all'))));
  if (orderKey) box.append(h('div', { class: 'muted small' }, t('groups.drag_hint')));
  let dragI = null;
  all.slice(0, 300).forEach((k, i) => {
    const row = h('label', { class: 'colrow', ...(orderKey ? { draggable: 'true' } : {}) },
      orderKey ? h('span', { class: 'grip muted' }, '⋮⋮') : null,
      h('input', { type: 'checkbox', class: 'check', checked: !hid.has(gkey(k)), onchange: e => {
        const cur = (cfg[ck] || []).filter(x => gkey(x) !== gkey(k)); if (!e.target.checked) cur.push(k);
        if (cur.length) cfg[ck] = cur; else delete cfg[ck];
        vsApply(false);
      } }), h('span', { class: 'grow' }, label(k)));
    if (orderKey) {
      labelDrag(row, () => { dragI = i; });
      row.addEventListener('dragend', () => { dragI = null; box.querySelectorAll('.dropat').forEach(x => x.classList.remove('dropat')); });
      row.addEventListener('dragover', e => { if (dragI != null && dragI !== i) { e.preventDefault(); row.classList.add('dropat'); } });
      row.addEventListener('dragleave', () => row.classList.remove('dropat'));
      row.addEventListener('drop', e => {
        e.preventDefault(); row.classList.remove('dropat');
        if (dragI == null || dragI === i) return;
        const a = all.slice(); a.splice(i, 0, ...a.splice(dragI, 1)); dragI = null;
        cfg[orderKey] = a; vsApply(false);
      });
    }
    box.append(row);
  });
  return box;
}
function dateAndDir(b, g, hiddenKey, orderKey) {
  const f = FLD(S.entity, g.field);
  if (DATEK.has(f?.kind)) b.append(vsH(t('group.date_by')), vsSelect([['day', t('date.day')], ['month', t('date.month')], ['year', t('date.year')]], ['day', 'year'].includes(g.by) ? g.by : 'month', v => { g.by = v; delete S.cfg[hiddenKey]; if (orderKey) delete S.cfg[orderKey]; S.collapsed.clear(); }));
  b.append(vsH(t('group.dir')), vsSelect([['asc', t('sort.asc')], ['desc', t('sort.desc')]], g.dir === 'desc' ? 'desc' : 'asc', v => { g.dir = v === 'desc' ? 'desc' : null; }));
}
function vsGroup(b) {
  const cfg = S.cfg, ek = S.entity;
  if (S.vtype === 'board') {
    const bf = FLD(ek, cfg.board_by);
    b.append(vsH(t('view.group_by')), vsSelect(ENT(ek).fields.filter(BOARDABLE).map(f => [f.key, f.label]), cfg.board_by, v => { cfg.board_by = v; delete cfg.hidden_groups; delete cfg.board_order; }));
    b.append(vsToggle(t('view.hide_empty'), cfg.board_hide_empty ?? false, on => { cfg.board_hide_empty = on; }, false));
    b.append(vsToggle(t('group.color_cols'), !!cfg.color_groups, on => setOpt('color_groups', on), false));
    // the board's group order is `board_order` — the same key a dragged column header writes (moveBoardCol)
    if (bf) b.append(vsH(t('group.visible')), groupVisList([null, ...OPTS(ek, bf.key).map(o => o.name)], 'hidden_groups', k => k == null ? h('span', { class: 'muted' }, t('group.none', { name: bf.label })) : chip(ek, bf.key, k), 'board_order'));
    return;
  }
  const fields = ENT(ek).fields.filter(GROUPABLE);
  b.append(vsH(t('view.group_by')), vsSelect([['', t('view.none')], ...fields.map(f => [f.key, f.label])], cfg.group?.field || '', v => {
    cfg.group = v ? { field: v, by: null, dir: null } : null;
    delete cfg.hidden_groups; delete cfg.show_empty_groups; delete cfg.group_order;
    if (!v || cfg.sub_group?.field === v) { delete cfg.sub_group; delete cfg.hidden_sub_groups; delete cfg.sub_group_order; }
    S.collapsed.clear();
  }));
  const g = cfg.group; if (!g || !FLD(ek, g.field)) return;
  dateAndDir(b, g, 'hidden_groups', 'group_order');
  if (groupOptionKeys(g).length) b.append(vsToggle(t('view.hide_empty'), !cfg.show_empty_groups, on => setOpt('show_empty_groups', !on), false));
  b.append(vsH(t('group.visible')), groupVisList(keysFor(g, 'g'), 'hidden_groups', k => groupLabel(k), 'group_order'));
}
function vsSub(b) {
  const cfg = S.cfg, ek = S.entity; const board = S.vtype === 'board';
  if (!board && !cfg.group) { b.append(h('div', { class: 'muted small' }, t('sub.need_group'))); return; }
  b.append(h('div', { class: 'muted small' }, board ? t('sub.board_hint') : t('sub.hint')));
  const main = board ? cfg.board_by : cfg.group.field;
  const fields = ENT(ek).fields.filter(GROUPABLE).filter(f => f.key !== main);
  b.append(vsH(t('view.sub_group_by')), vsSelect([['', t('view.none')], ...fields.map(f => [f.key, f.label])], cfg.sub_group?.field || '', v => {
    if (v) cfg.sub_group = { field: v, by: null, dir: null }; else delete cfg.sub_group;
    delete cfg.hidden_sub_groups; delete cfg.sub_group_order; S.collapsed.clear();
  }));
  const g = cfg.sub_group; if (!g || !FLD(ek, g.field)) return;
  dateAndDir(b, g, 'hidden_sub_groups', 'sub_group_order');
  b.append(vsH(t('sub.visible')), groupVisList(keysFor(g, 's'), 'hidden_sub_groups', k => groupLabel(k, true), 'sub_group_order'));
}
function vsColor(b) {
  const cfg = S.cfg; const rules = cfg.colors || [];
  b.append(h('div', { class: 'muted small' }, t('color.hint')));
  rules.forEach((r, i) => {
    if (!r.filter?.items) r.filter = { op: 'and', items: r.filter ? [r.filter] : [] };
    b.append(h('div', { class: `vs-rule o-${r.color} tint` },
      h('div', { class: 'rowf' }, h('b', {}, t('color.rule_n', { n: i + 1 })), h('span', { class: 'grow' }),
        h('select', { class: 'inp', title: t('ms.color'), onchange: e => { r.color = e.target.value; vsApply(); } }, NCOLORS.map(([c, l]) => h('option', { value: c, selected: r.color === c }, l))),
        i > 0 ? h('button', { class: 'btn sm', title: t('move.up'), onclick: () => { [rules[i - 1], rules[i]] = [rules[i], rules[i - 1]]; vsApply(); } }, '↑') : null,
        h('button', { class: 'btn sm', title: t('color.delete_rule'), onclick: () => { rules.splice(i, 1); if (!rules.length) delete cfg.colors; vsApply(); } }, '✕')),
      filterEditor(r.filter, vsApply)));
  });
  b.append(h('button', { class: 'btn sm', 'data-act': 'add-rule', onclick: () => {
    const f0 = ENT(S.entity).fields.find(f => f.kind !== 'image');
    (cfg.colors ||= []).push({ color: 'red', filter: { op: 'and', items: [{ field: f0.key, cmp: cmpsFor(f0)[0][0], value: null }] } });
    vsApply();
  } }, t('color.add')));
}
/** Grey out: rows matching this condition render dimmed + greyscale in every layout (e.g. paused, sold). */
function vsMute(b) {
  const cfg = S.cfg;
  if (cfg.muted && !cfg.muted.items) cfg.muted = { op: 'and', items: [cfg.muted] };
  b.append(h('div', { class: 'muted small' }, t('mute.hint')));
  if (!cfg.muted) {
    b.append(h('button', { class: 'btn sm', 'data-act': 'add-mute', onclick: () => {
      const f0 = ENT(S.entity).fields.find(f => f.kind === 'checkbox') || ENT(S.entity).fields.find(f => f.kind !== 'image');
      cfg.muted = { op: 'and', items: [{ field: f0.key, cmp: cmpsFor(f0)[0][0], value: f0.kind === 'checkbox' ? true : null }] };
      vsApply();
    } }, t('mute.add')));
    return;
  }
  // removing the last condition removes the rule (an empty group would grey nothing anyway)
  const apply = () => { if (!countFilters(cfg.muted)) delete cfg.muted; vsApply(); };
  b.append(h('div', { class: 'vs-rule muted-rule' }, filterEditor(cfg.muted, apply)),
    h('button', { class: 'btn sm', 'data-act': 'del-mute', onclick: () => { delete cfg.muted; vsApply(); } }, t('mute.remove')));
}

/** Tooltip (a view setting, right below Grey out): which property the record tooltip shows in this view
 *  (cfg.tip_field → tooltip.js `?body=`): a text field as the body, any other kind as the first row; '' = Off.
 *  Absent = the entity's tip_fields rule (its first text field is the body), shown as that field. */
const tipFields = () => ENT(S.entity).fields.filter(f => f.kind !== 'image' && !(f.kind === 'relation' && f.rel?.many));
function tipCurrent() {
  if (S.cfg.tip_field != null) return S.cfg.tip_field;
  return (ENT(S.entity).tip_fields || []).find(k => FLD(S.entity, k)?.kind === 'text') || '';
}
function tipLabel() { const k = tipCurrent(); return k ? FLD(S.entity, k)?.label || k : t('view.off'); }
function vsTip(b) {
  b.append(h('div', { class: 'muted small' }, t('view.tip_title')),
    vsChoice([['', t('view.off')], ...tipFields().map(f => [f.key, f.label])], tipCurrent(), v => { S.cfg.tip_field = v; }, false));
}
const VS_PAGES = {
  layout: [t('view.layout'), vsLayout], props: [t('view.properties'), vsProps], filter: [t('filter.where'), vsFilter], sort: [t('sort'), vsSort],
  group: [t('view.group'), vsGroup], sub: [t('view.sub_group'), vsSub], color: [t('view.cond_color'), vsColor],
  mute: [t('view.grey_out'), vsMute], tip: [t('view.tip'), vsTip],
  views: [t('view.all_views'), vsViews],
};

/** Every view of this database: drag or ↑/↓ to reorder, ✕ to delete (one undo step each). */
function vsViews(b) {
  b.append(h('div', { class: 'muted small' }, t('views.hint')));
  const vs = viewsOf(S.entity); const ids = vs.map(v => v.id);
  const move = (i, d) => { if (!sameScope(vs[i], vs[i + d])) return; const a = [...ids]; [a[i], a[i + d]] = [a[i + d], a[i]]; orderViews(a); };
  let dragI = null;
  vs.forEach((v, i) => {
    const row = h('div', { class: `colrow vrow ${v.id === S.viewId ? 'on' : ''} ${v.owner ? 'priv' : ''}`, draggable: 'true', 'data-id': v.id },
      h('span', { class: 'grip muted' }, '⋮⋮'), h('span', { class: 'muted' }, VICON[v.type] || '▦'),
      h('span', { class: 'grow vlink', title: v.note || v.name, onclick: () => { selectEntity(S.entity, v.id); } }, v.name),
      v.owner ? h('span', { class: 'muted small', title: t('view.only_mine_title') }, t('view.only_mine')) : null, scopeTag(v),
      i > 0 && sameScope(v, vs[i - 1]) ? h('button', { class: 'btn sm', title: t('move.up'), onclick: () => move(i, -1) }, '↑') : null,
      i < vs.length - 1 && sameScope(v, vs[i + 1]) ? h('button', { class: 'btn sm', title: t('move.down'), onclick: () => move(i, 1) }, '↓') : null,
      v.owner || sharedCount(S.entity) > 1 ? h('button', { class: 'btn sm danger', title: t('view.delete_title'), onclick: () => deleteView(v) }, '✕') : null);
    labelDrag(row, () => { dragI = i; });
    row.addEventListener('dragend', () => { dragI = null; b.querySelectorAll('.dropat').forEach(x => x.classList.remove('dropat')); });
    row.addEventListener('dragenter', e => { if (dragI != null) e.preventDefault(); });
    row.addEventListener('dragover', e => { if (dragI != null && dragI !== i && sameScope(vs[dragI], v)) { e.preventDefault(); row.classList.add('dropat'); } });
    row.addEventListener('dragleave', () => row.classList.remove('dropat'));
    row.addEventListener('drop', e => { e.preventDefault(); row.classList.remove('dropat'); if (dragI == null || dragI === i || !sameScope(vs[dragI], v)) return; const a = [...ids]; a.splice(i, 0, ...a.splice(dragI, 1)); dragI = null; orderViews(a); });
    b.append(row);
  });
  b.append(h('button', { class: 'btn', style: 'margin-top:8px', onclick: () => { closePop(); newView(); } }, t('views.new')));
}

/* ── view actions ────────────────────────────────────────────────────── */
/** Duplicates `target` — the ⚙ menu passes its click event (no `.id`, so it falls back to the open view,
 *  same as deleteView); the right-click dialog of any view passes that view. The open view copies what is
 *  on screen (unsaved edits included), any other view its saved config / type. */
async function dupView(target) {
  const cur = curView();
  const v = target?.id ? target : cur; if (!v) return;
  closePop();
  const a = await askView(t('view.dup_title'), t('view.duplicate_copy', { name: v.name }), !!v.owner, t('view.duplicate')); if (!a) return;
  const live = cur && v.id === cur.id;
  const r = await api('/api/views', { body: { entity: S.entity, name: a.name, private: a.private, type: live ? S.vtype : v.type, config: live ? S.cfg : v.config } }).catch(fail);
  if (!r) return; M = await api('/api/meta'); selectEntity(S.entity, r.id);
  if (r.batch) pushUndo(r.batch, t('view.duplicated')); else toast(t('view.duplicated'));
}
function viewLink() { return `${location.origin}/#e=${S.entity}&v=${S.viewId}`; }
function copyViewLink() {
  const url = viewLink();
  const manual = () => prompt(t('view.link_prompt'), url);
  if (navigator.clipboard?.writeText) navigator.clipboard.writeText(url).then(() => toast(t('view.link_copied'), '', null, false), manual);
  else manual();
}
async function deleteView(target) {
  const v = target?.id ? target : curView(); if (!v) return;
  if (!v.owner && sharedCount(S.entity) <= 1) { toast(t('view.last_cannot_delete'), 'err'); return; }
  if (!await ask(t('view.delete_confirm', { name: v.name }), t('delete'))) return;
  const r = await api(`/api/views/${v.id}`, { method: 'DELETE' }).catch(fail); if (!r) return;
  const wasCurrent = v.id === S.viewId;
  if (wasCurrent) { closePop(); localStorage.removeItem(`zw-view-${S.entity}`); }
  M.views = M.views.filter(x => x.id !== v.id);
  if (wasCurrent) selectEntity(S.entity); else { renderTabs(); const p = vsOpen(); if (p) drawVS(p); }
  pushUndo(r.batch, t('view.deleted', { name: v.name }));
}
