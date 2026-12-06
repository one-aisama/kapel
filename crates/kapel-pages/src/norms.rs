//! The norms of a project's Norms page: what holds each clause, why one is off, and the counts by group (R-143).

use std::collections::BTreeMap;

use kapel_core::pages::Refusal;
use kapel_env::class::{Element, ElementKind};
use kapel_env::declared::Value;
use kapel_env::normmark::{Mark, mark_norms, switch_of};
use kapel_journal::Recorded;
use kapel_link::{
    ClauseHolder, ClauseMark, DeclaredGroup, DeclaredRow, GroupClauses, HolderKind, Norm, NormClause, SettingLevel,
};
use kapel_project::projectsystem::current_system;
use kapel_wire::systemword::systems_from_journal;

fn is_off(value: &str) -> bool {
    matches!(value, "off" | "none")
}

fn holder(element: &Element) -> Option<ClauseHolder> {
    if element.kind.is_declaration() {
        return None;
    }
    let kind = match element.kind {
        ElementKind::Check => HolderKind::Check,
        ElementKind::Guard => HolderKind::Guard,
        ElementKind::Rule => HolderKind::Rule,
        _ => return None,
    };
    let id = element.id.clone();
    Some(ClauseHolder { kind, id })
}

/// Why these holders are off: the latest change that switched off one of their settings, at the level
/// of the value in force; without such a change the reason of an off default, else the element is disabled.
fn off_reason(holders: &[&Element], rows: &[&DeclaredRow]) -> String {
    let switched: Vec<&DeclaredRow> = holders
        .iter()
        .filter_map(|element| switch_of(element))
        .filter_map(|name| rows.iter().find(|row| row.name == name).copied())
        .filter(|row| is_off(&row.value))
        .collect();
    let changes = switched.iter().flat_map(|row| {
        let level = if row.is_default {
            SettingLevel::System
        } else {
            SettingLevel::Project
        };
        let own = row.history.iter().filter(move |change| change.level == level);
        own.filter(|change| is_off(&change.became) && !is_off(&change.was))
    });
    if let Some(change) = changes.max_by_key(|change| change.at_ms) {
        return change.why.clone();
    }
    let default = switched.iter().find(|row| row.is_default);
    default.map_or_else(
        || "disabled in the system".to_string(),
        |row| row.default_reason.clone(),
    )
}

/// The norms of the project's system with the mark of each clause, and the clause counts of each
/// setting group; `values` are the effective settings and `groups` their rows with history.
pub fn marked(
    events: &[Recorded],
    project: &str,
    values: &BTreeMap<String, Value>,
    groups: &[DeclaredGroup],
) -> Result<(Vec<Norm>, Vec<GroupClauses>), Refusal> {
    let Some(name) = current_system(project, events) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let store = systems_from_journal(events).map_err(|e| Refusal::Refused(format!("{e:?}")))?;
    let Some(entry) = store.get(&name) else {
        return Err(Refusal::Refused(format!("no system {name}")));
    };
    let marks = mark_norms(&entry.system().package, values);
    let rows: Vec<&DeclaredRow> = groups.iter().flat_map(|group| &group.rows).collect();
    let norms = marks.norms.into_iter().map(|(norm, marks)| {
        let clauses = norm.clauses.into_iter().zip(marks).map(|(clause, mark)| NormClause {
            id: clause.id,
            title: clause.title,
            mark: match mark {
                Mark::Held(on) => ClauseMark::Held {
                    holders: on.into_iter().filter_map(holder).collect(),
                },
                Mark::Off(off) => ClauseMark::Off {
                    reason: off_reason(&off, &rows),
                },
                Mark::TextOnly => ClauseMark::TextOnly,
                Mark::Gap => ClauseMark::Gap,
            },
        });
        Norm {
            clauses: clauses.collect(),
            name: norm.name,
            version: norm.version,
        }
    });
    let norms = norms.collect();
    let count = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    let counts = marks.groups.into_iter().filter_map(|(group, found)| {
        Some(GroupClauses {
            group: group?,
            held_by_checks: count(found.held_by_checks),
            switched_off: count(found.off),
        })
    });
    Ok((norms, counts.collect()))
}
