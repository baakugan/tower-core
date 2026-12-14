//! Chart view (view type `chart`, config `ViewConfig.chart` with `"v": 1`): the server folds the view's
//! rows into X buckets × series and the UI only draws them. The rows come through the view's own filter
//! SQL ([`Query::where_sql`]); the X range condition runs in SQL before the row cap, the bucketing and
//! the aggregation run in Rust (same rule as the footer aggregations in `query`).
//!
//! Span time: a date X axis may name an "ends at" date field (`span.end`); each row then belongs to every
//! bucket its [start, end) interval overlaps, and `y.agg = "time"` adds the overlap minutes per bucket (an
//! open end counts up to `now`). Date strings are local wall-clock without zone, so buckets are
//! wall-clock buckets.

use crate::query::{FilterNode, Query, ViewConfig, date_range_at, sql_to_json};
use crate::schema::{Entity, Field, Kind};
use anyhow::{Result, anyhow, bail};
use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Row cap of the chart query: sized for sample tables (one row per 30 s is 86 400 rows a month); a capped
/// chart keeps the newest rows, so a ranged chart loses its oldest end, never its present.
const ROW_CAP: usize = 200_000;
/// Row ids kept per cell for the drilldown.
const IDS_CAP: usize = 200;
/// Most X buckets emitted; a range of more buckets keeps only the buckets holding data.
const BUCKET_CAP: usize = 2_000;
/// Most bucket steps walked over all span rows together.
const STEP_CAP: usize = 2_000_000;
/// Series colours for values without an option colour (theme `--o-*` names); gray is kept for "no value".
const PALETTE: &[&str] = &["blue", "green", "orange", "purple", "pink", "red", "yellow", "brown"];

/// The colour of an uncoloured value: picked from its key (FNV-1a), so a value wears the same colour in every
/// chart whatever its position; the empty value is gray.
fn key_color(key: &Value) -> &'static str {
    if key.is_null() {
        return "gray";
    }
    let h = key.to_string().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    PALETTE[(h % PALETTE.len() as u64) as usize]
}
const WEEKDAYS: &[&str] = &["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

#[derive(Clone, Debug, Deserialize)]
pub struct ChartCfg {
    pub v: u32,
    #[serde(rename = "type", default = "bar")]
    pub kind: String,
    #[serde(default)]
    pub x: XAxis,
    #[serde(default)]
    pub y: YAxis,
    #[serde(default)]
    pub span: Option<Span>,
    #[serde(default)]
    pub hidden_series: Vec<Value>,
}
fn bar() -> String {
    "bar".into()
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct XAxis {
    #[serde(default)]
    pub field: Option<String>,
    /// minute | hour | day | week | month | year | hour_of_day | weekday (dates) · option · value
    #[serde(default)]
    pub by: Option<String>,
    /// all | today | yesterday | last_24h | last_7d | last_30d | this_week | this_month | this_year
    #[serde(default)]
    pub range: Option<String>,
    /// asc | desc | value_asc | value_desc
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub omit_zero: bool,
    #[serde(default)]
    pub hidden: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct YAxis {
    /// count | sum | avg | min | max | median | time
    #[serde(default = "count")]
    pub agg: String,
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub omit_zero: bool,
    #[serde(default)]
    pub cumulative: bool,
    #[serde(default)]
    pub per_day: bool,
}
fn count() -> String {
    "count".into()
}
impl Default for YAxis {
    fn default() -> Self {
        YAxis { agg: count(), field: None, group: None, omit_zero: false, cumulative: false, per_day: false }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Span {
    pub end: String,
}

impl ChartCfg {
    /// The v1 chart config of a view, else None (absent, or an imported Notion definition without `v`).
    pub fn parse(v: Option<&Value>) -> Option<ChartCfg> {
        let v = v?;
        if v.get("v").and_then(Value::as_u64) != Some(1) {
            return None;
        }
        serde_json::from_value(v.clone()).ok()
    }
}

fn is_date(k: Kind) -> bool {
    matches!(k, Kind::Date | Kind::Created | Kind::Edited)
}

/// SQL: a stored date (`YYYY-MM-DD`, `YYYY-MM-DD HH:MM[:SS]`, `…THH:MM:SS`) as a sortable 19-char
/// local timestamp; `fill` completes a date-only value (start of day / end of day).
fn norm(expr: &str, fill: &str) -> String {
    format!("substr(replace({expr}, ' ', 'T') || '{fill}', 1, 19)")
}

fn ts(d: NaiveDateTime) -> String {
    d.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Parse a stored date. A date-only value is the start of its day, or with `end` the start of the next day.
fn parse_dt(s: &str, end: bool) -> Option<NaiveDateTime> {
    let s = s.trim();
    let head = s.get(..10)?;
    let day = NaiveDate::parse_from_str(head, "%Y-%m-%d").ok()?;
    let rest = s.get(11..).unwrap_or("");
    let time = ["%H:%M:%S", "%H:%M"].iter().find_map(|f| NaiveTime::parse_from_str(rest.get(..rest.len().min(8)).unwrap_or(""), f).ok());
    Some(match time {
        Some(t) => day.and_time(t),
        None if end => (day + Duration::days(1)).and_time(NaiveTime::MIN),
        None => day.and_time(NaiveTime::MIN),
    })
}

/// Absolute bucket unit of a date `by` (`hour_of_day` folds hours, `weekday` folds days).
fn unit(by: &str) -> &str {
    match by {
        "hour_of_day" => "hour",
        "weekday" => "day",
        u => u,
    }
}

fn unit_start(d: NaiveDateTime, u: &str) -> NaiveDateTime {
    let day = d.date();
    match u {
        "minute" => day.and_hms_opt(d.hour(), d.minute(), 0).unwrap(),
        "hour" => day.and_hms_opt(d.hour(), 0, 0).unwrap(),
        "week" => (day - Duration::days(day.weekday().num_days_from_monday() as i64)).and_time(NaiveTime::MIN),
        "month" => day.with_day(1).unwrap().and_time(NaiveTime::MIN),
        "year" => NaiveDate::from_ymd_opt(day.year(), 1, 1).unwrap().and_time(NaiveTime::MIN),
        _ => day.and_time(NaiveTime::MIN),
    }
}

fn unit_next(d: NaiveDateTime, u: &str) -> NaiveDateTime {
    match u {
        "minute" => d + Duration::minutes(1),
        "hour" => d + Duration::hours(1),
        "week" => d + Duration::days(7),
        "month" => {
            let (y, m) = if d.month() == 12 { (d.year() + 1, 1) } else { (d.year(), d.month() + 1) };
            NaiveDate::from_ymd_opt(y, m, 1).unwrap().and_time(NaiveTime::MIN)
        }
        "year" => NaiveDate::from_ymd_opt(d.year() + 1, 1, 1).unwrap().and_time(NaiveTime::MIN),
        _ => d + Duration::days(1),
    }
}

/// Key + label of the bucket starting at `d` (a [`unit_start`]).
fn date_key(d: NaiveDateTime, by: &str) -> (Value, Value) {
    match by {
        "minute" => (json!(d.format("%Y-%m-%dT%H:%M").to_string()), json!(d.format("%Y-%m-%d %H:%M").to_string())),
        "hour" => (json!(d.format("%Y-%m-%dT%H").to_string()), json!(d.format("%Y-%m-%d %H:00").to_string())),
        "week" | "day" => {
            let s = d.format("%Y-%m-%d").to_string();
            (json!(s), json!(s))
        }
        "month" => {
            let s = d.format("%Y-%m").to_string();
            (json!(s), json!(s))
        }
        "year" => {
            let s = d.format("%Y").to_string();
            (json!(s), json!(s))
        }
        "hour_of_day" => (json!(d.hour()), json!(format!("{:02}", d.hour()))),
        _ => {
            let w = d.weekday().num_days_from_monday() as usize;
            (json!(w), json!(WEEKDAYS[w]))
        }
    }
}

/// [start, end) of a range at `now`; None = all.
fn range_bounds(range: &str, now: NaiveDateTime) -> Result<Option<(NaiveDateTime, NaiveDateTime)>> {
    let today = now.date();
    let day = |d: NaiveDate| d.and_time(NaiveTime::MIN);
    let tomorrow = day(today + Duration::days(1));
    let cal = |rel: &str| -> Result<(NaiveDateTime, NaiveDateTime)> {
        let (a, b) = date_range_at(rel, today)?;
        Ok((day(a), day(b + Duration::days(1))))
    };
    Ok(Some(match range {
        "all" | "" => return Ok(None),
        "last_24h" => {
            let end = unit_start(now, "hour") + Duration::hours(1);
            (end - Duration::hours(24), end)
        }
        "last_7d" => (tomorrow - Duration::days(7), tomorrow),
        "last_30d" => (tomorrow - Duration::days(30), tomorrow),
        "today" | "yesterday" | "this_week" | "this_month" | "this_year" => cal(range)?,
        _ => bail!("unknown chart range {range}"),
    }))
}

/// One X bucket or series value.
#[derive(Clone)]
struct Bucket {
    key: Value,
    label: Value,
    color: Option<String>,
    /// natural position: option position / number / text (case-folded); null keys last
    rank: (u8, f64, String),
}

/// Bucket list with lookup by key.
#[derive(Default)]
struct Buckets {
    list: Vec<Bucket>,
    at: HashMap<String, usize>,
}
impl Buckets {
    fn idx(&mut self, b: Bucket) -> usize {
        let k = b.key.to_string();
        if let Some(&i) = self.at.get(&k) {
            return i;
        }
        self.list.push(b);
        self.at.insert(k, self.list.len() - 1);
        self.list.len() - 1
    }
}

/// Options of a select/status/multi field in their position, with colour.
fn options(c: &Connection, e: &Entity, f: &Field) -> Result<Vec<(String, String)>> {
    let mut st = c.prepare_cached("SELECT name, color FROM prop_options WHERE entity = ? AND field = ? ORDER BY position, name")?;
    let r = st.query_map([e.key, f.key], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    Ok(r)
}

/// Value buckets of a non-date field: the keys one stored value contributes to.
struct ValueKeys<'a> {
    f: &'a Field,
    opts: HashMap<String, (usize, String)>,
}
impl<'a> ValueKeys<'a> {
    fn new(c: &Connection, e: &Entity, f: &'a Field) -> Result<Self> {
        let opts = if matches!(f.kind, Kind::Select | Kind::Status | Kind::Multi) {
            options(c, e, f)?.into_iter().enumerate().map(|(i, (n, col))| (n, (i, col))).collect()
        } else {
            HashMap::new()
        };
        Ok(ValueKeys { f, opts })
    }
    fn none() -> Bucket {
        Bucket { key: Value::Null, label: Value::Null, color: None, rank: (9, 0.0, String::new()) }
    }
    fn text(&self, s: &str) -> Bucket {
        if s.is_empty() {
            return Self::none();
        }
        match self.opts.get(s) {
            // an uncoloured option ("default", the colour new options start with) takes a palette colour
            Some((i, col)) => Bucket { key: json!(s), label: json!(s), color: (col != "default").then(|| col.clone()), rank: (0, *i as f64, String::new()) },
            None => Bucket { key: json!(s), label: json!(s), color: None, rank: (1, 0.0, s.to_lowercase()) },
        }
    }
    fn keys(&self, v: SqlValue) -> Vec<Bucket> {
        let j = sql_to_json(Some(self.f), v);
        let one = match self.f.kind {
            Kind::Multi => {
                let list: Vec<Bucket> = j.as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| self.text(s)).collect()).unwrap_or_default();
                return if list.is_empty() { vec![Self::none()] } else { list };
            }
            Kind::Relation => match j.as_array().and_then(|a| a.first()) {
                Some(r) => {
                    let t = r.get("t").and_then(Value::as_str).unwrap_or("").to_string();
                    Bucket { key: r.get("id").cloned().unwrap_or(Value::Null), label: json!(t), color: None, rank: (1, 0.0, t.to_lowercase()) }
                }
                None => Self::none(),
            },
            Kind::Checkbox => {
                let b = j.as_bool().unwrap_or(false);
                Bucket { key: json!(b), label: json!(if b { "✓" } else { "—" }), color: None, rank: (0, if b { 0.0 } else { 1.0 }, String::new()) }
            }
            _ => match &j {
                Value::Null => Self::none(),
                Value::Number(n) => {
                    let x = n.as_f64().unwrap_or(0.0);
                    Bucket { key: j.clone(), label: json!(n.to_string()), color: None, rank: (0, x, String::new()) }
                }
                Value::String(s) => self.text(s),
                x => self.text(&x.to_string()),
            },
        };
        vec![one]
    }
}

/// Collected cell: rows (ids) and their contributed values.
#[derive(Default, Clone)]
struct Cell {
    n: usize,
    vals: Vec<f64>,
    ids: Vec<i64>,
}

fn fold(agg: &str, vals: &[f64], n: usize) -> Option<f64> {
    match agg {
        "count" => Some(n as f64),
        "sum" | "time" => Some(vals.iter().sum()),
        "avg" => (!vals.is_empty()).then(|| vals.iter().sum::<f64>() / vals.len() as f64),
        "min" => vals.iter().cloned().reduce(f64::min),
        "max" => vals.iter().cloned().reduce(f64::max),
        "median" => {
            if vals.is_empty() {
                return None;
            }
            let mut v = vals.to_vec();
            v.sort_by(|a, b| a.total_cmp(b));
            let m = v.len() / 2;
            Some(if v.len() % 2 == 1 { v[m] } else { (v[m - 1] + v[m]) / 2.0 })
        }
        _ => None,
    }
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn num(v: &SqlValue) -> Option<f64> {
    match v {
        SqlValue::Integer(i) => Some(*i as f64),
        SqlValue::Real(r) => Some(*r),
        SqlValue::Text(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// [`chart`] at the current local time.
pub fn chart_now(c: &Connection, e: &Entity, cfg: &ViewConfig, extra: Option<FilterNode>, trash: bool) -> Result<Value> {
    chart(c, e, cfg, extra, trash, chrono::Local::now().naive_local())
}

/// Fold the rows of a view into chart buckets. `cfg` is the view config (its filter applies; its `chart`
/// must be a v1 config), `extra` an additional filter (linked views, quick search), `now` the reference
/// time of relative ranges and open spans. Answer: `{x: [{key, label, color?}], series: [{key, label,
/// color, values, ids}], by, unit, total, rows, open, truncated}` (`rows` = rows counted in a visible cell).
pub fn chart(c: &Connection, e: &Entity, cfg: &ViewConfig, extra: Option<FilterNode>, trash: bool, now: NaiveDateTime) -> Result<Value> {
    let ch = ChartCfg::parse(cfg.chart.as_ref()).ok_or_else(|| anyhow!("not a v1 chart config"))?;
    let xf = match ch.x.field.as_deref().filter(|s| !s.is_empty()) {
        Some(k) => Some(e.field(k).ok_or_else(|| anyhow!("unknown x field {k}"))?),
        None => None,
    };
    if xf.is_some_and(|f| f.kind == Kind::Image) {
        bail!("cannot chart images");
    }
    let x_date = xf.is_some_and(|f| is_date(f.kind));
    let by = match (ch.x.by.as_deref(), xf) {
        (_, None) => "all",
        (Some(b @ ("minute" | "hour" | "day" | "week" | "month" | "year" | "hour_of_day" | "weekday")), Some(_)) if x_date => b,
        (_, Some(_)) if x_date => "day",
        (_, Some(f)) if matches!(f.kind, Kind::Select | Kind::Status | Kind::Multi) => "option",
        _ => "value",
    };
    let agg = ch.y.agg.as_str();
    if !matches!(agg, "count" | "sum" | "avg" | "min" | "max" | "median" | "time") {
        bail!("unknown chart aggregation {agg}");
    }
    let yf = if matches!(agg, "count" | "time") {
        None
    } else {
        let k = ch.y.field.as_deref().ok_or_else(|| anyhow!("{agg} needs a number field"))?;
        let f = e.field(k).ok_or_else(|| anyhow!("unknown y field {k}"))?;
        if !matches!(f.kind, Kind::Number | Kind::Money | Kind::AutoId) {
            bail!("{k} is not a number field");
        }
        Some(f)
    };
    let span = match &ch.span {
        Some(s) if !s.end.is_empty() && x_date => {
            let f = e.field(&s.end).ok_or_else(|| anyhow!("unknown span end field {}", s.end))?;
            if !is_date(f.kind) {
                bail!("{} is not a date field", s.end);
            }
            Some(f)
        }
        _ => None,
    };
    if agg == "time" && span.is_none() {
        bail!("time needs a date X axis with an end field");
    }
    // series: donut and number charts have none
    let gf = match ch.y.group.as_deref().filter(|g| !g.is_empty() && !matches!(ch.kind.as_str(), "donut" | "number")) {
        Some(k) => {
            let f = e.field(k).ok_or_else(|| anyhow!("unknown group field {k}"))?;
            if f.kind == Kind::Image {
                bail!("cannot group by images");
            }
            Some(f)
        }
        None => None,
    };
    let range = if x_date { range_bounds(ch.x.range.as_deref().unwrap_or("all"), now)? } else { None };

    // ── rows ──
    let q = Query::new(e, cfg, extra)?;
    let (mut wheres, mut p) = q.where_sql(trash)?;
    let x_expr = xf.map(|f| f.expr.clone()).unwrap_or_else(|| "NULL".into());
    let end_expr = span.map(|f| f.expr.clone()).unwrap_or_else(|| "NULL".into());
    if let (Some((rs, re)), Some(f)) = (range, xf) {
        match span {
            Some(sf) => {
                wheres.push(format!("{} < ? AND COALESCE({}, ?) > ?", norm(&f.expr, "T00:00:00"), norm(&sf.expr, "T23:59:59")));
                p.extend([SqlValue::Text(ts(re)), SqlValue::Text(ts(now)), SqlValue::Text(ts(rs))]);
            }
            None => {
                let n = norm(&f.expr, "T00:00:00");
                wheres.push(format!("{n} >= ? AND {n} < ?"));
                p.extend([SqlValue::Text(ts(rs)), SqlValue::Text(ts(re))]);
            }
        }
    }
    let sql = format!(
        "SELECT t.id, {x_expr}, {}, {}, {end_expr} FROM {} t WHERE {} ORDER BY t.id DESC LIMIT {}",
        yf.map(|f| f.expr.as_str()).unwrap_or("NULL"),
        gf.map(|f| f.expr.as_str()).unwrap_or("NULL"),
        e.table,
        wheres.join(" AND "),
        ROW_CAP + 1
    );
    let mut st = c.prepare_cached(&sql)?;
    let mut rows: Vec<(i64, SqlValue, SqlValue, SqlValue, SqlValue)> = st
        .query_map(rusqlite::params_from_iter(p.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut truncated = rows.len() > ROW_CAP;
    rows.truncate(ROW_CAP);
    rows.reverse(); // ascending ids again: the drilldown ids stay sorted

    // ── buckets ──
    let mut xs = Buckets::default();
    let xvals = match xf {
        Some(f) if !x_date => Some(ValueKeys::new(c, e, f)?),
        _ => None,
    };
    let gvals = gf.map(|f| ValueKeys::new(c, e, f)).transpose()?;
    // fixed X keys: every option (omit_zero off), every bucket of a finite date range, the folded hours/days
    if let (Some(vk), false) = (&xvals, ch.x.omit_zero) {
        let mut opts: Vec<(&String, &(usize, String))> = vk.opts.iter().collect();
        opts.sort_by_key(|(_, (i, _))| *i);
        for (n, _) in opts {
            xs.idx(vk.text(n));
        }
    }
    let fixed = |xs: &mut Buckets, a: NaiveDateTime, b: NaiveDateTime| {
        let mut d = unit_start(a, by);
        let mut n = 0;
        while d < b && n < BUCKET_CAP {
            let (key, label) = date_key(d, by);
            xs.idx(Bucket { key, label, color: None, rank: (0, n as f64, String::new()) });
            d = unit_next(d, by);
            n += 1;
        }
    };
    match by {
        "hour_of_day" => (0..24).for_each(|h| {
            xs.idx(Bucket { key: json!(h), label: json!(format!("{h:02}")), color: None, rank: (0, h as f64, String::new()) });
        }),
        "weekday" => (0..7).for_each(|w| {
            xs.idx(Bucket { key: json!(w), label: json!(WEEKDAYS[w]), color: None, rank: (0, w as f64, String::new()) });
        }),
        "hour" | "day" | "week" | "month" | "year" => {
            if let Some((rs, re)) = range {
                fixed(&mut xs, rs, re);
            }
        }
        _ => {}
    }
    let hidden_x: HashSet<String> = ch.x.hidden.iter().map(Value::to_string).collect();
    let hidden_s: HashSet<String> = ch.hidden_series.iter().map(Value::to_string).collect();
    let mut ss = Buckets::default();
    let mut cells: HashMap<(usize, usize), Cell> = HashMap::new();
    // per contributing row: its Y value (number aggregates) and its time minutes, for the total
    let mut row_vals: Vec<f64> = Vec::new();
    let mut rows_in = 0usize;
    let mut time_total = 0.0;
    let mut open = false;
    let mut steps = 0usize;
    let (mut lo, mut hi): (Option<NaiveDateTime>, Option<NaiveDateTime>) = (None, None);
    for (id, xv, yv, gv, ev) in rows {
        let y = yf.map(|_| num(&yv));
        if let Some(None) = y {
            continue; // number aggregate over an empty value: the row has nothing to add
        }
        // X contributions: (bucket, minutes)
        let mut xk: Vec<(Bucket, f64)> = Vec::new();
        let mut row_open = false;
        if x_date {
            let Some(start) = (match &xv { SqlValue::Text(s) => parse_dt(s, false), _ => None }) else { continue };
            match span {
                Some(_) => {
                    let end = match &ev {
                        SqlValue::Text(s) if !s.is_empty() => parse_dt(s, true).unwrap_or(now),
                        _ => {
                            row_open = true;
                            now
                        }
                    };
                    let (a, b) = match range {
                        Some((rs, re)) => (start.max(rs), end.min(re)),
                        None => (start, end),
                    };
                    if b <= a {
                        continue;
                    }
                    lo = Some(lo.map_or(a, |l| l.min(a)));
                    hi = Some(hi.map_or(b, |h| h.max(b)));
                    let u = unit(by);
                    let mut d = unit_start(a, u);
                    while d < b {
                        let nx = unit_next(d, u);
                        let mins = (nx.min(b) - d.max(a)).num_seconds() as f64 / 60.0;
                        let (key, label) = date_key(d, by);
                        xk.push((Bucket { key, label, color: None, rank: (0, 0.0, String::new()) }, mins));
                        d = nx;
                        steps += 1;
                        if steps > STEP_CAP {
                            truncated = true;
                            break;
                        }
                    }
                }
                None => {
                    if range.is_some_and(|(rs, re)| start < rs || start >= re) {
                        continue;
                    }
                    lo = Some(lo.map_or(start, |l| l.min(start)));
                    hi = Some(hi.map_or(start, |h| h.max(start)));
                    let (key, label) = date_key(unit_start(start, unit(by)), by);
                    xk.push((Bucket { key, label, color: None, rank: (0, 0.0, String::new()) }, 0.0));
                }
            }
        } else if let Some(vk) = &xvals {
            xk.extend(vk.keys(xv).into_iter().map(|b| (b, 0.0)));
        } else {
            xk.push((Bucket { key: Value::Null, label: Value::Null, color: None, rank: (0, 0.0, String::new()) }, 0.0));
        }
        let gk = match &gvals {
            Some(vk) => vk.keys(gv),
            None => vec![Bucket { key: Value::Null, label: Value::Null, color: None, rank: (0, 0.0, String::new()) }],
        };
        let mut used = false;
        let mut row_time = 0.0;
        for (xb, mins) in &xk {
            if hidden_x.contains(&xb.key.to_string()) {
                continue;
            }
            for gb in &gk {
                if hidden_s.contains(&gb.key.to_string()) {
                    continue;
                }
                let xi = xs.idx(xb.clone());
                let si = ss.idx(gb.clone());
                let cell = cells.entry((xi, si)).or_default();
                cell.n += 1;
                if cell.ids.len() < IDS_CAP && cell.ids.last() != Some(&id) {
                    cell.ids.push(id);
                }
                cell.vals.push(match (agg, y) {
                    ("time", _) => *mins,
                    (_, Some(Some(v))) => v,
                    _ => 1.0,
                });
                used = true;
            }
            if !hidden_x.contains(&xb.key.to_string()) && gk.iter().any(|g| !hidden_s.contains(&g.key.to_string())) {
                row_time += mins;
            }
        }
        if used {
            rows_in += 1;
            time_total += row_time;
            open |= row_open;
            if let Some(Some(v)) = y {
                row_vals.push(v);
            }
        }
    }
    // a date axis over all time: every bucket between the first and the last value
    if let (true, None, Some(a), Some(b)) = (matches!(by, "hour" | "day" | "week" | "month" | "year"), range, lo, hi) {
        let mut n = 0;
        let mut d = unit_start(a, by);
        while d <= b && n <= BUCKET_CAP {
            d = unit_next(d, by);
            n += 1;
        }
        if n <= BUCKET_CAP {
            fixed(&mut xs, a, b + Duration::seconds(1));
        }
    }
    // days the values are averaged over (`per_day`, hour of day only)
    let days = if ch.y.per_day && by == "hour_of_day" {
        let d = match (range, lo, hi) {
            (Some((rs, re)), _, _) => (re - rs).num_minutes() as f64 / 1440.0,
            (None, Some(a), Some(b)) => ((b.date() - a.date()).num_days() + 1) as f64,
            _ => 1.0,
        };
        d.ceil().max(1.0)
    } else {
        1.0
    };
    if ss.list.is_empty() && gf.is_none() {
        ss.idx(Bucket { key: Value::Null, label: Value::Null, color: None, rank: (0, 0.0, String::new()) });
    }

    // ── X positions: natural sort, hidden + empty dropped, value sort ──
    let mut xi: Vec<usize> = (0..xs.list.len()).filter(|&i| !hidden_x.contains(&xs.list[i].key.to_string())).collect();
    let natural = |a: &usize, b: &usize| {
        let (ra, rb) = (&xs.list[*a].rank, &xs.list[*b].rank);
        ra.0.cmp(&rb.0).then(ra.1.total_cmp(&rb.1)).then(ra.2.cmp(&rb.2)).then_with(|| xs.list[*a].key.to_string().cmp(&xs.list[*b].key.to_string()))
    };
    if x_date && !matches!(by, "hour_of_day" | "weekday") {
        xi.sort_by(|a, b| xs.list[*a].key.as_str().cmp(&xs.list[*b].key.as_str()));
    } else {
        xi.sort_by(natural);
    }
    let si: Vec<usize> = {
        let mut v: Vec<usize> = (0..ss.list.len()).collect();
        v.sort_by(|a, b| {
            let (ra, rb) = (&ss.list[*a].rank, &ss.list[*b].rank);
            ra.0.cmp(&rb.0).then(ra.1.total_cmp(&rb.1)).then(ra.2.cmp(&rb.2))
        });
        v
    };
    let value = |x: usize, s: usize| -> f64 {
        cells.get(&(x, s)).and_then(|c| fold(agg, &c.vals, c.n)).map(|v| if matches!(agg, "count" | "sum" | "time") { v / days } else { v }).unwrap_or(0.0)
    };
    let totals: HashMap<usize, f64> = xi.iter().map(|&x| (x, si.iter().map(|&s| value(x, s)).sum())).collect();
    if ch.x.omit_zero {
        xi.retain(|x| totals[x] != 0.0);
    }
    match ch.x.sort.as_deref() {
        Some("desc") => xi.reverse(),
        Some("value_asc") => xi.sort_by(|a, b| totals[a].total_cmp(&totals[b])),
        Some("value_desc") => xi.sort_by(|a, b| totals[b].total_cmp(&totals[a])),
        _ => {}
    }
    let cumulative = ch.y.cumulative && matches!(agg, "count" | "sum" | "time") && matches!(ch.x.sort.as_deref(), None | Some("asc"));
    let mut series = Vec::new();
    for &s in &si {
        let b = &ss.list[s];
        let mut acc = 0.0;
        let values: Vec<f64> = xi
            .iter()
            .map(|&x| {
                let v = value(x, s);
                acc += v;
                round2(if cumulative { acc } else { v })
            })
            .collect();
        if ch.y.omit_zero && values.iter().all(|v| *v == 0.0) {
            continue;
        }
        let ids: Vec<Vec<i64>> = xi.iter().map(|&x| cells.get(&(x, s)).map(|c| c.ids.clone()).unwrap_or_default()).collect();
        let color = if gf.is_some() { Some(b.color.clone().unwrap_or_else(|| key_color(&b.key).to_string())) } else { None };
        let label = if gf.is_some() { b.label.clone() } else { json!(yf.map(|f| f.label).unwrap_or("")) };
        series.push(json!({"key": b.key, "label": label, "color": color, "values": values, "ids": ids}));
    }
    let x_out: Vec<Value> = xi
        .iter()
        .map(|&x| {
            let b = &xs.list[x];
            let mut o = json!({"key": b.key, "label": b.label});
            if let Some(col) = &b.color {
                o["color"] = json!(col);
            }
            o
        })
        .collect();
    let total = match agg {
        "count" => Some(rows_in as f64 / days),
        "time" => Some(time_total / days),
        "sum" => fold("sum", &row_vals, row_vals.len()).map(|v| v / days),
        a => fold(a, &row_vals, row_vals.len()),
    };
    let unit = match agg {
        "count" => "count".to_string(),
        "time" => "min".to_string(),
        _ => yf.map(|f| serde_json::to_value(f.kind).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()).unwrap_or_default(),
    };
    Ok(json!({
        "x": x_out,
        "series": series,
        "by": by,
        "unit": unit,
        "total": total.map(round2),
        "open": open,
        "truncated": truncated,
        "rows": rows_in,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{col, registry};

    /// `things` plus a status `stage`, a select `lane`, a number `hours` and a span `start_at`–`end_at`.
    fn setup() -> (Connection, Entity) {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        c.execute_batch(
            "ALTER TABLE things ADD COLUMN stage TEXT; ALTER TABLE things ADD COLUMN lane TEXT;
             ALTER TABLE things ADD COLUMN hours REAL; ALTER TABLE things ADD COLUMN start_at TEXT; ALTER TABLE things ADD COLUMN end_at TEXT;
             INSERT INTO prop_options (entity, field, name, color, position) VALUES
               ('things', 'stage', 'open', 'orange', 0), ('things', 'stage', 'doing', 'blue', 1), ('things', 'stage', 'done', 'green', 2),
               ('things', 'lane', 'gpu', 'purple', 0), ('things', 'lane', 'cpu', 'gray', 1);",
        )
        .unwrap();
        let mut e = registry().get("things").unwrap().clone();
        e.fields.push(col("stage", "Stage", Kind::Status));
        e.fields.push(col("lane", "Lane", Kind::Select));
        e.fields.push(col("hours", "Hours", Kind::Number));
        e.fields.push(col("start_at", "Start", Kind::Date));
        e.fields.push(col("end_at", "End", Kind::Date));
        (c, e)
    }

    fn add(c: &Connection, name: &str, stage: Option<&str>, lane: Option<&str>, hours: Option<f64>, start: Option<&str>, end: Option<&str>) -> i64 {
        c.execute(
            "INSERT INTO things (created_at, updated_at, name, stage, lane, hours, start_at, end_at) VALUES ('', '', ?, ?, ?, ?, ?, ?)",
            rusqlite::params![name, stage, lane, hours, start, end],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    fn now() -> NaiveDateTime {
        NaiveDateTime::parse_from_str("2026-12-09T15:30:00", "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    fn run(c: &Connection, e: &Entity, chart: Value) -> Value {
        run_x(c, e, chart, None)
    }
    fn run_x(c: &Connection, e: &Entity, chart: Value, extra: Option<FilterNode>) -> Value {
        let cfg = ViewConfig { chart: Some(chart), ..Default::default() };
        super::chart(c, e, &cfg, extra, false, now()).unwrap()
    }
    fn keys(r: &Value) -> Vec<Value> {
        r["x"].as_array().unwrap().iter().map(|x| x["key"].clone()).collect()
    }
    fn vals(r: &Value, s: usize) -> Vec<f64> {
        r["series"][s]["values"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect()
    }

    #[test]
    fn count_by_status_keeps_empty_options_unless_omitted() {
        let (c, e) = setup();
        add(&c, "a", Some("open"), None, None, None, None);
        add(&c, "b", Some("done"), None, None, None, None);
        add(&c, "c", Some("done"), None, None, None, None);
        add(&c, "d", None, None, None, None, None);
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "stage"}, "y": {"agg": "count"}}));
        assert_eq!(keys(&r), vec![json!("open"), json!("doing"), json!("done"), Value::Null]);
        assert_eq!(vals(&r, 0), vec![1.0, 0.0, 2.0, 1.0]);
        assert_eq!(r["x"][2]["color"], json!("green"));
        assert_eq!(r["total"], json!(4.0));
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "stage", "omit_zero": true}, "y": {"agg": "count"}}));
        assert_eq!(keys(&r), vec![json!("open"), json!("done"), Value::Null]);
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "stage", "sort": "value_desc", "omit_zero": true}}));
        assert_eq!(keys(&r)[0], json!("done"));
    }

    #[test]
    fn sum_by_month_over_all_time_fills_the_gaps() {
        let (c, e) = setup();
        add(&c, "a", None, None, Some(2.0), Some("2026-09-03"), None);
        add(&c, "b", None, None, Some(3.5), Some("2026-09-20T10:00:00"), None);
        add(&c, "c", None, None, Some(1.0), Some("2026-11-01"), None);
        add(&c, "skip", None, None, None, Some("2026-10-01"), None); // no value: nothing to sum
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "start_at", "by": "month"}, "y": {"agg": "sum", "field": "hours"}}));
        assert_eq!(keys(&r), vec![json!("2026-09"), json!("2026-10"), json!("2026-11")]);
        assert_eq!(vals(&r, 0), vec![5.5, 0.0, 1.0]);
        assert_eq!(r["total"], json!(6.5));
        assert_eq!(r["unit"], json!("number"));
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "start_at", "by": "month"}, "y": {"agg": "sum", "field": "hours", "cumulative": true}}));
        assert_eq!(vals(&r, 0), vec![5.5, 5.5, 6.5]);
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "start_at", "by": "month"}, "y": {"agg": "median", "field": "hours"}}));
        assert_eq!(vals(&r, 0), vec![2.75, 0.0, 1.0]);
    }

    #[test]
    fn span_time_splits_overlap_minutes_per_hour() {
        let (c, e) = setup();
        add(&c, "a", None, Some("gpu"), None, Some("2026-12-09T13:40:00"), Some("2026-12-09T15:10:00"));
        let cfg = json!({"v": 1, "x": {"field": "start_at", "by": "hour", "range": "today", "omit_zero": true}, "y": {"agg": "time"}, "span": {"end": "end_at"}});
        let r = run(&c, &e, cfg);
        assert_eq!(keys(&r), vec![json!("2026-12-09T13"), json!("2026-12-09T14"), json!("2026-12-09T15")]);
        assert_eq!(vals(&r, 0), vec![20.0, 60.0, 10.0]);
        assert_eq!(r["unit"], json!("min"));
        assert_eq!(r["total"], json!(90.0));
        assert_eq!(r["open"], json!(false));
    }

    #[test]
    fn open_span_counts_up_to_now() {
        let (c, e) = setup();
        add(&c, "running", None, None, None, Some("2026-12-09T14:45:00"), None);
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "start_at", "by": "hour", "range": "today", "omit_zero": true}, "y": {"agg": "time"}, "span": {"end": "end_at"}}));
        assert_eq!(vals(&r, 0), vec![15.0, 30.0]); // 14:45-15:00, 15:00-15:30 (now)
        assert_eq!(r["open"], json!(true));
    }

    #[test]
    fn last_24h_has_24_hour_buckets_ending_at_the_current_hour() {
        let (c, e) = setup();
        add(&c, "old", None, None, None, Some("2026-12-08T15:10:00"), Some("2026-12-08T17:00:00"));
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "start_at", "by": "hour", "range": "last_24h"}, "y": {"agg": "time"}, "span": {"end": "end_at"}}));
        let k = keys(&r);
        assert_eq!(k.len(), 24);
        assert_eq!((k[0].clone(), k[23].clone()), (json!("2026-12-08T16"), json!("2026-12-09T15")));
        assert_eq!(vals(&r, 0)[0], 60.0); // only the part inside the range counts
        assert_eq!(r["total"], json!(60.0));
        // without span, a row outside the range is not there at all
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "start_at", "by": "hour", "range": "last_24h"}}));
        assert_eq!(r["total"], json!(0.0));
    }

    #[test]
    fn minute_buckets_fold_the_samples_of_one_minute() {
        let (c, e) = setup();
        add(&c, "s1", None, None, Some(100.0), Some("2026-12-09T15:29:10"), None);
        add(&c, "s2", None, None, Some(140.0), Some("2026-12-09T15:29:40"), None);
        add(&c, "s3", None, None, Some(60.0), Some("2026-12-09T15:30:05"), None);
        // buckets only for the minutes a sample lands in: an outage compresses the line instead of dipping to 0
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "start_at", "by": "minute", "range": "last_24h"}, "y": {"agg": "avg", "field": "hours"}}));
        assert_eq!(keys(&r), vec![json!("2026-12-09T15:29"), json!("2026-12-09T15:30")]);
        assert_eq!(vals(&r, 0), vec![120.0, 60.0]);
    }

    #[test]
    fn hour_of_day_per_day_averages_over_the_range_days() {
        let (c, e) = setup();
        add(&c, "d1", None, None, None, Some("2026-12-08T09:00:00"), Some("2026-12-08T10:00:00"));
        add(&c, "d2", None, None, None, Some("2026-12-09T09:00:00"), Some("2026-12-09T09:30:00"));
        let base = json!({"v": 1, "x": {"field": "start_at", "by": "hour_of_day", "range": "all"}, "y": {"agg": "time"}, "span": {"end": "end_at"}});
        let r = run(&c, &e, base.clone());
        assert_eq!(keys(&r).len(), 24);
        assert_eq!(vals(&r, 0)[9], 90.0);
        let mut pd = base;
        pd["y"]["per_day"] = json!(true);
        let r = run(&c, &e, pd);
        assert_eq!(vals(&r, 0)[9], 45.0); // two days
        assert_eq!(r["total"], json!(45.0));
    }

    #[test]
    fn grouped_series_carry_option_colours_and_hidden_keys_drop() {
        let (c, e) = setup();
        add(&c, "a", Some("open"), Some("gpu"), None, None, None);
        add(&c, "b", Some("open"), Some("cpu"), None, None, None);
        add(&c, "c", Some("done"), Some("gpu"), None, None, None);
        add(&c, "d", Some("done"), Some("other"), None, None, None);
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "stage", "omit_zero": true}, "y": {"agg": "count", "group": "lane"}}));
        let s: Vec<(Value, Value)> = r["series"].as_array().unwrap().iter().map(|s| (s["key"].clone(), s["color"].clone())).collect();
        assert_eq!(s, vec![(json!("gpu"), json!("purple")), (json!("cpu"), json!("gray")), (json!("other"), json!(key_color(&json!("other"))))]);
        assert_eq!(key_color(&Value::Null), "gray");
        assert_eq!(vals(&r, 0), vec![1.0, 1.0]); // gpu: open, done
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "stage", "omit_zero": true, "hidden": ["done"]}, "y": {"agg": "count", "group": "lane"}, "hidden_series": ["cpu"]}));
        assert_eq!(keys(&r), vec![json!("open")]);
        let sk: Vec<Value> = r["series"].as_array().unwrap().iter().map(|s| s["key"].clone()).collect();
        assert_eq!(sk, vec![json!("gpu")]); // "other" only sits in the hidden "done" bucket
        assert_eq!(r["total"], json!(1.0)); // only "a" lands in a visible cell
        // donut and number charts ignore the group
        let r = run(&c, &e, json!({"v": 1, "type": "donut", "x": {"field": "stage", "omit_zero": true}, "y": {"agg": "count", "group": "lane"}}));
        assert_eq!(r["series"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn notion_definitions_are_not_v1() {
        assert!(ChartCfg::parse(Some(&json!({"type": "bar", "x": "Datum"}))).is_none());
        assert!(ChartCfg::parse(None).is_none());
        assert!(ChartCfg::parse(Some(&json!({"v": 1}))).is_some());
        let (c, e) = setup();
        let cfg = ViewConfig { chart: Some(json!({"type": "bar"})), ..Default::default() };
        assert!(super::chart(&c, &e, &cfg, None, false, now()).is_err());
    }

    #[test]
    fn drilldown_ids_return_exactly_the_cell_rows() {
        let (c, e) = setup();
        let a = add(&c, "a", Some("open"), None, None, None, None);
        add(&c, "b", Some("done"), None, None, None, None);
        let d = add(&c, "d", Some("open"), None, None, None, None);
        let r = run(&c, &e, json!({"v": 1, "x": {"field": "stage", "omit_zero": true}}));
        let ids = r["series"][0]["ids"][0].clone();
        assert_eq!(ids, json!([a, d]));
        // the kernel's id filter (what the drilldown table sends as `extra`) yields the same rows
        let extra: FilterNode = serde_json::from_value(json!({"field": "_ids", "cmp": "in", "value": ids})).unwrap();
        let cfg = ViewConfig::default();
        let res = crate::query::run(&c, &Query::new(&e, &cfg, Some(extra.clone())).unwrap(), false).unwrap();
        let mut got: Vec<i64> = res.rows.iter().map(|r| r.id).collect();
        got.sort();
        assert_eq!(got, vec![a, d]);
        // and a chart under that filter holds only them
        let r = run_x(&c, &e, json!({"v": 1, "x": {"field": "stage", "omit_zero": true}}), Some(extra));
        assert_eq!(r["total"], json!(2.0));
    }

    #[test]
    fn time_without_an_end_field_is_refused() {
        let (c, e) = setup();
        let cfg = ViewConfig { chart: Some(json!({"v": 1, "x": {"field": "start_at"}, "y": {"agg": "time"}})), ..Default::default() };
        assert!(super::chart(&c, &e, &cfg, None, false, now()).is_err());
    }
}
