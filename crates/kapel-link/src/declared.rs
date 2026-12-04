//! Types of the settings a system declares in the client link: one row per setting, by group (R-144, R-143).

use serde::{Deserialize, Serialize};

/// Class of a declared setting (R-088, R-144).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingClass {
    Security,
    Quality,
}

/// Level a setting was changed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingLevel {
    System,
    Project,
}

/// One change of a declared setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredChange {
    pub was: String,
    pub became: String,
    pub who: String,
    pub at_ms: u64,
    pub why: String,
    pub level: SettingLevel,
}

/// One declared setting as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredRow {
    pub name: String,
    pub group: String,
    pub class: SettingClass,
    pub value: String,
    pub choices: Vec<String>,
    pub is_default: bool,
    pub default_reason: String,
    pub norm: Option<String>,
    pub clause: Option<String>,
    pub history: Vec<DeclaredChange>,
}

/// One group of declared settings with its rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredGroup {
    pub name: String,
    pub rows: Vec<DeclaredRow>,
}

/// Kind of an element that holds a clause of a norm (R-143).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HolderKind {
    Check,
    Guard,
    Rule,
}

/// One element that holds a clause of a norm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClauseHolder {
    pub kind: HolderKind,
    pub id: String,
}

/// The mark of a clause of a norm (R-143).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ClauseMark {
    Held { holders: Vec<ClauseHolder> },
    Off { reason: String },
    TextOnly,
    Gap,
}

/// One clause of a norm as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormClause {
    pub id: String,
    pub title: String,
    pub mark: ClauseMark,
}

/// One norm a system applies, with the clauses it covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Norm {
    pub name: String,
    pub version: String,
    pub clauses: Vec<NormClause>,
}

/// Numbers of the norm clauses of one setting group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupClauses {
    pub group: String,
    pub held_by_checks: u32,
    pub switched_off: u32,
}

/// The Norms page of a project: its declared settings by group and its norms (R-143).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormsPage {
    pub groups: Vec<DeclaredGroup>,
    pub norms: Vec<Norm>,
    pub group_clauses: Vec<GroupClauses>,
}

#[cfg(test)]
mod tests {
    use super::{
        ClauseHolder, ClauseMark, DeclaredChange, DeclaredGroup, DeclaredRow, GroupClauses, HolderKind, Norm,
        NormClause, NormsPage, SettingClass, SettingLevel,
    };

    #[test]
    fn a_group_round_trips_and_refuses_an_unknown_field() -> Result<(), serde_json::Error> {
        let change = DeclaredChange {
            was: "on".to_string(),
            became: "off".to_string(),
            who: "w".to_string(),
            at_ms: 3,
            why: "y".to_string(),
            level: SettingLevel::Project,
        };
        let row = DeclaredRow {
            name: "n".to_string(),
            group: "g".to_string(),
            class: SettingClass::Quality,
            value: "off".to_string(),
            choices: vec!["off".to_string(), "on".to_string()],
            is_default: false,
            default_reason: "r".to_string(),
            norm: Some("m".to_string()),
            clause: Some("c".to_string()),
            history: vec![change],
        };
        let group = DeclaredGroup {
            name: "g".to_string(),
            rows: vec![row],
        };
        let line = serde_json::to_string(&group)?;
        assert_eq!(serde_json::from_str::<DeclaredGroup>(&line)?, group);
        for object in [r#"{"name""#, r#"[{"name""#, r#"[{"was""#] {
            let unknown = line.replacen(object, &object.replace('{', r#"{"x":1,"#), 1);
            assert_ne!(unknown, line);
            assert!(serde_json::from_str::<DeclaredGroup>(&unknown).is_err(), "{unknown}");
        }
        Ok(())
    }

    #[test]
    fn a_norms_page_with_every_mark_round_trips_and_refuses_an_unknown_field() -> Result<(), serde_json::Error> {
        let holder = |kind, id: &str| ClauseHolder {
            kind,
            id: id.to_string(),
        };
        let clause = |id: &str, mark| NormClause {
            id: id.to_string(),
            title: "t".to_string(),
            mark,
        };
        let held = ClauseMark::Held {
            holders: vec![
                holder(HolderKind::Check, "c"),
                holder(HolderKind::Guard, "g"),
                holder(HolderKind::Rule, "r"),
            ],
        };
        let off = ClauseMark::Off {
            reason: "y".to_string(),
        };
        let page = NormsPage {
            groups: Vec::new(),
            norms: vec![Norm {
                name: "n".to_string(),
                version: "1".to_string(),
                clauses: vec![
                    clause("1", held),
                    clause("2", off),
                    clause("3", ClauseMark::TextOnly),
                    clause("4", ClauseMark::Gap),
                ],
            }],
            group_clauses: vec![GroupClauses {
                group: "g".to_string(),
                held_by_checks: 1,
                switched_off: 2,
            }],
        };
        let line = serde_json::to_string(&page)?;
        assert_eq!(serde_json::from_str::<NormsPage>(&line)?, page);
        for object in [
            r#"[{"name""#,
            r#"[{"id""#,
            r#"[{"kind""#,
            r#"{"reason""#,
            r#"[{"group""#,
        ] {
            let unknown = line.replacen(object, &object.replace('{', r#"{"x":1,"#), 1);
            assert_ne!(unknown, line);
            assert!(serde_json::from_str::<NormsPage>(&unknown).is_err(), "{unknown}");
        }
        Ok(())
    }
}
