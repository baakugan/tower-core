//! View config -> SQL. Filtering, sorting, grouping happen in SQLite; aggregations are folded in
//! Rust over the fetched values (they are needed per group too).

use crate::schema::{Entity, Field, Kind, registry};
use anyhow::{Result, anyhow, bail};
use chrono::{Datelike, Duration, Local, NaiveDate};
use rusqlite::Connection;
use rusqlite::types::Value as SqlValue;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ViewConfig {
    #[serde(default)]
    pub filter: Option<FilterNode>,
    #[serde(default)]
    pub sorts: Vec<Sort>,
    #[serde(default)]
    pub group: Option<Group>,
    #[serde(default)]
    pub columns: Vec<Column>,
    #[serde(default)]
    pub aggs: serde_json::Map<String, Value>,
    #[serde(default)]
    pub wrap: bool,
    #[serde(default)]
    pub frozen: Option<i64>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub card_size: Option<String>,
    /// board: the field whose options become columns
    #[serde(default)]
    pub board_by: Option<String>,
    #[serde(default)]
    pub chart: Option<Value>,
    // ── view settings panel (all optional; absent = behaviour before the panel existed) ──
    /// gallery/board card preview: "none" | "cover" (cover image) | "content" (page content).
    /// Absent: legacy rule (cover shown when `cover` is set or the entity has a cover field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// gallery/board: fit the preview image instead of cropping it. On by default (Philip, 2026-11-02);
    /// only an explicit `false` is stored.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub fit_image: bool,
    /// how a row opens: "side" | "center" | "full". Absent: side, gallery center (Notion defaults)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_in: Option<String>,
    /// second grouping level inside `group` (board: swimlanes)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_group: Option<Group>,
    /// group keys (or board column values) hidden in this view (applied in the UI)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_groups: Vec<Value>,
    /// sub-group keys hidden in this view (applied in the UI)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_sub_groups: Vec<Value>,
    /// table: columns whose text wraps (`wrap: true` still means every column)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wrap_cols: Vec<String>,
    /// show select/status options without rows as empty groups (default: hidden, as before)
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_empty_groups: bool,
    /// the record hover tooltip's field in this view (`/tip?body=<key>`): a text field becomes the tooltip's
    /// body, any other kind its first row; `""` = Off (no body). Absent: the entity's `tip_fields` rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_field: Option<String>,
    /// board: tint each column with its option colour
    #[serde(default, skip_serializing_if = "is_false")]
    pub color_groups: bool,
    /// board: hide empty columns. Absent: hidden only while a filter is active (legacy)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_hide_empty: Option<bool>,
    /// board: column order of this view (option values, null = "Ohne …"), set by dragging a column header.
    /// Absent/empty: the field's option order. Values not listed follow in option order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub board_order: Vec<Value>,
    /// manual group order of this view (group keys, `null` = "Ohne …"), set by dragging entries on the
    /// view settings' grouping page. Absent/empty: the query's order (option / key order). Values not
    /// listed follow in the query's order — the same rule as `board_order`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_order: Vec<Value>,
    /// manual sub-group order (sub-group keys), same rule as `group_order`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sub_group_order: Vec<Value>,
    /// conditional colour: first rule whose condition matches colours the row/card
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<ColorRule>,
    /// grey out: rows matching this condition render muted (dimmed, greyscale) in every layout
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<FilterNode>,
    /// spoilage: gallery/board cards desaturate with age (created/edited anchors ride along in the row payload)
    #[serde(default, skip_serializing_if = "is_false")]
    pub spoil: bool,
}

fn yes() -> bool {
    true
}
fn is_true(b: &bool) -> bool {
    *b
}
fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ColorRule {
    pub filter: FilterNode,
    /// Notion colour name (gray, brown, orange, yellow, green, blue, purple, pink, red)
    pub color: String,
}

const COLORS: &[&str] = &["default", "gray", "brown", "orange", "yellow", "green", "blue", "purple", "pink", "red"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Column {
    pub field: String,
    #[serde(default)]
    pub width: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sort {
    pub field: String,
    #[serde(default = "asc")]
    pub dir: String,
}
fn asc() -> String {
    "asc".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub field: String,
    /// option | month | year | day | value
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub hide_empty: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FilterNode {
    Group { op: String, items: Vec<FilterNode> },
    Cond { field: String, cmp: String, #[serde(default)] value: Value },
}

pub struct Built {
    pub sql: String,
    pub params: Vec<SqlValue>,
}

fn opt_pos(entity: &str, f: &Field) -> String {
    format!(
        "(SELECT position FROM prop_options WHERE entity = '{entity}' AND field = '{}' AND name = {})",
        f.key, f.expr
    )
}

fn date_range(rel: &str) -> Result<(NaiveDate, NaiveDate)> {
    date_range_at(rel, Local::now().date_naive())
}

/// A relative date range (`today`, `this_week`, `past_30_days`, …) as inclusive first/last day, seen from `today`.
pub fn date_range_at(rel: &str, today: NaiveDate) -> Result<(NaiveDate, NaiveDate)> {
    let wd = today.weekday().num_days_from_monday() as i64;
    let first_of = |y: i32, m: u32| NaiveDate::from_ymd_opt(y, m, 1).unwrap();
    let next_month = |d: NaiveDate| if d.month() == 12 { first_of(d.year() + 1, 1) } else { first_of(d.year(), d.month() + 1) };
    let tm = first_of(today.year(), today.month());
    Ok(match rel {
        "today" => (today, today),
        "yesterday" => (today - Duration::days(1), today - Duration::days(1)),
        "this_week" => (today - Duration::days(wd), today - Duration::days(wd) + Duration::days(6)),
        "last_week" => (today - Duration::days(wd + 7), today - Duration::days(wd + 1)),
        "next_week" => (today - Duration::days(wd) + Duration::days(7), today - Duration::days(wd) + Duration::days(13)),
        "this_month" => (tm, next_month(tm) - Duration::days(1)),
        "last_month" => {
            let lm = (tm - Duration::days(1)).with_day(1).unwrap();
            (lm, tm - Duration::days(1))
        }
        "this_year" => (first_of(today.year(), 1), NaiveDate::from_ymd_opt(today.year(), 12, 31).unwrap()),
        "last_year" => (first_of(today.year() - 1, 1), NaiveDate::from_ymd_opt(today.year() - 1, 12, 31).unwrap()),
        "past_7_days" => (today - Duration::days(7), today),
        "past_30_days" => (today - Duration::days(30), today),
        "past_year" => (today - Duration::days(365), today),
        "next_7_days" => (today, today + Duration::days(7)),
        "next_30_days" => (today, today + Duration::days(30)),
        _ => bail!("unknown relative date {rel}"),
    })
}

fn as_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Null => vec![],
        x => vec![x.clone()],
    }
}

fn to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(*b as i64),
        Value::Number(n) => n.as_i64().map(SqlValue::Integer).unwrap_or_else(|| SqlValue::Real(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => SqlValue::Text(s.clone()),
        x => SqlValue::Text(x.to_string()),
    }
}

fn placeholders(n: usize) -> String {
    vec!["?"; n.max(1)].join(",")
}

fn cond_sql(e: &Entity, field: &str, cmp: &str, value: &Value, p: &mut Vec<SqlValue>) -> Result<String> {
    if field == "_ids" {
        let ids: Vec<i64> = as_list(value).iter().filter_map(|v| v.as_i64()).collect();
        if ids.is_empty() {
            return Ok("0".into());
        }
        return Ok(format!("t.id IN ({})", ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")));
    }
    if field == "_search" {
        // Word-wise: every whitespace-separated word must occur somewhere (title, text fields, ids, page) —
        // "search title" finds the title "search-title-match"; one long substring would not.
        let s = value.as_str().unwrap_or("").to_lowercase();
        let words: Vec<&str> = s.split_whitespace().collect();
        if words.is_empty() {
            return Ok("1".into());
        }
        let mut per_word = Vec::new();
        for w in words {
            let mut pieces = vec![format!("lower({}) LIKE ?", e.title_expr("t"))];
            p.push(SqlValue::Text(format!("%{w}%")));
            for f in &e.fields {
                if matches!(f.kind, Kind::Text | Kind::Email | Kind::Phone | Kind::Url) || (f.kind == Kind::Title && f.col.is_some()) {
                    pieces.push(format!("lower({}) LIKE ?", f.expr));
                    p.push(SqlValue::Text(format!("%{w}%")));
                }
                if f.kind == Kind::AutoId {
                    pieces.push(format!("lower('{}' || {}) LIKE ?", f.prefix.unwrap_or("").to_lowercase(), f.expr));
                    p.push(SqlValue::Text(format!("%{w}%")));
                }
            }
            pieces.push("lower(t.note_md) LIKE ?".into());
            p.push(SqlValue::Text(format!("%{w}%")));
            per_word.push(format!("({})", pieces.join(" OR ")));
        }
        return Ok(format!("({})", per_word.join(" AND ")));
    }
    let f = e.field(field).ok_or_else(|| anyhow!("unknown field {field}"))?;
    let x = &f.expr;
    let empty_sql = match f.kind {
        Kind::Multi => format!("({x} IS NULL OR json_array_length({x}) = 0)"),
        Kind::Relation => format!("NOT EXISTS ({})", f.rel.as_ref().unwrap().ids_sql),
        Kind::Checkbox => format!("COALESCE({x}, 0) = 0"),
        _ => format!("({x} IS NULL OR {x} = '')"),
    };
    match cmp {
        "empty" => return Ok(empty_sql),
        "not_empty" => return Ok(format!("NOT {empty_sql}")),
        _ => {}
    }
    Ok(match f.kind {
        Kind::Title | Kind::Text | Kind::Email | Kind::Phone | Kind::Url => {
            let s = value.as_str().unwrap_or("").to_lowercase();
            match cmp {
                "contains" => { p.push(SqlValue::Text(format!("%{s}%"))); format!("lower(COALESCE({x}, '')) LIKE ?") }
                "not_contains" => { p.push(SqlValue::Text(format!("%{s}%"))); format!("lower(COALESCE({x}, '')) NOT LIKE ?") }
                "eq" => { p.push(SqlValue::Text(s)); format!("lower(COALESCE({x}, '')) = ?") }
                "neq" => { p.push(SqlValue::Text(s)); format!("lower(COALESCE({x}, '')) <> ?") }
                "starts" => { p.push(SqlValue::Text(format!("{s}%"))); format!("lower(COALESCE({x}, '')) LIKE ?") }
                _ => bail!("bad text cmp {cmp}"),
            }
        }
        Kind::Number | Kind::Money | Kind::AutoId => {
            let op = match cmp { "eq" => "=", "neq" => "<>", "gt" => ">", "gte" => ">=", "lt" => "<", "lte" => "<=", _ => bail!("bad number cmp {cmp}") };
            p.push(to_sql(value));
            format!("{x} {op} ?")
        }
        Kind::Checkbox => {
            let want = value.as_bool().unwrap_or(true);
            format!("COALESCE({x}, 0) = {}", want as i64)
        }
        Kind::Select | Kind::Status => {
            let list = as_list(value);
            match cmp {
                "is_any" | "eq" => { let n = list.len(); p.extend(list.iter().map(to_sql)); if n == 0 { "1".into() } else { format!("{x} IN ({})", placeholders(n)) } }
                "is_none" | "neq" => { let n = list.len(); p.extend(list.iter().map(to_sql)); if n == 0 { "1".into() } else { format!("({x} IS NULL OR {x} NOT IN ({}))", placeholders(n)) } }
                "group_is" | "group_is_not" => {
                    let n = list.len();
                    p.extend(list.iter().map(to_sql));
                    let inner = format!(
                        "(SELECT grp FROM prop_options WHERE entity = '{}' AND field = '{}' AND name = {x}) IN ({})",
                        e.key, f.key, placeholders(n)
                    );
                    if cmp == "group_is" { inner } else { format!("NOT COALESCE({inner}, 0)") }
                }
                _ => bail!("bad select cmp {cmp}"),
            }
        }
        Kind::Multi => {
            let list = as_list(value);
            let n = list.len();
            if n == 0 { return Ok("1".into()); }
            p.extend(list.iter().map(to_sql));
            let any = format!("EXISTS (SELECT 1 FROM json_each(COALESCE({x}, '[]')) WHERE value IN ({}))", placeholders(n));
            match cmp {
                "has_any" | "is_any" => any,
                "has_none" | "is_none" => format!("NOT {any}"),
                "has_all" => format!(
                    "(SELECT COUNT(DISTINCT value) FROM json_each(COALESCE({x}, '[]')) WHERE value IN ({})) = {n}",
                    placeholders(n)
                ),
                _ => bail!("bad multi cmp {cmp}"),
            }
        }
        Kind::Date | Kind::Created | Kind::Edited => {
            let d = format!("substr({x}, 1, 10)");
            if cmp == "relative" {
                let (a, b) = date_range(value.as_str().unwrap_or(""))?;
                p.push(SqlValue::Text(a.to_string()));
                p.push(SqlValue::Text(b.to_string()));
                return Ok(format!("{d} BETWEEN ? AND ?"));
            }
            let op = match cmp { "on" | "eq" => "=", "before" => "<", "after" => ">", "on_or_before" => "<=", "on_or_after" => ">=", _ => bail!("bad date cmp {cmp}") };
            p.push(to_sql(value));
            format!("{d} {op} ?")
        }
        Kind::Relation => {
            let ids_sql = &f.rel.as_ref().unwrap().ids_sql;
            match cmp {
                "rel_has" | "rel_has_none" => {
                    let list = as_list(value);
                    if list.is_empty() { return Ok("1".into()); }
                    let ors: Vec<String> = list.iter().map(|v| { p.push(to_sql(v)); format!("? IN ({ids_sql})") }).collect();
                    let s = format!("({})", ors.join(" OR "));
                    if cmp == "rel_has" { s } else { format!("NOT {s}") }
                }
                "contains" => {
                    p.push(SqlValue::Text(format!("%{}%", value.as_str().unwrap_or("").to_lowercase())));
                    format!("EXISTS (SELECT 1 FROM json_each(COALESCE({x}, '[]')) WHERE lower(json_extract(value, '$.t')) LIKE ?)")
                }
                _ => bail!("bad relation cmp {cmp}"),
            }
        }
        Kind::Image => bail!("cannot filter on images"),
    })
}

fn node_sql(e: &Entity, n: &FilterNode, p: &mut Vec<SqlValue>, depth: usize) -> Result<String> {
    match n {
        FilterNode::Cond { field, cmp, value } => cond_sql(e, field, cmp, value, p),
        FilterNode::Group { op, items } => {
            if depth > 3 {
                bail!("filter nested too deep");
            }
            if items.is_empty() {
                return Ok("1".into());
            }
            let j = if op.eq_ignore_ascii_case("or") { " OR " } else { " AND " };
            let pieces: Result<Vec<String>> = items.iter().map(|i| node_sql(e, i, p, depth + 1)).collect();
            Ok(format!("({})", pieces?.join(j)))
        }
    }
}

/// True when the filter tree holds at least one condition (an empty group would match every row).
fn has_cond(n: &FilterNode) -> bool {
    match n {
        FilterNode::Cond { .. } => true,
        FilterNode::Group { items, .. } => items.iter().any(has_cond),
    }
}

fn sort_key(e: &Entity, f: &Field) -> String {
    match f.kind {
        Kind::Select | Kind::Status => opt_pos(e.key, f),
        Kind::Title => format!("lower({})", f.expr),
        Kind::Relation => format!("lower(json_extract({}, '$[0].t'))", f.expr),
        _ => f.expr.clone(),
    }
}

/// Group key expression (single-valued) for a field.
fn group_key(f: &Field, by: &str) -> String {
    match (f.kind, by) {
        (Kind::Date | Kind::Created | Kind::Edited, "year") => format!("substr({}, 1, 4)", f.expr),
        (Kind::Date | Kind::Created | Kind::Edited, "day") => format!("substr({}, 1, 10)", f.expr),
        (Kind::Date | Kind::Created | Kind::Edited, _) => format!("substr({}, 1, 7)", f.expr),
        (Kind::Relation, _) => format!("json_extract({}, '$[0].id')", f.expr),
        (Kind::Checkbox, _) => format!("COALESCE({}, 0)", f.expr),
        _ => f.expr.clone(),
    }
}

pub struct Query<'a> {
    pub entity: &'a Entity,
    pub cfg: &'a ViewConfig,
    /// extra filter ANDed on top (linked views, quick search)
    pub extra: Option<FilterNode>,
    pub fields: Vec<&'a Field>,
}

impl<'a> Query<'a> {
    pub fn new(entity: &'a Entity, cfg: &'a ViewConfig, extra: Option<FilterNode>) -> Result<Self> {
        let mut fields: Vec<&Field> = Vec::new();
        let want: Vec<&str> = if cfg.columns.is_empty() {
            entity.fields.iter().filter(|f| f.kind != Kind::Image).take(8).map(|f| f.key).collect()
        } else {
            cfg.columns.iter().map(|c| c.field.as_str()).collect()
        };
        for k in want {
            if let Some(f) = entity.field(k) {
                if !fields.iter().any(|x| x.key == f.key) {
                    fields.push(f);
                }
            }
        }
        // fields needed for thumbnails / board / group even when hidden
        let thumb = entity.field("cover").map(|f| f.key);
        for k in [thumb, cfg.cover.as_deref(), cfg.board_by.as_deref(), cfg.group.as_ref().map(|g| g.field.as_str()), cfg.sub_group.as_ref().map(|g| g.field.as_str())]
            .into_iter()
            .flatten()
        {
            if let Some(f) = entity.field(k) {
                if !fields.iter().any(|x| x.key == f.key) {
                    fields.push(f);
                }
            }
        }
        Ok(Query { entity, cfg, extra, fields })
    }

    /// The WHERE conditions of this query (trash state, the view's filter, the extra filter) and their
    /// parameters — the one filter implementation shared by [`Query::build`] and the chart fold.
    pub fn where_sql(&self, trash: bool) -> Result<(Vec<String>, Vec<SqlValue>)> {
        let e = self.entity;
        let mut p = Vec::new();
        let mut wheres = vec![if trash { "t.deleted_at IS NOT NULL".to_string() } else { "t.deleted_at IS NULL".to_string() }];
        if let Some(f) = &self.cfg.filter {
            wheres.push(node_sql(e, f, &mut p, 0)?);
        }
        if let Some(f) = &self.extra {
            wheres.push(node_sql(e, f, &mut p, 0)?);
        }
        Ok((wheres, p))
    }

    pub fn build(&self, trash: bool) -> Result<Built> {
        let e = self.entity;
        let (wheres, p) = self.where_sql(trash)?;
        let mut sel = vec!["t.id".to_string(), "t.version".to_string(), format!("{} AS _title", e.title_expr("t"))];
        for f in &self.fields {
            sel.push(f.expr.clone());
        }
        let mut order_by = Vec::new();
        // fixed extra columns after the fields: _gkey, _skey, _color, _content, _muted (always present
        // so `run` can read them by position; NULL when unused)
        for g in [&self.cfg.group, &self.cfg.sub_group] {
            if let Some(g) = g {
                let f = e.field(&g.field).ok_or_else(|| anyhow!("unknown group field {}", g.field))?;
                let by = g.by.as_deref().unwrap_or("option");
                let dir = if g.dir.as_deref() == Some("desc") { "DESC" } else { "ASC" };
                sel.push(group_key(f, by));
                let k = if matches!(f.kind, Kind::Select | Kind::Status) { opt_pos(e.key, f) } else { group_key(f, by) };
                order_by.push(format!("({k}) IS NULL, ({k}) {dir}"));
            } else {
                sel.push("NULL".into());
            }
        }
        // conditional colour: first matching rule wins. Incomplete rules (still being edited)
        // are skipped instead of failing the whole query. Params of the SELECT list come
        // before the WHERE params in the SQL text, so they are collected separately.
        let mut sel_p = Vec::new();
        let mut whens = Vec::new();
        for r in &self.cfg.colors {
            if !COLORS.contains(&r.color.as_str()) {
                continue;
            }
            let mut rp = Vec::new();
            if let Ok(s) = node_sql(e, &r.filter, &mut rp, 0) {
                whens.push(format!("WHEN {s} THEN '{}'", r.color));
                sel_p.extend(rp);
            }
        }
        sel.push(if whens.is_empty() { "NULL".into() } else { format!("CASE {} END", whens.join(" ")) });
        sel.push(if self.cfg.preview.as_deref() == Some("content") { "substr(t.note_md, 1, 600)".into() } else { "NULL".into() });
        // grey-out condition: rows matching it render muted. Empty or incomplete (still being edited) = none.
        let mut muted = "0".to_string();
        if let Some(n) = self.cfg.muted.as_ref().filter(|n| has_cond(n)) {
            let mut rp = Vec::new();
            if let Ok(s) = node_sql(e, n, &mut rp, 0) {
                muted = format!("CASE WHEN {s} THEN 1 ELSE 0 END");
                sel_p.extend(rp);
            }
        }
        sel.push(muted);
        // spoilage anchors at the END of the select list: col/x/m positions (5/6/7+nf) never move
        if self.cfg.spoil {
            sel.push("t.created_at".into());
            sel.push("t.updated_at".into());
        }
        sel_p.extend(p);
        let p = sel_p;
        for s in &self.cfg.sorts {
            if let Some(f) = e.field(&s.field) {
                let k = sort_key(e, f);
                let dir = if s.dir == "desc" { "DESC" } else { "ASC" };
                order_by.push(format!("({k}) IS NULL, ({k}) {dir}"));
            }
        }
        order_by.push("t.id DESC".into());
        let sql = format!(
            "SELECT {} FROM {} t WHERE {} ORDER BY {} LIMIT 20000",
            sel.join(", "),
            e.table,
            wheres.join(" AND "),
            order_by.join(", ")
        );
        Ok(Built { sql, params: p })
    }
}

pub fn sql_to_json(f: Option<&Field>, v: SqlValue) -> Value {
    match v {
        SqlValue::Null => match f.map(|f| f.kind) {
            Some(Kind::Multi | Kind::Relation) => json!([]),
            Some(Kind::Checkbox) => json!(false),
            _ => Value::Null,
        },
        SqlValue::Integer(i) => match f.map(|f| f.kind) {
            Some(Kind::Checkbox) => json!(i != 0),
            _ => json!(i),
        },
        SqlValue::Real(r) => json!(r),
        SqlValue::Text(s) => {
            if f.is_some_and(|f| f.json) {
                serde_json::from_str(&s).unwrap_or(Value::String(s))
            } else {
                Value::String(s)
            }
        }
        SqlValue::Blob(_) => Value::Null,
    }
}

#[derive(Serialize)]
pub struct RowOut {
    pub id: i64,
    pub v: i64,
    pub t: String,
    pub c: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub g: Option<Value>,
    /// sub-group key
    #[serde(skip_serializing_if = "Option::is_none")]
    pub s: Option<Value>,
    /// conditional colour of the first matching rule
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<String>,
    /// page content snippet (preview = "content")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<String>,
    /// greyed out: the row matches the view's `muted` condition
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub m: bool,
    /// created_at / updated_at anchors — present only when the view enables `spoil`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ed: Option<String>,
}

#[derive(Serialize)]
pub struct GroupOut {
    pub key: Value,
    pub count: usize,
    pub aggs: serde_json::Map<String, Value>,
    /// sub-groups (only with `sub_group`), consecutive slices of this group's rows
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subs: Vec<GroupOut>,
}

#[derive(Serialize)]
pub struct Result_ {
    pub fields: Vec<&'static str>,
    pub rows: Vec<RowOut>,
    pub groups: Vec<GroupOut>,
    pub aggs: serde_json::Map<String, Value>,
    pub ms: f64,
}

fn fold(kind: Kind, agg: &str, vals: &[&Value]) -> Value {
    let n = vals.len();
    let is_empty = |v: &Value| match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Bool(b) => !b,
        _ => false,
    };
    let empties = vals.iter().filter(|v| is_empty(v)).count();
    let nums: Vec<f64> = vals.iter().filter_map(|v| v.as_f64()).collect();
    match agg {
        "count" => json!(n),
        "count_empty" => json!(empties),
        "count_not_empty" | "count_values" => json!(n - empties),
        "percent_empty" => json!(if n == 0 { 0.0 } else { 100.0 * empties as f64 / n as f64 }),
        "percent_not_empty" => json!(if n == 0 { 0.0 } else { 100.0 * (n - empties) as f64 / n as f64 }),
        "checked" => json!(vals.iter().filter(|v| v.as_bool() == Some(true)).count()),
        "percent_checked" => json!(if n == 0 { 0.0 } else { 100.0 * vals.iter().filter(|v| v.as_bool() == Some(true)).count() as f64 / n as f64 }),
        "sum" => json!((nums.iter().sum::<f64>() * 100.0).round() / 100.0),
        "avg" => json!(if nums.is_empty() { Value::Null } else { json!(((nums.iter().sum::<f64>() / nums.len() as f64) * 100.0).round() / 100.0) }),
        "min" => nums.iter().cloned().reduce(f64::min).map(|x| json!(x)).unwrap_or(Value::Null),
        "max" => nums.iter().cloned().reduce(f64::max).map(|x| json!(x)).unwrap_or(Value::Null),
        "date_range" => {
            let ds: Vec<&str> = vals.iter().filter_map(|v| v.as_str()).filter(|s| !s.is_empty()).collect();
            match (ds.iter().min(), ds.iter().max()) {
                (Some(a), Some(b)) => json!([&a[..a.len().min(10)], &b[..b.len().min(10)]]),
                _ => Value::Null,
            }
        }
        _ => {
            let _ = kind;
            Value::Null
        }
    }
}

pub fn run(c: &Connection, q: &Query, trash: bool) -> Result<Result_> {
    let t0 = std::time::Instant::now();
    let b = q.build(trash)?;
    let mut st = c.prepare_cached(&b.sql)?;
    let nf = q.fields.len();
    let grouped = q.cfg.group.is_some();
    let sub = q.cfg.sub_group.is_some();
    let mut rows = Vec::new();
    let mut it = st.query(rusqlite::params_from_iter(b.params.iter()))?;
    while let Some(r) = it.next()? {
        let mut cells = Vec::with_capacity(nf);
        for (i, f) in q.fields.iter().enumerate() {
            cells.push(sql_to_json(Some(f), r.get::<_, SqlValue>(3 + i)?));
        }
        let g = if grouped { Some(sql_to_json(None, r.get::<_, SqlValue>(3 + nf)?)) } else { None };
        let s = if sub { Some(sql_to_json(None, r.get::<_, SqlValue>(4 + nf)?)) } else { None };
        let col = r.get::<_, Option<String>>(5 + nf)?;
        let x = r.get::<_, Option<String>>(6 + nf)?;
        let m = r.get::<_, i64>(7 + nf)? != 0;
        let (cr, ed) = if q.cfg.spoil {
            (r.get::<_, Option<String>>(8 + nf)?, r.get::<_, Option<String>>(9 + nf)?)
        } else {
            (None, None)
        };
        rows.push(RowOut { id: r.get(0)?, v: r.get(1)?, t: r.get::<_, Option<String>>(2)?.unwrap_or_default(), c: cells, g, s, col, x, m, cr, ed });
    }
    // aggregations
    let agg_list: Vec<(usize, &Field, String)> = q
        .cfg
        .aggs
        .iter()
        .filter_map(|(k, a)| {
            let i = q.fields.iter().position(|f| f.key == k)?;
            Some((i, q.fields[i], a.as_str()?.to_string()))
        })
        .collect();
    let agg_of = |subset: &[&RowOut]| {
        let mut m = serde_json::Map::new();
        for (i, f, a) in &agg_list {
            let vals: Vec<&Value> = subset.iter().map(|r| &r.c[*i]).collect();
            m.insert(f.key.to_string(), fold(f.kind, a, &vals));
        }
        m
    };
    let all: Vec<&RowOut> = rows.iter().collect();
    let aggs = agg_of(&all);
    // consecutive runs of equal keys (rows are ordered by group key, then sub-group key)
    let runs = |slice: &[RowOut], key: fn(&RowOut) -> &Option<Value>| {
        let mut out = Vec::new();
        let mut start = 0;
        while start < slice.len() {
            let mut end = start + 1;
            while end < slice.len() && key(&slice[end]) == key(&slice[start]) {
                end += 1;
            }
            out.push((start, end));
            start = end;
        }
        out
    };
    let mut groups = Vec::new();
    if grouped {
        for (a, b) in runs(&rows, |r| &r.g) {
            let subset: Vec<&RowOut> = rows[a..b].iter().collect();
            let subs = if sub {
                runs(&rows[a..b], |r| &r.s)
                    .into_iter()
                    .map(|(x, y)| {
                        let ss: Vec<&RowOut> = rows[a + x..a + y].iter().collect();
                        GroupOut { key: rows[a + x].s.clone().unwrap_or(Value::Null), count: y - x, aggs: agg_of(&ss), subs: vec![] }
                    })
                    .collect()
            } else {
                vec![]
            };
            groups.push(GroupOut { key: rows[a].g.clone().unwrap_or(Value::Null), count: b - a, aggs: agg_of(&subset), subs });
        }
    }
    Ok(Result_ {
        fields: q.fields.iter().map(|f| f.key).collect(),
        rows,
        groups,
        aggs,
        ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}

/// One row with every field, for the detail page.
pub fn get_row(c: &Connection, entity: &Entity, id: i64) -> Result<Option<serde_json::Map<String, Value>>> {
    let mut sel = vec!["t.id".to_string(), "t.version".to_string(), format!("{} AS _title", entity.title_expr("t")), "t.note_md".into(), "t.deleted_at".into(), "t.created_at".into(), "t.updated_at".into()];
    for f in &entity.fields {
        sel.push(f.expr.clone());
    }
    let sql = format!("SELECT {} FROM {} t WHERE t.id = ?", sel.join(", "), entity.table);
    let mut st = c.prepare_cached(&sql)?;
    let mut it = st.query([id])?;
    let Some(r) = it.next()? else { return Ok(None) };
    let mut m = serde_json::Map::new();
    m.insert("id".into(), json!(r.get::<_, i64>(0)?));
    m.insert("version".into(), json!(r.get::<_, i64>(1)?));
    m.insert("title".into(), json!(r.get::<_, Option<String>>(2)?));
    m.insert("note_md".into(), json!(r.get::<_, Option<String>>(3)?));
    m.insert("deleted_at".into(), json!(r.get::<_, Option<String>>(4)?));
    m.insert("created_at".into(), json!(r.get::<_, Option<String>>(5)?));
    m.insert("updated_at".into(), json!(r.get::<_, Option<String>>(6)?));
    let mut vals = serde_json::Map::new();
    for (i, f) in entity.fields.iter().enumerate() {
        vals.insert(f.key.into(), sql_to_json(Some(f), r.get::<_, SqlValue>(7 + i)?));
    }
    m.insert("values".into(), Value::Object(vals));
    Ok(Some(m))
}

/// The hover-tooltip read of one live row: its title plus the entity's `tip_fields`, in their order, as
/// `{t, fields:[{key,label,kind,value}], last}`. `body` is the view's tooltip field: absent = the entity's
/// `tip_fields` alone (the UI shows their first text field as the body); `Some("")` = no body (the text
/// fields of `tip_fields` are left out); `Some(key)` = that field first, then the non-text `tip_fields` (a
/// text field becomes the body, any other kind the first row). `track` names the field whose newest change
/// closes the tooltip as `last: {field, label, value, actor, ts}` (absent = the entity's first status field;
/// no such field or no change on record = null). Unknown keys count as absent. None = no such live row.
/// Lighter than [`get_row`]: no note, images, documents or history.
pub fn get_tip(c: &Connection, entity: &Entity, id: i64, body: Option<&str>, track: Option<&str>) -> Result<Option<Value>> {
    let tip = entity.tip_fields.iter().filter_map(|k| entity.field(k));
    let fields: Vec<&Field> = match body.filter(|k| k.is_empty() || entity.field(k).is_some()) {
        None => tip.collect(),
        Some(k) => entity.field(k).into_iter().chain(tip.filter(|f| f.kind != Kind::Text && f.key != k)).collect(),
    };
    let mut sel = vec![format!("{} AS _title", entity.title_expr("t"))];
    sel.extend(fields.iter().map(|f| f.expr.clone()));
    let sql = format!("SELECT {} FROM {} t WHERE t.id = ? AND t.deleted_at IS NULL", sel.join(", "), entity.table);
    let mut st = c.prepare_cached(&sql)?;
    let mut it = st.query([id])?;
    let Some(r) = it.next()? else { return Ok(None) };
    let mut out = Vec::with_capacity(fields.len());
    for (i, f) in fields.iter().enumerate() {
        out.push(json!({"key": f.key, "label": f.label, "kind": f.kind, "value": sql_to_json(Some(f), r.get::<_, SqlValue>(1 + i)?)}));
    }
    let title: Option<String> = r.get(0)?;
    let tracked = track.and_then(|k| entity.field(k)).or_else(|| entity.fields.iter().find(|f| f.kind == Kind::Status));
    let last = match tracked {
        Some(f) => last_change(c, entity, id, f)?,
        None => Value::Null,
    };
    Ok(Some(json!({"t": title, "fields": out, "last": last})))
}

/// The newest audit-log change of one field of one row as `{field, label, value, actor, ts}`, else null.
fn last_change(c: &Connection, entity: &Entity, id: i64, f: &Field) -> Result<Value> {
    let mut st = c.prepare_cached("SELECT new, actor, ts FROM audit_log WHERE entity = ? AND row_id = ? AND field = ? ORDER BY id DESC LIMIT 1")?;
    let mut it = st.query(rusqlite::params![entity.key, id, f.key])?;
    let Some(r) = it.next()? else { return Ok(Value::Null) };
    let new: Option<String> = r.get(0)?;
    let value = new.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
    Ok(json!({"field": f.key, "label": f.label, "value": value, "actor": r.get::<_, String>(1)?, "ts": r.get::<_, String>(2)?}))
}

/// Relation picker: rows of one entity whose title matches.
pub fn candidates(c: &Connection, entity: &Entity, text: &str, limit: usize) -> Result<Vec<Value>> {
    let title = entity.title_expr("t");
    let mut p: Vec<SqlValue> = vec![SqlValue::Text(format!("%{}%", text.to_lowercase()))];
    let mut idw = String::new();
    if let Ok(n) = text.trim().trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '-' || c == '#').parse::<i64>() {
        if let Some(a) = entity.fields.iter().find(|f| f.kind == Kind::AutoId) {
            idw = format!(" OR {} = ?", a.expr);
            p.push(SqlValue::Integer(n));
        }
    }
    let cover = entity.field("cover").map(|f| f.expr.clone()).unwrap_or_else(|| "NULL".into());
    let sql = format!(
        "SELECT t.id, {title}, {cover} FROM {} t WHERE t.deleted_at IS NULL AND (lower({title}) LIKE ?{idw}) ORDER BY t.updated_at DESC LIMIT {limit}",
        entity.table
    );
    let mut st = c.prepare_cached(&sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(p.iter()), |r| {
        Ok(json!({"id": r.get::<_, i64>(0)?, "t": r.get::<_, Option<String>>(1)?, "cover": r.get::<_, Option<String>>(2)?}))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Search across all entities: title + text fields + note. Returns (entity, id, title) hits.
pub fn search(c: &Connection, text: &str, limit: usize) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for e in &registry().entities {
        if !e.searchable {
            continue;
        }
        let mut p = Vec::new();
        let w = cond_sql(e, "_search", "", &json!(text), &mut p)?;
        let cover = e.field("cover").map(|f| f.expr.clone()).unwrap_or_else(|| "NULL".into());
        let sql = format!(
            "SELECT t.id, {} , {cover} FROM {} t WHERE t.deleted_at IS NULL AND {w} ORDER BY ({}) LIKE ? DESC, t.updated_at DESC LIMIT {limit}",
            e.title_expr("t"),
            e.table,
            e.title_expr("t")
        );
        p.push(SqlValue::Text(format!("%{}%", text)));
        let mut st = c.prepare_cached(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(p.iter()), |r| {
            Ok(json!({"entity": e.key, "id": r.get::<_, i64>(0)?, "title": r.get::<_, Option<String>>(1)?, "cover": r.get::<_, Option<String>>(2)?}))
        })?;
        for r in rows {
            out.push(r?);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(c: &Connection, q: &str) -> Vec<String> {
        let e = registry().get("things").unwrap();
        let mut p = Vec::new();
        let w = cond_sql(e, "_search", "", &json!(q), &mut p).unwrap();
        let mut st = c.prepare(&format!("SELECT t.name FROM things t WHERE {w} ORDER BY t.id")).unwrap();
        st.query_map(rusqlite::params_from_iter(p.iter()), |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
    }

    #[test]
    fn search_matches_title_word_wise() {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        for (n, md) in [("2026-11-22 09:10 CET — search-title-match", ""), ("other plan", "about search")] {
            c.execute("INSERT INTO things (created_at, updated_at, name, note_md) VALUES ('', '', ?, ?)", [n, md]).unwrap();
        }
        let t = "2026-11-22 09:10 CET — search-title-match".to_string();
        assert_eq!(hits(&c, "title-match"), vec![t.clone()]);
        assert_eq!(hits(&c, "  Search   TITLE "), vec![t.clone()]); // words in any order / case, split on spaces
        assert_eq!(hits(&c, "title search"), vec![t.clone()]);
        assert_eq!(hits(&c, "search"), vec![t.clone(), "other plan".to_string()]); // note_md still counts
        assert_eq!(hits(&c, "plan search"), vec!["other plan".to_string()]); // title word + page word
        assert!(hits(&c, "search nowhere").is_empty());
        assert_eq!(hits(&c, "   ").len(), 2);
    }

    #[test]
    fn tip_reads_only_the_tip_fields_of_a_live_row() {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        c.execute("INSERT INTO things (created_at, updated_at, name, price, tags) VALUES ('', '', 'Lamp', 12.5, '[\"a\"]')", []).unwrap();
        let mut e = registry().get("things").unwrap().clone();
        e.tip_fields = &["tags", "price"];
        let tip = get_tip(&c, &e, 1, None, None).unwrap().unwrap();
        assert_eq!(tip["t"], json!("Lamp"));
        assert_eq!(keys(&tip), vec!["tags", "price"]); // declared order, nothing else
        assert_eq!(tip["fields"][0]["value"], json!(["a"]));
        assert_eq!(tip["fields"][1]["kind"], json!("money"));
        assert_eq!(tip["fields"][1]["label"], json!("Price"));
        assert_eq!(tip["last"], Value::Null); // no status field, nothing tracked
        // `body` puts the view's field first; an unknown key counts as absent; an entity without tip fields
        // answers with the body field alone
        assert_eq!(keys(&get_tip(&c, &e, 1, Some("name"), None).unwrap().unwrap()), vec!["name", "tags", "price"]);
        assert_eq!(keys(&get_tip(&c, &e, 1, Some("price"), None).unwrap().unwrap()), vec!["price", "tags"]);
        assert_eq!(keys(&get_tip(&c, &e, 1, Some("nope"), None).unwrap().unwrap()), vec!["tags", "price"]);
        let mut bare = registry().get("things").unwrap().clone();
        bare.tip_fields = &[];
        assert_eq!(keys(&get_tip(&c, &bare, 1, Some("price"), None).unwrap().unwrap()), vec!["price"]);
        c.execute("UPDATE things SET deleted_at = 'x' WHERE id = 1", []).unwrap();
        assert!(get_tip(&c, &e, 1, None, None).unwrap().is_none()); // trashed rows answer nothing
        assert!(get_tip(&c, &e, 99, None, None).unwrap().is_none());
    }

    fn keys(v: &Value) -> Vec<String> {
        v["fields"].as_array().unwrap().iter().map(|f| f["key"].as_str().unwrap().to_string()).collect()
    }

    /// `things` plus a text field `summary` and a status field `stage` (columns added to the test table).
    fn staged(c: &Connection) -> Entity {
        c.execute_batch("ALTER TABLE things ADD COLUMN summary TEXT; ALTER TABLE things ADD COLUMN stage TEXT;").unwrap();
        c.execute("INSERT INTO things (created_at, updated_at, name, price, summary, stage) VALUES ('', '', 'Lamp', 3, 'half done', 'open')", []).unwrap();
        let mut e = registry().get("things").unwrap().clone();
        e.fields.push(crate::schema::col("summary", "Summary", Kind::Text));
        e.fields.push(crate::schema::col("stage", "Stage", Kind::Status));
        e.tip_fields = &["summary", "price", "stage"];
        e
    }

    #[test]
    fn tip_body_override_and_off() {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        let e = staged(&c);
        // absent: today's rule, every tip field (the UI makes the first text field the body)
        assert_eq!(keys(&get_tip(&c, &e, 1, None, None).unwrap().unwrap()), vec!["summary", "price", "stage"]);
        // a non-text body comes first and the text tip fields step aside (no second body)
        assert_eq!(keys(&get_tip(&c, &e, 1, Some("stage"), None).unwrap().unwrap()), vec!["stage", "price"]);
        assert_eq!(keys(&get_tip(&c, &e, 1, Some("summary"), None).unwrap().unwrap()), vec!["summary", "price", "stage"]);
        // `body=` empty: no body at all, only the non-text tip fields
        assert_eq!(keys(&get_tip(&c, &e, 1, Some(""), None).unwrap().unwrap()), vec!["price", "stage"]);
    }

    #[test]
    fn tip_last_names_the_newest_change_of_the_tracked_field() {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        let e = staged(&c);
        assert_eq!(get_tip(&c, &e, 1, None, None).unwrap().unwrap()["last"], Value::Null); // no history yet
        for (actor, old, new) in [("philip", "open", "in-progress"), ("mcp:agent", "in-progress", "done")] {
            let b = crate::write::new_batch(&c, actor, "move").unwrap();
            crate::write::audit_pub(&c, b, actor, "things", 1, "update", Some("stage"), &json!(old), &json!(new)).unwrap();
        }
        let b = crate::write::new_batch(&c, "philip", "price").unwrap();
        crate::write::audit_pub(&c, b, "philip", "things", 1, "update", Some("price"), &json!(3), &json!(4)).unwrap();
        // absent track = the first status field; the price write after it does not count
        let last = &get_tip(&c, &e, 1, None, None).unwrap().unwrap()["last"];
        assert_eq!((last["field"].clone(), last["label"].clone(), last["value"].clone(), last["actor"].clone()), (json!("stage"), json!("Stage"), json!("done"), json!("mcp:agent")));
        assert!(last["ts"].as_str().is_some_and(|s| !s.is_empty()));
        // an explicit track follows that field; an unknown one falls back to the status field
        assert_eq!(get_tip(&c, &e, 1, None, Some("price")).unwrap().unwrap()["last"]["value"], json!(4));
        assert_eq!(get_tip(&c, &e, 1, None, Some("nope")).unwrap().unwrap()["last"]["value"], json!("done"));
        assert_eq!(get_tip(&c, &e, 1, None, Some("tags")).unwrap().unwrap()["last"], Value::Null);
    }

    #[test]
    fn rows_matching_the_grey_out_condition_are_flagged() {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        c.execute_batch("INSERT INTO things (created_at, updated_at, name, price) VALUES ('', '', 'Cheap', 5), ('', '', 'Dear', 50), ('', '', 'None', NULL)").unwrap();
        let e = registry().get("things").unwrap();
        let flags = |cfg: serde_json::Value| {
            let cfg: ViewConfig = serde_json::from_value(cfg).unwrap();
            let r = run(&c, &Query::new(e, &cfg, None).unwrap(), false).unwrap();
            let mut m: Vec<(String, bool)> = r.rows.iter().map(|r| (r.t.clone(), r.m)).collect();
            m.sort();
            m.into_iter().filter(|x| x.1).map(|x| x.0).collect::<Vec<_>>()
        };
        // the condition's field is not among the view's columns: the flag comes regardless; works beside a colour rule
        let cond = json!({"op": "and", "items": [{"field": "price", "cmp": "gt", "value": 10}]});
        let red = json!([{"color": "red", "filter": {"field": "price", "cmp": "lt", "value": 10}}]);
        assert_eq!(flags(json!({"columns": [{"field": "name"}], "muted": cond, "colors": red})), vec!["Dear"]);
        // an empty group or no condition greys nothing; an incomplete one is skipped, not an error
        assert!(flags(json!({"muted": {"op": "and", "items": []}})).is_empty());
        assert!(flags(json!({})).is_empty());
        assert!(flags(json!({"muted": {"field": "nope", "cmp": "eq", "value": 1}})).is_empty());
        let cfg: ViewConfig = serde_json::from_value(json!({"muted": cond})).unwrap();
        let r = run(&c, &Query::new(e, &cfg, None).unwrap(), false).unwrap();
        assert_eq!(serde_json::to_value(r.rows.iter().find(|r| r.t == "Cheap").unwrap()).unwrap().get("m"), None); // unmuted: no key
    }

    #[test]
    fn spoilage_anchors_ride_only_when_enabled() {
        crate::test_support::init();
        let c = Connection::open_in_memory().unwrap();
        crate::migrate(&c).unwrap();
        c.execute_batch("INSERT INTO things (created_at, updated_at, name, price) VALUES ('2026-01-01T10:00:00', '2026-12-01T09:30:00', 'Old but edited', 5)").unwrap();
        let e = registry().get("things").unwrap();
        let cfg_on = ViewConfig { spoil: true, ..Default::default() };
        let r = run(&c, &Query::new(e, &cfg_on, None).unwrap(), false).unwrap();
        let row = r.rows.iter().find(|r| r.t == "Old but edited").unwrap();
        assert_eq!(row.cr.as_deref(), Some("2026-01-01T10:00:00"));
        assert_eq!(row.ed.as_deref(), Some("2026-12-01T09:30:00"));
        // off: with an explicit column set the SQL does not even mention the timestamp columns
        // (an empty column list would pull the entity's own created/edited fields into the select)
        let cfg_off = ViewConfig { columns: vec![Column { field: "name".into(), width: None }], ..Default::default() };
        let b = Query::new(e, &cfg_off, None).unwrap().build(false).unwrap();
        assert!(!b.sql.contains("t.created_at") && !b.sql.contains("t.updated_at"));
        let r = run(&c, &Query::new(e, &cfg_off, None).unwrap(), false).unwrap();
        let row = r.rows.iter().find(|r| r.t == "Old but edited").unwrap();
        assert!(row.cr.is_none() && row.ed.is_none());
        let j = serde_json::to_value(row).unwrap();
        assert!(j.get("cr").is_none() && j.get("ed").is_none());
    }

    #[test]
    fn spoil_config_serializes_only_when_set() {
        let j = serde_json::to_value(ViewConfig::default()).unwrap();
        assert!(j.get("spoil").is_none());
        let cfg: ViewConfig = serde_json::from_value(json!({"spoil": true})).unwrap();
        assert!(cfg.spoil);
        assert_eq!(serde_json::to_value(cfg).unwrap().get("spoil"), Some(&json!(true)));
    }
}
