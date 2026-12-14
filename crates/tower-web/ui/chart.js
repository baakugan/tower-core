/* Chart layout (view type `chart`, cfg.chart with v: 1) — the server folds the rows into buckets
   (POST /api/chart, tower-core chart.rs); this file only draws them as plain SVG with theme tokens and edits
   the chart part of the view settings. Loaded after app.js and views.js and uses their globals
   (h, S, api, t, nf, eur, ENT, FLD, vsApply, vsH, vsSelect, vsToggle, rowTable, …). */
'use strict';
const SVGNS = 'http://www.w3.org/2000/svg';
const CH_TYPES = ['bar', 'hbar', 'line', 'donut', 'number'];
const CH_HEIGHT = { s: 160, m: 260, l: 360, xl: 480 };
const CH_PALETTE = ['blue', 'green', 'orange', 'purple', 'pink', 'red', 'yellow', 'brown', 'gray'];
const CH_DATE_BY = ['minute', 'hour', 'day', 'week', 'month', 'year', 'hour_of_day', 'weekday'];
const CH_RANGES = ['all', 'today', 'yesterday', 'last_24h', 'last_7d', 'last_30d', 'this_week', 'this_month', 'this_year'];
const CH_NUMK = new Set(['number', 'money', 'auto_id']);
/** A v1 chart config (an imported Notion definition has no `v` and stays a table). */
const isChart = V => V.vtype === 'chart' && V.cfg?.chart?.v === 1;

/** SVG element builder, same attribute rules as h(). */
function sv(tag, attrs = {}, ...kids) {
  const e = document.createElementNS(SVGNS, tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === 'tip') { e.__tip = v; continue; }
    if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else e.setAttribute(k, v === true ? '' : v);
  }
  for (const k of kids.flat()) if (k != null && k !== false) e.append(k.nodeType ? k : document.createTextNode(String(k)));
  return e;
}

/** The chart buckets of a view (entity, config, optional extra filter); `opt` = api() options (e.g. `swr`). */
function chartData(entity, cfg, extra = null, trash = false, opt = {}) {
  return api('/api/chart', { read: true, ...opt, body: queryBody(entity, cfg, extra, trash) });
}

function chFmt(v, unit) {
  if (v == null) return '—';
  if (unit === 'money') return eur.format(v);
  if (unit === 'min') return v >= 60 ? `${nf.format(Math.round(v))} min (${Math.floor(v / 60)} h ${String(Math.round(v % 60)).padStart(2, '0')})` : `${nf.format(v)} min`;
  return nf.format(v);
}
/** Axis tick: compact (no unit, k for thousands). */
function chTick(v, unit) {
  if (unit === 'money' && Math.abs(v) < 1e4) return eur.format(v).replace(/,00\s/, ' ');
  return Math.abs(v) >= 1e4 ? nf.format(Math.round(v / 100) / 10) + 'k' : nf.format(v);
}
/** "nice" axis maximum and step for 4-6 ticks. */
function chNice(max) {
  if (!(max > 0)) return [1, 0.25];
  const raw = max / 5, p = 10 ** Math.floor(Math.log10(raw)), m = raw / p;
  const step = (m <= 1 ? 1 : m <= 2 ? 2 : m <= 2.5 ? 2.5 : m <= 5 ? 5 : 10) * p;
  return [Math.ceil(max / step) * step, step];
}
/** Bucket label for display: full in the tooltip, short under the axis. */
function chLabel(x, c, V) {
  if (x.key == null) return t('group.none', { name: FLD(V.entity, V.cfg.chart.x?.field)?.label || '' });
  return String(x.label ?? x.key);
}
function chShort(x, c, V) {
  const l = chLabel(x, c, V);
  if (x.key == null) return l;
  switch (c.by) {
    case 'minute': return l.slice(11, 16);
    case 'hour': return l.slice(11, 13);
    case 'day': case 'week': return `${l.slice(8, 10)}.${l.slice(5, 7)}.`;
    case 'month': return `${l.slice(5, 7)}/${l.slice(2, 4)}`;
    default: return l.length > 14 ? l.slice(0, 13) + '…' : l;
  }
}
/** Series name: the group value, "No <field>" for the empty one; an ungrouped series is named by its Y field. */
function seriesLabel(s, V) {
  if (s.key == null) return V.cfg.chart.y?.group ? t('group.none', { name: FLD(V.entity, V.cfg.chart.y.group)?.label || '' }) : String(s.label ?? '');
  return String(s.label ?? s.key);
}
function yName(V) {
  const y = V.cfg.chart.y || {};
  if (!y.agg || y.agg === 'count') return t('chart.count');
  if (y.agg === 'time') return t('chart.time');
  return `${chAggName(y.agg)} · ${FLD(V.entity, y.field)?.label || ''}`;
}
const chAggName = a => ({ sum: t('agg.sum'), avg: t('chart.a_avg'), min: t('agg.min'), max: t('agg.max'), median: t('chart.a_median') }[a] || a);
/** Colour class of series i (or bucket i when colourful). */
function chColor(V, c, si, xi) {
  const st = V.cfg.chart.style || {}, grouped = !!V.cfg.chart.y?.group && c.series.length && c.series[0].color != null;
  if (grouped) return c.series[si].color;
  if (st.color === 'colorful') return c.x[xi]?.color || CH_PALETTE[xi % CH_PALETTE.length];
  if (st.color && st.color !== 'auto') return st.color;
  return 'accent';
}

let chartTimer = 0;
/** Draw V.data.chart into host (the open view passes S; a Start widget a read-only context with `small`). */
function renderChart(host, V) {
  const c = V.data.chart; const ch = V.cfg.chart; const st = ch.style || {};
  const wrap = h('div', { class: 'scroll chartv' });
  host.append(wrap);
  if (V === S) {
    clearTimeout(chartTimer);
    // an open span ends "now": the picture grows while it is shown
    if (c.open) chartTimer = setTimeout(() => { if (S.vtype === 'chart' && !S.start && document.visibilityState === 'visible') load(true); }, 60000);
  }
  const draw = () => {
    wrap.replaceChildren();
    const W = Math.max(280, (wrap.clientWidth || host.clientWidth || 800) - 24);
    const H = V.small ? CH_HEIGHT.s : CH_HEIGHT[st.height] || CH_HEIGHT.m;
    const type = CH_TYPES.includes(ch.type) ? ch.type : 'bar';
    const empty = !c.series.length || !c.x.length;
    if (type === 'number') wrap.append(chNumber(c, V, H));
    else if (empty) wrap.append(h('div', { class: 'empty-state' }, t('chart.empty')));
    else wrap.append(type === 'donut' ? chDonut(c, V, W, H, host) : chXY(c, V, W, H, type, host));
    const legend = type !== 'number' && st.legend !== false && chLegend(c, V, type);
    if (legend) wrap.append(legend);
    if (c.truncated) wrap.append(h('div', { class: 'muted small ch-note' }, t('chart.truncated')));
  };
  draw();
  // redraw on width changes (the sidebar, a side peek, the window)
  host._chRO?.disconnect();
  let w0 = wrap.clientWidth;
  host._chRO = new ResizeObserver(() => { if (!wrap.isConnected) { host._chRO.disconnect(); return; } if (Math.abs(wrap.clientWidth - w0) > 8) { w0 = wrap.clientWidth; const dr = wrap.querySelector('.ch-drill'); draw(); if (dr) wrap.append(dr); } });
  host._chRO.observe(wrap);
}

function chNumber(c, V, H) {
  return h('div', { class: 'ch-number', style: `height:${H}px` },
    h('div', { class: 'big' }, chFmt(c.total ?? 0, c.unit).replace(/ \(.*\)$/, '')),
    h('div', { class: 'muted' }, yName(V)));
}

/** Bars (vertical/horizontal) and lines over the X buckets. */
function chXY(c, V, W, H, type, host) {
  const ch = V.cfg.chart, st = ch.style || {}, horiz = type === 'hbar', line = type === 'line';
  const n = c.x.length, grid = st.grid || (line ? 'h' : 'none');
  const ser = c.series;
  // value extent: stacks for bars, points for lines
  let max = 0, min = 0;
  for (let i = 0; i < n; i++) {
    if (line) for (const s of ser) { max = Math.max(max, s.values[i]); min = Math.min(min, s.values[i]); }
    else { let p = 0, q = 0; for (const s of ser) { const v = s.values[i]; if (v >= 0) p += v; else q += v; } max = Math.max(max, p); min = Math.min(min, q); }
  }
  const [top, step] = chNice(max); const bottom = min < 0 ? -chNice(-min)[0] : 0;
  const ticks = []; for (let v = bottom; v <= top + step / 2; v += step) ticks.push(Math.round(v * 1e6) / 1e6);
  const tickW = Math.max(...ticks.map(v => chTick(v, c.unit).length)) * 7 + 10;
  const names = !!st.axis_names;
  const labW = horiz ? Math.min(180, Math.max(...c.x.map(x => chShort(x, c, V).length)) * 7 + 12) : 0;
  if (horiz) H = Math.max(H, n * 20 + 48);
  const m = { t: st.labels ? 22 : 12, r: 16, b: (horiz ? 22 : 24) + (names ? 18 : 0), l: (horiz ? labW : tickW) + (names ? 18 : 0) };
  const pw = W - m.l - m.r, ph = H - m.t - m.b;
  const band = (horiz ? ph : pw) / n;
  const vpos = v => horiz ? m.l + (v - bottom) / (top - bottom) * pw : m.t + ph - (v - bottom) / (top - bottom) * ph;
  const cpos = i => (horiz ? m.t : m.l) + band * (i + 0.5);
  const svg = sv('svg', { class: 'chart', width: W, height: H, viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': V.name || '' });
  const g = sv('g', { class: 'grid' });
  for (const v of ticks) {
    const p = vpos(v);
    if (grid === 'h' && !horiz || grid === 'v' && horiz || grid === 'both') g.append(horiz ? sv('line', { x1: p, x2: p, y1: m.t, y2: m.t + ph }) : sv('line', { x1: m.l, x2: m.l + pw, y1: p, y2: p }));
    svg.append(horiz ? sv('text', { class: 'tk', x: p, y: m.t + ph + 15, 'text-anchor': 'middle' }, chTick(v, c.unit)) : sv('text', { class: 'tk', x: m.l - 6, y: p + 4, 'text-anchor': 'end' }, chTick(v, c.unit)));
  }
  if (grid === 'v' && !horiz || grid === 'h' && horiz || grid === 'both') for (let i = 0; i < n; i++) { const p = cpos(i); g.append(horiz ? sv('line', { x1: m.l, x2: m.l + pw, y1: p, y2: p }) : sv('line', { x1: p, x2: p, y1: m.t, y2: m.t + ph })); }
  svg.prepend(g);
  // the zero line
  const z = vpos(0);
  svg.append(horiz ? sv('line', { class: 'axis', x1: z, x2: z, y1: m.t, y2: m.t + ph }) : sv('line', { class: 'axis', x1: m.l, x2: m.l + pw, y1: z, y2: z }));
  // bucket labels: as many as fit
  const every = Math.max(1, Math.ceil((horiz ? 16 : 40) / band));
  c.x.forEach((x, i) => {
    if (i % every) return;
    const p = cpos(i), lab = chShort(x, c, V);
    svg.append(horiz ? sv('text', { class: 'tk', x: m.l - 6, y: p + 4, 'text-anchor': 'end' }, lab) : sv('text', { class: 'tk', x: p, y: m.t + ph + 15, 'text-anchor': 'middle' }, lab));
  });
  if (names) {
    const xn = FLD(V.entity, ch.x?.field)?.label || '', yn = yName(V);
    const [a, b] = horiz ? [yn, xn] : [xn, yn];
    svg.append(sv('text', { class: 'an', x: m.l + pw / 2, y: H - 4, 'text-anchor': 'middle' }, a),
      sv('text', { class: 'an', x: 12, y: m.t + ph / 2, 'text-anchor': 'middle', transform: `rotate(-90 12 ${m.t + ph / 2})` }, b));
  }
  const maxAbs = Math.max(...ser.flatMap(s => s.values.map(Math.abs)), 1e-9);
  const shade = v => st.color_by_value && ser.length === 1 && st.color !== 'colorful' ? (0.3 + 0.7 * Math.abs(v) / maxAbs).toFixed(2) : null;
  const tipOf = (i, s, v) => ({ kind: 'object', head: chLabel(c.x[i], c, V), body: `${ser.length > 1 || s.color ? seriesLabel(s, V) + ': ' : ''}${chFmt(v, c.unit)}` });
  const click = (i, si) => ev => { ev.stopPropagation(); chDrill(host, V, c, i, si); };
  if (line) {
    ser.forEach((s, si) => {
      const pts = s.values.map((v, i) => [cpos(i), vpos(v)]);
      const cc = `cc-${chColor(V, c, si, 0)}`;
      const d = st.smooth ? chSmooth(pts) : pts.map((p, i) => `${i ? 'L' : 'M'}${p[0].toFixed(1)},${p[1].toFixed(1)}`).join('');
      if (st.gradient) {
        const id = `chg${++chartSeq}`;
        svg.append(sv('defs', {}, sv('linearGradient', { id, class: cc, x1: 0, x2: 0, y1: 0, y2: 1 }, sv('stop', { class: 's0', offset: '0%' }), sv('stop', { class: 's1', offset: '100%' }))),
          sv('path', { class: 'area', d: `${d}L${pts[pts.length - 1][0].toFixed(1)},${z}L${pts[0][0].toFixed(1)},${z}Z`, fill: `url(#${id})` }));
      }
      svg.append(sv('path', { class: `ln ${cc}`, d }));
      pts.forEach((p, i) => {
        svg.append(sv('circle', { class: `pt mk ${cc}`, cx: p[0], cy: p[1], r: n > 60 ? 2 : 3.5, tip: tipOf(i, s, s.values[i]), 'data-tip': '', onclick: click(i, si) }));
        if (st.labels && ser.length === 1 && i % every === 0 && s.values[i]) svg.append(sv('text', { class: 'dl', x: p[0], y: p[1] - 8, 'text-anchor': 'middle' }, chTick(s.values[i], c.unit)));
      });
    });
    return svg;
  }
  const bw = Math.min(64, band * 0.72);
  for (let i = 0; i < n; i++) {
    let p = 0, q = 0;
    ser.forEach((s, si) => {
      const v = s.values[i]; if (!v) return;
      const a = v >= 0 ? p : q, b = a + v; if (v >= 0) p = b; else q = b;
      const [v0, v1] = [vpos(a), vpos(b)];
      const r = horiz
        ? { x: Math.min(v0, v1), y: cpos(i) - bw / 2, width: Math.max(1, Math.abs(v1 - v0)), height: bw }
        : { x: cpos(i) - bw / 2, y: Math.min(v0, v1), width: bw, height: Math.max(1, Math.abs(v1 - v0)) };
      svg.append(sv('rect', { class: `mk cc-${chColor(V, c, si, i)}`, ...r, 'fill-opacity': shade(v), tip: tipOf(i, s, v), 'data-tip': '', onclick: click(i, si) }));
    });
    if (st.labels && p) {
      const lab = chTick(Math.round(p * 100) / 100, c.unit), e = vpos(p);
      svg.append(horiz ? sv('text', { class: 'dl', x: e + 4, y: cpos(i) + 4 }, lab) : sv('text', { class: 'dl', x: cpos(i), y: e - 5, 'text-anchor': 'middle' }, lab));
    }
  }
  return svg;
}
let chartSeq = 0;
/** Monotone cubic (Fritsch–Carlson) through the points as Bézier segments: smooth, but never overshoots a
 *  value (a run of zeros stays on the axis, the curve never dips below it). */
function chSmooth(p) {
  const n = p.length, f = v => v.toFixed(1);
  if (n < 3) return p.map((q, i) => `${i ? 'L' : 'M'}${f(q[0])},${f(q[1])}`).join('');
  const m = p.slice(0, -1).map((q, i) => (p[i + 1][1] - q[1]) / (p[i + 1][0] - q[0]));
  const tg = p.map((_, i) => i === 0 ? m[0] : i === n - 1 ? m[n - 2] : m[i - 1] * m[i] <= 0 ? 0 : (m[i - 1] + m[i]) / 2);
  for (let i = 0; i < n - 1; i++) {
    if (m[i] === 0) { tg[i] = tg[i + 1] = 0; continue; }
    const a = tg[i] / m[i], b = tg[i + 1] / m[i], s = a * a + b * b;
    if (s > 9) { const k = 3 / Math.sqrt(s); tg[i] = k * a * m[i]; tg[i + 1] = k * b * m[i]; }
  }
  let d = `M${f(p[0][0])},${f(p[0][1])}`;
  for (let i = 0; i < n - 1; i++) {
    const [x0, y0] = p[i], [x1, y1] = p[i + 1], hh = (x1 - x0) / 3;
    d += `C${f(x0 + hh)},${f(y0 + tg[i] * hh)} ${f(x1 - hh)},${f(y1 - tg[i + 1] * hh)} ${f(x1)},${f(y1)}`;
  }
  return d;
}

/** Donut: "What to show" = Y, "Each slice" = X; one series. */
function chDonut(c, V, W, H, host) {
  const st = V.cfg.chart.style || {}, s = c.series[0];
  const vals = s.values.map(v => Math.max(0, v)), sum = vals.reduce((a, b) => a + b, 0);
  const R = Math.min(W, H) / 2 - 8, r = R * 0.62, cx = W / 2, cy = H / 2;
  const svg = sv('svg', { class: 'chart', width: W, height: H, viewBox: `0 0 ${W} ${H}`, role: 'img' });
  const pt = (a, rad) => [cx + rad * Math.sin(a), cy - rad * Math.cos(a)];
  const maxV = Math.max(...vals, 1e-9);
  let a0 = 0;
  vals.forEach((v, i) => {
    if (!v) return;
    const a1 = a0 + (v / sum) * Math.PI * 2 - (v === sum ? 1e-4 : 0), big = a1 - a0 > Math.PI ? 1 : 0;
    const [p0, p1, p2, p3] = [pt(a0, R), pt(a1, R), pt(a1, r), pt(a0, r)];
    const col = st.color && st.color !== 'auto' && st.color !== 'colorful' ? st.color : c.x[i].color || CH_PALETTE[i % CH_PALETTE.length];
    const pct = Math.round(v / sum * 1000) / 10;
    svg.append(sv('path', {
      class: `mk cc-${col}`, d: `M${p0}A${R},${R} 0 ${big} 1 ${p1}L${p2}A${r},${r} 0 ${big} 0 ${p3}Z`,
      'fill-opacity': st.color_by_value ? (0.3 + 0.7 * v / maxV).toFixed(2) : null,
      tip: { kind: 'object', head: chLabel(c.x[i], c, V), body: `${chFmt(v, c.unit)} · ${nf.format(pct)} %` }, 'data-tip': '', onclick: ev => { ev.stopPropagation(); chDrill(host, V, c, i, 0); },
    }));
    if (st.labels && a1 - a0 > 0.3) { const m = pt((a0 + a1) / 2, (R + r) / 2); svg.append(sv('text', { class: 'dl', x: m[0], y: m[1] + 4, 'text-anchor': 'middle' }, `${nf.format(pct)} %`)); }
    a0 = a1;
  });
  if (st.center_value !== false) svg.append(sv('text', { class: 'cv', x: cx, y: cy + 6, 'text-anchor': 'middle' }, chTick(Math.round((c.total ?? sum) * 100) / 100, c.unit)));
  return svg;
}

/** Legend: series (grouped) or slices (donut). A click hides/shows one (saved in the view). */
function chLegend(c, V, type) {
  const ch = V.cfg.chart, donut = type === 'donut';
  if (!donut && !ch.y?.group) return null;
  const items = donut
    ? c.x.map((x, i) => ({ key: x.key, label: chLabel(x, c, V), col: x.color || CH_PALETTE[i % CH_PALETTE.length] }))
    : c.series.map(s => ({ key: s.key, label: seriesLabel(s, V), col: s.color }));
  const hidden = donut ? ch.x?.hidden || [] : ch.hidden_series || [];
  for (const k of hidden) if (!items.some(i => JSON.stringify(i.key) === JSON.stringify(k))) items.push({ key: k, label: k == null ? (donut ? chLabel({ key: null }, c, V) : seriesLabel({ key: null }, V)) : String(k), col: 'gray', off: true });
  const toggle = it => {
    if (V.ro) return;
    const list = donut ? (ch.x ||= {}).hidden ||= [] : ch.hidden_series ||= [];
    const at = list.findIndex(k => JSON.stringify(k) === JSON.stringify(it.key));
    if (at >= 0) list.splice(at, 1); else list.push(it.key);
    vsApply();
  };
  return h('div', { class: 'ch-legend' }, items.map(it => h('span', { class: `li ${it.off ? 'off' : ''}`, 'data-key': JSON.stringify(it.key), onclick: () => toggle(it), title: V.ro ? null : t('chart.legend_toggle') },
    h('i', { class: `sw cc-${it.col}` }), it.label)));
}

/** Drilldown: the rows behind one bar segment / point / slice, as a read-only table under the chart. */
function chDrill(host, V, c, xi, si) {
  const ids = si == null ? [...new Set(c.series.flatMap(s => s.ids[xi]))] : c.series[si].ids[xi];
  const wrap = host.querySelector('.chartv'); wrap.querySelector('.ch-drill')?.remove();
  if (!ids?.length) return;
  const ch = V.cfg.chart, e = ENT(V.entity);
  const cols = [...new Set([e.title_field, ch.x?.field, ch.span?.end, ch.y?.group, ch.y?.field].filter(k => k && FLD(V.entity, k)))];
  const s = c.series[si], head = [chLabel(c.x[xi], c, V), s && (s.color != null) ? seriesLabel(s, V) : null].filter(Boolean).join(' · ');
  const box = h('div', { class: 'rt-host' });
  const pane = h('div', { class: 'ch-drill' },
    h('div', { class: 'rowf' }, h('b', {}, head), h('span', { class: 'muted small' }, t('chart.drill_n', { n: ids.length })), h('span', { class: 'grow' }),
      h('button', { class: 'btn sm', title: t('chart.drill_close'), onclick: () => pane.remove() }, '✕')),
    box);
  wrap.append(pane);
  rowTable(box, { entity: V.entity, ids, columns: cols });
  pane.scrollIntoView({ block: 'nearest' });
}

/** Download the rendered chart as an SVG file, theme colours inlined. */
function chartSvgDownload() {
  const src = document.querySelector('#view svg.chart'); if (!src) return;
  const out = src.cloneNode(true);
  out.setAttribute('xmlns', SVGNS);
  const a = [src, ...src.querySelectorAll('*')], b = [out, ...out.querySelectorAll('*')];
  a.forEach((el, i) => {
    const cs = getComputedStyle(el), keep = [];
    for (const p of ['fill', 'fill-opacity', 'stroke', 'stroke-width', 'stroke-dasharray', 'opacity', 'stop-color', 'stop-opacity', 'font-family', 'font-size', 'font-weight']) {
      const v = cs.getPropertyValue(p); if (v) keep.push(`${p}:${v}`);
    }
    b[i].setAttribute('style', keep.join(';'));
    b[i].removeAttribute('data-tip'); b[i].removeAttribute('class');
  });
  const url = URL.createObjectURL(new Blob([new XMLSerializer().serializeToString(out)], { type: 'image/svg+xml' }));
  const name = (curView()?.name || 'chart').replace(/[\\/:*?"<>|]+/g, '_');
  const link = h('a', { href: url, download: `${name}.svg` }); document.body.append(link); link.click(); link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/* ── view settings (Layout page, chart part; Notion's order) ─────────── */
const chFields = (ek, ok) => ENT(ek).fields.filter(f => f.kind !== 'image' && ok(f));
/** A starting chart for a view switched to Chart: first date field by day, else the first select/status by option. */
function chartSeed(ek) {
  const fs = ENT(ek).fields;
  const d = fs.find(f => f.kind === 'date') || fs.find(f => DATEK.has(f.kind));
  const o = fs.find(f => ['select', 'status'].includes(f.kind));
  const x = d ? { field: d.key, by: 'day', range: 'last_30d' } : o ? { field: o.key, by: 'option' } : {};
  return { v: 1, type: 'bar', x, y: { agg: 'count' }, style: { height: 'm', grid: 'h', legend: true } };
}
function chartSettings(b) {
  const ek = S.entity, ch = S.cfg.chart, x = ch.x ||= {}, y = ch.y ||= { agg: 'count' }, st = ch.style ||= {};
  const type = ch.type || 'bar', xf = FLD(ek, x.field), xDate = DATEK.has(xf?.kind);
  b.append(vsH(t('chart.type')), h('div', { class: 'vs-seg ch-types' }, CH_TYPES.map(k => h('button', { class: `btn sm ${type === k ? 'on' : ''}`, 'data-type': k, onclick: () => { ch.type = k; vsApply(); } }, t(`chart.t_${k}`)))));
  if (type !== 'number') {
    b.append(vsH(type === 'donut' ? t('chart.each_slice') : t('chart.x_axis')));
    b.append(vsSelect([['', t('chart.none_x')], ...chFields(ek, f => !(f.kind === 'relation' && f.rel?.many)).map(f => [f.key, f.label])], x.field || '', v => {
      const f = FLD(ek, v); ch.x = v ? { field: v, by: DATEK.has(f?.kind) ? 'day' : 'option', range: DATEK.has(f?.kind) ? (x.range || 'last_30d') : undefined } : {};
      if (!DATEK.has(f?.kind)) { delete ch.span; if (y.agg === 'time') y.agg = 'count'; }
    }));
    if (xDate) {
      b.append(h('div', { class: 'muted small' }, t('chart.bucket')), vsSelect(CH_DATE_BY.map(k => [k, t(`chart.by_${k}`)]), x.by || 'day', v => { x.by = v; delete x.hidden; if (v !== 'hour_of_day') delete y.per_day; }));
      b.append(h('div', { class: 'muted small' }, t('chart.range')), vsSelect(CH_RANGES.map(k => [k, t(`chart.r_${k}`)]), x.range || 'all', v => { x.range = v; }));
      b.append(h('div', { class: 'muted small' }, t('chart.ends_at')), vsSelect([['', t('view.none')], ...chFields(ek, f => DATEK.has(f.kind) && f.key !== x.field).map(f => [f.key, f.label])], ch.span?.end || '', v => {
        if (v) ch.span = { end: v }; else { delete ch.span; if (y.agg === 'time') y.agg = 'count'; }
      }));
    }
    if (type !== 'donut') b.append(h('div', { class: 'muted small' }, t('chart.sort')), vsSelect([['asc', t('sort.asc')], ['desc', t('sort.desc')], ['value_asc', t('chart.s_value_asc')], ['value_desc', t('chart.s_value_desc')]], x.sort || 'asc', v => { if (v === 'asc') delete x.sort; else x.sort = v; }));
    b.append(vsToggle(t('chart.omit_zero'), !!x.omit_zero, on => { x.omit_zero = on; }));
    const keys = (S.data?.chart?.x || []).map(k => k.key);
    const all = [...keys]; for (const k of x.hidden || []) if (!all.some(a => JSON.stringify(a) === JSON.stringify(k))) all.push(k);
    if (all.length && all.length <= 400) {
      const hid = new Set((x.hidden || []).map(k => JSON.stringify(k)));
      const box = h('div', { class: 'vs-groups' });
      box.append(h('div', { class: 'rowf' },
        h('button', { class: 'btn sm', onclick: () => { delete x.hidden; vsApply(); } }, t('groups.show_all')),
        h('button', { class: 'btn sm', onclick: () => { x.hidden = all; vsApply(); } }, t('groups.hide_all'))));
      for (const k of all) {
        const xo = S.data?.chart?.x.find(a => JSON.stringify(a.key) === JSON.stringify(k));
        box.append(h('label', { class: 'colrow' }, h('input', { type: 'checkbox', class: 'check', checked: !hid.has(JSON.stringify(k)), onchange: e => {
          const cur = (x.hidden || []).filter(a => JSON.stringify(a) !== JSON.stringify(k)); if (!e.target.checked) cur.push(k);
          if (cur.length) x.hidden = cur; else delete x.hidden; vsApply();
        } }), h('span', { class: 'grow' }, xo ? chLabel(xo, S.data.chart, S) : k == null ? t('group.none', { name: xf?.label || '' }) : String(k))));
      }
      b.append(vsH(t('chart.visible')), box);
    }
  }
  b.append(vsH(type === 'donut' ? t('chart.what') : type === 'number' ? t('chart.what') : t('chart.y_axis')));
  const what = [['count', t('chart.count')], ...(ch.span?.end ? [['time', t('chart.time')]] : []), ...chFields(ek, f => CH_NUMK.has(f.kind)).map(f => [`f:${f.key}`, f.label])];
  const curWhat = ['count', 'time'].includes(y.agg) ? y.agg : `f:${y.field}`;
  b.append(vsSelect(what, curWhat, v => {
    if (v.startsWith('f:')) { y.field = v.slice(2); if (['count', 'time'].includes(y.agg)) y.agg = 'sum'; } else { y.agg = v; delete y.field; }
  }));
  if (!['count', 'time'].includes(y.agg)) b.append(h('div', { class: 'muted small' }, t('chart.agg')), vsSelect(['sum', 'avg', 'min', 'max', 'median'].map(a => [a, chAggName(a)]), y.agg, v => { y.agg = v; }));
  if (!['donut', 'number'].includes(type)) {
    b.append(h('div', { class: 'muted small' }, t('chart.group_by')), vsSelect([['', t('view.none')], ...ENT(ek).fields.filter(f => GROUPABLE(f) && f.key !== x.field).map(f => [f.key, f.label])], y.group || '', v => { if (v) y.group = v; else delete y.group; delete ch.hidden_series; }));
    b.append(vsToggle(t('chart.omit_zero'), !!y.omit_zero, on => { y.omit_zero = on; }));
    if (['count', 'sum', 'time'].includes(y.agg) && !x.sort) b.append(vsToggle(t('chart.cumulative'), !!y.cumulative, on => { y.cumulative = on; }));
  }
  if (x.by === 'hour_of_day' && xDate && ['count', 'sum', 'time'].includes(y.agg)) b.append(vsToggle(t('chart.per_day'), !!y.per_day, on => { y.per_day = on; }));
  if (type === 'number') return;
  b.append(vsH(t('chart.style')));
  const single = !y.group || type === 'donut';
  if (single) b.append(h('div', { class: 'muted small' }, t('chart.color')), vsSelect([['auto', t('chart.c_auto')], ['colorful', t('chart.c_colorful')], ...NCOLORS.filter(([k]) => k !== 'default')], st.color || 'auto', v => { st.color = v; }, false));
  b.append(h('div', { class: 'muted small' }, t('chart.height')), h('div', { class: 'vs-seg' }, [['s', t('size.small')], ['m', t('size.medium')], ['l', t('size.large')], ['xl', t('chart.h_xl')]].map(([k, l]) => h('button', { class: `btn sm ${(st.height || 'm') === k ? 'on' : ''}`, 'data-height': k, onclick: () => { st.height = k; vsApply(false); } }, l))));
  if (type !== 'donut') {
    b.append(h('div', { class: 'muted small' }, t('chart.grid')), vsSelect([['none', t('view.none')], ['h', t('chart.g_h')], ['v', t('chart.g_v')], ['both', t('chart.g_both')]], st.grid || (type === 'line' ? 'h' : 'none'), v => { st.grid = v; }, false));
    b.append(vsToggle(t('chart.axis_names'), !!st.axis_names, on => { st.axis_names = on; }, false));
  }
  b.append(vsToggle(t('chart.labels'), !!st.labels, on => { st.labels = on; }, false));
  if (type === 'donut' || y.group) b.append(vsToggle(t('chart.legend'), st.legend !== false, on => { st.legend = on; }, false));
  if (type === 'line') {
    b.append(vsToggle(t('chart.smooth'), !!st.smooth, on => { st.smooth = on; }, false));
    b.append(vsToggle(t('chart.gradient'), !!st.gradient, on => { st.gradient = on; }, false));
  }
  if (type === 'donut') b.append(vsToggle(t('chart.center_value'), st.center_value !== false, on => { st.center_value = on; }, false));
  if (['bar', 'hbar', 'donut'].includes(type) && single && st.color !== 'colorful') b.append(vsToggle(t('chart.color_by_value'), !!st.color_by_value, on => { st.color_by_value = on; }, false));
}
