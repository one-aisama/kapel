//! Plan file types (settings, items, units) and `parse_plan` from TOML text.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    Parse(String),
}

/// How a unit was cut out of its item (R-036).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutKind {
    #[default]
    Vertical,
    Horizontal,
    Chained,
}

/// The kind of a change a unit makes (R-151).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Fix,
    Feature,
    Breaking,
}

/// The group of a line in the list of changes (R-151).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeGroup {
    Added,
    Changed,
    Deprecated,
    Removed,
    Fixed,
    Security,
}

/// Numeric build settings (R-106).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub unit_size_limit: u32,
    pub no_movement_waves: u32,
    pub small_obvious_lines: u32,
    pub review_fix_tolerance: u32,
    pub cut_target_lines: u32,
    pub small_review_lines: u32,
}

impl Default for Settings {
    #[rustfmt::skip]
    fn default() -> Self {
        Self {
            unit_size_limit: 100,
            no_movement_waves: 2,
            small_obvious_lines: 30,
            review_fix_tolerance: 20,
            cut_target_lines: 100,
            small_review_lines: 40,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub parent: Vec<String>,
    pub wave: u32,
    #[serde(default)]
    pub unclear: bool,
    #[serde(default)]
    pub view: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    pub id: String,
    pub item: String,
    pub title: String,
    #[serde(default)]
    pub deps: Vec<String>,
    pub files: Vec<String>,
    pub size: u32,
    #[serde(default)]
    pub check: String,
    pub what: String,
    #[serde(default)]
    pub cut: CutKind,
    pub contract: Option<String>,
    #[serde(default)]
    pub size_limit: Option<u32>,
    /// What a run of the unit needs, as a JSON object text; not validated here (R-065).
    #[serde(default)]
    pub needs: Option<String>,
    /// The kind of change; a unit without one counts as `fix` (R-151).
    #[serde(default)]
    pub kind: Option<ChangeKind>,
    /// The line for the list of changes, when users see the change (R-151).
    #[serde(default)]
    pub change: Option<String>,
    /// The group of the line in the list of changes; needs `change` (R-151).
    #[serde(default)]
    pub change_group: Option<ChangeGroup>,
    /// The requirements the unit itself names; each is a parent of its item (R-149).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requirements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanFile {
    pub wave: u32,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default, rename = "item")]
    pub items: Vec<Item>,
    #[serde(default, rename = "unit")]
    pub units: Vec<Unit>,
}

/// Parse a plan from TOML text.
pub fn parse_plan(text: &str) -> Result<PlanFile, PlanError> {
    toml::from_str(text).map_err(|e| PlanError::Parse(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = r#"
wave = 2
settings = { unit_size_limit = 150 }
item = [
  { id = "P-001", title = "First", parent = ["P-000"], wave = 1, unclear = true, view = true },
  { id = "P-002", title = "Second", wave = 2 },
]
unit = [
  { id = "U-001", item = "P-001", title = "One", files = ["a.rs"], size = 50, what = "do one" },
  { id = "U-002", item = "P-001", title = "Two", deps = ["U-001"], files = ["b.rs", "c.rs"], size = 80, check = "cargo test", what = "do two", cut = "chained", contract = "stub-x" },
  { id = "U-003", item = "P-002", title = "Three", files = [], size = 10, what = "do three", cut = "horizontal" },
]
"#;

    #[test]
    fn round_trips_field_by_field() {
        let p = parse_plan(PLAN).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(p.wave, 2);
        assert_eq!(p.settings.unit_size_limit, 150);
        assert_eq!((p.settings.no_movement_waves, p.settings.small_obvious_lines), (2, 30));
        assert_eq!(p.items[0].parent, vec!["P-000".to_string()]);
        assert!(p.items[0].unclear && p.items[0].view);
        assert_eq!((p.items[0].id.as_str(), p.items[1].wave), ("P-001", 2));
        let u = &p.units[1];
        assert_eq!(
            (u.id.as_str(), u.item.as_str(), u.title.as_str()),
            ("U-002", "P-001", "Two")
        );
        assert_eq!(u.deps, vec!["U-001".to_string()]);
        assert_eq!(u.files, vec!["b.rs".to_string(), "c.rs".to_string()]);
        assert_eq!(
            (u.size, u.check.as_str(), u.what.as_str()),
            (80, "cargo test", "do two")
        );
        assert_eq!((u.cut, u.contract.as_deref()), (CutKind::Chained, Some("stub-x")));
        assert_eq!(p.units[2].cut, CutKind::Horizontal);
    }

    #[test]
    fn serialized_plan_parses_back() {
        let p = parse_plan(PLAN).unwrap_or_else(|e| panic!("{e:?}"));
        let text = toml::to_string(&p).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(parse_plan(&text), Ok(p.clone()));
        let json = serde_json::to_string(&p).unwrap_or_else(|e| panic!("{e}"));
        let back: PlanFile = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(back, p);
        assert!(json.contains("\"item\":[") && json.contains("\"unit\":["));
    }

    #[test]
    fn defaults_apply() {
        let p = parse_plan(PLAN).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(p.units[0].cut, CutKind::Vertical);
        assert!(p.units[0].deps.is_empty() && p.units[0].check.is_empty());
        assert_eq!(p.units[0].contract, None);
        assert!(!p.items[1].unclear && !p.items[1].view);
        let bare = parse_plan("wave = 1").unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(bare.settings.unit_size_limit, 100);
    }

    #[test]
    fn foreign_cut_is_error() {
        let bad = PLAN.replace("chained", "diagonal");
        assert!(matches!(parse_plan(&bad), Err(PlanError::Parse(_))));
    }

    #[test]
    fn missing_unit_id_is_error() {
        let bad = PLAN.replace("{ id = \"U-001\", ", "{ ");
        assert!(matches!(parse_plan(&bad), Err(PlanError::Parse(_))));
    }

    #[test]
    fn new_settings_defaults() {
        let s = parse_plan("wave = 1").unwrap_or_else(|e| panic!("{e:?}")).settings;
        assert_eq!(
            (s.review_fix_tolerance, s.cut_target_lines, s.small_review_lines),
            (20, 100, 40)
        );
    }

    #[test]
    fn new_settings_override() {
        let text = "wave = 1\nsettings = { review_fix_tolerance = 5, cut_target_lines = 80, small_review_lines = 25 }";
        let s = parse_plan(text).unwrap_or_else(|e| panic!("{e:?}")).settings;
        assert_eq!(
            (s.review_fix_tolerance, s.cut_target_lines, s.small_review_lines),
            (5, 80, 25)
        );
    }

    #[test]
    fn unit_needs_field() {
        let text = PLAN.replace("size = 50,", r#"size = 50, needs = '{"os":"windows"}',"#);
        let p = parse_plan(&text).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(p.units[0].needs.as_deref(), Some(r#"{"os":"windows"}"#));
        assert_eq!(p.units[1].needs, None);
    }

    #[test]
    fn unit_size_limit_field() {
        let p = parse_plan(PLAN.replace("size = 50,", "size = 50, size_limit = 120,").as_str())
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(p.units[0].size_limit, Some(120));
        assert_eq!(p.units[1].size_limit, None);
    }

    #[test]
    fn unit_requirements_field_reads_and_is_optional() {
        let text = PLAN.replace("size = 50,", "size = 50, requirements = [\"R-001\"],");
        let p = parse_plan(&text).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(p.units[0].requirements, ["R-001"]);
        assert!(p.units[1].requirements.is_empty());
    }

    #[test]
    fn change_fields_read_and_are_optional() {
        let text = r#"
wave = 1
unit = [
  { id = "U-1", item = "P-1", title = "T", files = [], size = 1, what = "w", kind = "breaking", change = "Dropped x", change_group = "removed" },
  { id = "U-2", item = "P-1", title = "T", files = [], size = 1, what = "w" },
]
"#;
        let p = parse_plan(text).unwrap_or_else(|e| panic!("{e:?}"));
        let u = &p.units[0];
        assert_eq!(
            (u.kind, u.change.as_deref(), u.change_group),
            (
                Some(ChangeKind::Breaking),
                Some("Dropped x"),
                Some(ChangeGroup::Removed)
            )
        );
        let u = &p.units[1];
        assert_eq!((u.kind, u.change.as_deref(), u.change_group), (None, None, None));
    }
}
