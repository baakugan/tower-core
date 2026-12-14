//! Entity + field registry: the typed data model described as data, so queries, writes, the REST API
//! and the UI are generated from one place. Real columns are editable; computed fields (formulas,
//! rollups, reverse relations) are SQL expressions over the row alias `t`. The kernel holds only the
//! types, the generic field builders and the registry; the entities themselves come from the modules
//! (`Module::entities`, assembled at startup by `module::init_registry`).

use serde::Serialize;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Title,
    Text,
    Number,
    Money,
    Select,
    Multi,
    Status,
    Checkbox,
    Date,
    Email,
    Phone,
    Url,
    AutoId,
    Created,
    Edited,
    Relation,
    Image,
}

#[derive(Clone, Debug, Serialize)]
pub struct Rel {
    pub target: &'static str,
    /// SQL returning the related ids; may reference the row alias `t`.
    #[serde(skip)]
    pub ids_sql: String,
    /// Single-valued foreign-key column on this table (editable).
    #[serde(skip)]
    pub fk_col: Option<&'static str>,
    /// Join table (table, this side's column, other side's column) (editable, many-to-many).
    #[serde(skip)]
    pub join: Option<(&'static str, &'static str, &'static str)>,
    pub many: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// Writable column; None = computed / read-only.
    #[serde(skip)]
    pub col: Option<&'static str>,
    #[serde(skip)]
    pub expr: String,
    /// expr yields JSON text (multi-selects, relations, list formulas)
    #[serde(skip)]
    pub json: bool,
    pub rel: Option<Rel>,
    pub prefix: Option<&'static str>,
    pub editable: bool,
    pub computed: bool,
    /// For computed list values shown as options (e.g. activity statuses): the option source field.
    pub options_from: Option<(&'static str, &'static str)>,
    /// Detail-page section the field is shown in (collapsed by default); None = main property list.
    pub group: Option<&'static str>,
    /// Leading icon for the most-used fields (detail list, table header, field pickers); None = label only.
    pub icon: Option<&'static str>,
    /// Technical/record-keeping field shown only in the Alt-View (detail list, table column + column picker,
    /// gallery card line render with `.xr-only`). Still a normal field for queries, filters, writes and MCP.
    pub xray: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Entity {
    pub key: &'static str,
    pub label: &'static str,
    pub singular: &'static str,
    #[serde(skip)]
    pub table: &'static str,
    /// SQL title expression; `{a}` is replaced by the table alias.
    #[serde(skip)]
    pub title_tpl: &'static str,
    pub title_field: &'static str,
    pub icon: &'static str,
    pub fields: Vec<Field>,
    pub has_images: bool,
    /// Image table and its owner column of the entity's image strip (`has_images`); None = no strip.
    #[serde(skip)]
    pub image_table: Option<(&'static str, &'static str)>,
    /// Part of the global search (`query::search`).
    #[serde(skip)]
    pub searchable: bool,
    /// MCP argument names (besides `database`) that point at a row of this entity — the wiki lists the
    /// tools taking them under the entity.
    #[serde(skip)]
    pub tool_args: &'static [&'static str],
    /// Field keys shown in the record's hover tooltip (kernel tooltip, ADR 0020 §3); the first Text
    /// field among them is the tooltip body, the rest are rows. Empty = no record tooltip.
    pub tip_fields: &'static [&'static str],
}

/// Image table and its owner column for an entity with an image strip (registry lookup).
pub fn image_table(ekey: &str) -> Option<(&'static str, &'static str)> {
    registry().get(ekey).and_then(|e| e.image_table)
}

impl Entity {
    pub fn field(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.key == key)
    }
    pub fn title_expr(&self, alias: &str) -> String {
        self.title_tpl.replace("{a}", alias)
    }
}

pub struct Registry {
    pub entities: Vec<Entity>,
}

impl Registry {
    pub fn get(&self, key: &str) -> Option<&Entity> {
        self.entities.iter().find(|e| e.key == key)
    }
}

/// A plain column field (`key` = column name). Created/Edited/AutoId are read-only.
pub fn col(key: &'static str, label: &'static str, kind: Kind) -> Field {
    let json = matches!(kind, Kind::Multi);
    let expr = match kind {
        Kind::Created => "t.created_at".to_string(),
        Kind::Edited => "t.updated_at".to_string(),
        _ => format!("t.{key}"),
    };
    let editable = !matches!(kind, Kind::Created | Kind::Edited | Kind::AutoId);
    Field {
        key,
        label,
        kind,
        col: if editable { Some(key) } else { None },
        expr,
        json,
        rel: None,
        prefix: None,
        editable,
        computed: false,
        options_from: None,
        group: None,
        icon: None,
        xray: false,
    }
}

/// The kernel record-keeping field every entity carries (injected into each entity by
/// `module::init_registry`, column ensured by `lib::ensure_edit_count`): how many times the row's
/// fields were edited, incremented by `write::update_cells`. Read-only; x-ray = Alt-View only,
/// still a normal field for queries, filters and MCP.
pub fn edit_count_field() -> Field {
    let mut f = col("edit_count", "Edits", Kind::Number);
    f.editable = false;
    f.xray = true;
    f
}

/// Put a field into a collapsed detail-page section.
pub fn grouped(group: &'static str, mut f: Field) -> Field {
    f.group = Some(group);
    f
}

/// Give a field a leading icon (the handful of fields looked up daily).
pub fn ic(icon: &'static str, mut f: Field) -> Field {
    f.icon = Some(icon);
    f
}

/// Show a field only in the Alt-View (`body.xray`): consent dates, import origins, other record-keeping.
pub fn xray(mut f: Field) -> Field {
    f.xray = true;
    f
}

/// A running number (`MAX + 1` on create), shown with `prefix`.
pub fn auto(key: &'static str, label: &'static str, prefix: &'static str) -> Field {
    let mut f = col(key, label, Kind::AutoId);
    f.prefix = Some(prefix);
    f
}

/// The row id itself shown as a running number (`prefix` + id): the `@app/db:<id>` token's number, so a row named
/// "#404" by an agent can be found in a view. Computed (`t.id`), never written; searchable like `auto`.
pub fn row_no(key: &'static str, label: &'static str, prefix: &'static str) -> Field {
    let mut f = formula(key, label, Kind::AutoId, "t.id");
    f.prefix = Some(prefix);
    f
}

/// A computed field: SQL `expr` over the row alias `t`.
pub fn formula(key: &'static str, label: &'static str, kind: Kind, expr: &str) -> Field {
    Field {
        key,
        label,
        kind,
        col: None,
        expr: format!("({expr})"),
        json: matches!(kind, Kind::Multi),
        rel: None,
        prefix: None,
        editable: false,
        computed: true,
        options_from: None,
        group: None,
        icon: None,
        xray: false,
    }
}

/// The target of a relation: entity key, its table and its title template (`{a}` = alias).
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub key: &'static str,
    pub table: &'static str,
    pub title_tpl: &'static str,
}

/// Relation display expression: JSON array of {id, t(itle)} for the ids in `ids_sql`.
pub fn rel_expr(target: Target, ids_sql: &str) -> String {
    let title = target.title_tpl.replace("{a}", "x");
    format!(
        "(SELECT json_group_array(json_object('id', x.id, 't', {title})) FROM {tbl} x WHERE x.id IN ({ids_sql}) AND x.deleted_at IS NULL)",
        tbl = target.table
    )
}

/// Single-valued, editable relation over the foreign-key column `col_`.
pub fn rel_fk(key: &'static str, label: &'static str, col_: &'static str, target: Target) -> Field {
    let ids_sql = format!("SELECT t.{col_} WHERE t.{col_} IS NOT NULL");
    Field {
        key,
        label,
        kind: Kind::Relation,
        col: Some(col_),
        expr: rel_expr(target, &ids_sql),
        json: true,
        rel: Some(Rel { target: target.key, ids_sql, fk_col: Some(col_), join: None, many: false }),
        prefix: None,
        editable: true,
        computed: false,
        options_from: None,
        group: None,
        icon: None,
        xray: false,
    }
}

/// Many-to-many, editable relation over a join table (table, this side's column, other side's column).
pub fn rel_join(key: &'static str, label: &'static str, target: Target, join: (&'static str, &'static str, &'static str)) -> Field {
    let ids_sql = format!("SELECT j.{} FROM {} j WHERE j.{} = t.id", join.2, join.0, join.1);
    Field {
        key,
        label,
        kind: Kind::Relation,
        col: None,
        expr: rel_expr(target, &ids_sql),
        json: true,
        rel: Some(Rel { target: target.key, ids_sql, fk_col: None, join: Some(join), many: true }),
        prefix: None,
        editable: true,
        computed: false,
        options_from: None,
        group: None,
        icon: None,
        xray: false,
    }
}

/// Read-only (computed) relation: the ids come from `ids_sql`.
pub fn rel_ro(key: &'static str, label: &'static str, target: Target, ids_sql: &str) -> Field {
    Field {
        key,
        label,
        kind: Kind::Relation,
        col: None,
        expr: rel_expr(target, ids_sql),
        json: true,
        rel: Some(Rel { target: target.key, ids_sql: ids_sql.to_string(), fk_col: None, join: None, many: true }),
        prefix: None,
        editable: false,
        computed: true,
        options_from: None,
        group: None,
        icon: None,
        xray: false,
    }
}

static REG: OnceLock<Registry> = OnceLock::new();

/// Fill the registry once at startup with the entities of every registered module (in module order).
/// Errors on a duplicate entity key or when it was already filled with a different entity list.
pub fn init(entities: Vec<Entity>) -> anyhow::Result<()> {
    let mut seen = std::collections::HashSet::new();
    for e in &entities {
        anyhow::ensure!(seen.insert(e.key), "duplicate entity key {}", e.key);
        for k in e.tip_fields {
            anyhow::ensure!(e.field(k).is_some(), "entity {}: tip field {k} is not a field of the entity", e.key);
        }
    }
    let keys: Vec<&str> = entities.iter().map(|e| e.key).collect();
    let reg = REG.get_or_init(|| Registry { entities });
    let have: Vec<&str> = reg.entities.iter().map(|e| e.key).collect();
    anyhow::ensure!(have == keys, "registry already initialised with {have:?}, not {keys:?}");
    Ok(())
}

/// The entity registry. Panics when called before [`init`].
pub fn registry() -> &'static Registry {
    REG.get().expect("registry not initialised — call schema::init at startup")
}

#[cfg(test)]
mod tip_field_tests {
    use super::*;

    #[test]
    fn xray_flag_is_off_by_default_and_serialised() {
        let plain = col("note", "Note", Kind::Text);
        assert!(!plain.xray);
        let x = xray(grouped("Sec", col("origin", "Origin", Kind::Select)));
        assert!(x.xray && x.group == Some("Sec") && x.editable, "xray keeps the field a normal editable field");
        let j = serde_json::to_value(&x).unwrap();
        assert_eq!(j["xray"], serde_json::json!(true));
        assert_eq!(serde_json::to_value(&plain).unwrap()["xray"], serde_json::json!(false));
    }

    #[test]
    fn unknown_tip_field_is_refused() {
        let e = Entity {
            key: "tipcheck", label: "T", singular: "T", table: "tipcheck", title_tpl: "{a}.name", title_field: "name", icon: "",
            fields: vec![col("name", "Name", Kind::Title)], has_images: false, image_table: None, searchable: false, tool_args: &[],
            tip_fields: &["name", "nope"],
        };
        let err = init(vec![e]).unwrap_err().to_string();
        assert!(err.contains("tip field nope is not a field"), "{err}");
    }
}
