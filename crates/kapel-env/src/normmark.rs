//! The mark of each clause of a norm and the counts per setting group (R-143).

use std::collections::BTreeMap;

use crate::checkscope::read_scope;
use crate::class::{Element, ElementKind};
use crate::declared::{Value, parse_declaration};
use crate::norms::{Clause, Norm, parse_norm};
use crate::package::Package;

/// What stands behind a clause; the holders are checks, guards and rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark<'a> {
    /// The holders that are on.
    Held(Vec<&'a Element>),
    /// All holders, each switched off.
    Off(Vec<&'a Element>),
    TextOnly,
    /// No holder, though the chosen level asks for the clause.
    Gap,
}

/// Clauses of one setting group.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub held_by_checks: usize,
    pub off: usize,
}

/// Each norm with the marks of its clauses in declaration order, and the counts; the group `None` is "no group".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormMarks<'a> {
    pub norms: Vec<(Norm, Vec<Mark<'a>>)>,
    pub groups: BTreeMap<Option<String>, Count>,
}

/// The setting that the scope of a check names.
pub fn switch_of(element: &Element) -> Option<String> {
    let scope = (element.kind == ElementKind::Check).then(|| read_scope(&element.text).ok());
    scope.flatten().and_then(|s| s.setting)
}

/// True when the element is enabled and its setting is not off or none.
fn is_on(element: &Element, values: &BTreeMap<String, Value>) -> bool {
    let value = switch_of(element).and_then(|name| values.get(&name));
    element.enabled && !matches!(value, Some(Value::Text(t)) if t == "off" || t == "none")
}

/// True when the level chosen by the norm's setting reaches the clause's lowest level.
fn asked(norm: &Norm, clause: &Clause, values: &BTreeMap<String, Value>) -> bool {
    let chosen = norm.level.as_ref().and_then(|name| values.get(name));
    let chosen = match chosen {
        Some(Value::Number(number)) => Some(*number),
        Some(Value::Text(text)) => text.parse().ok(),
        _ => None,
    };
    let lowest = clause.min_level.map(f64::from);
    chosen.zip(lowest).is_some_and(|(level, min)| level >= min)
}

/// The group of the first of these holders that names a setting declared by an enabled element.
fn group_of(package: &Package, holders: &[&Element]) -> Option<String> {
    holders.iter().filter_map(|h| switch_of(h)).find_map(|name| {
        let mut settings = package
            .elements
            .iter()
            .filter(|e| e.enabled && e.kind == ElementKind::Setting);
        let element = settings.find(|e| e.id == name)?;
        parse_declaration(&element.text).ok().map(|d| d.group)
    })
}

/// Marks every clause of every norm of a valid package; `values` are the effective settings.
pub fn mark_norms<'a>(package: &'a Package, values: &BTreeMap<String, Value>) -> NormMarks<'a> {
    let mut marks = NormMarks::default();
    let norms = package.elements.iter().filter(|e| e.kind == ElementKind::Norm);
    for norm in norms.filter_map(|e| parse_norm(&e.text).ok()) {
        let mut clauses = Vec::new();
        for clause in &norm.clauses {
            let (on, off): (Vec<&Element>, Vec<&Element>) = package
                .elements
                .iter()
                .filter(|e| clause.elements.contains(&e.id))
                .filter(|e| !matches!(e.kind, ElementKind::Setting | ElementKind::Norm))
                .partition(|e| is_on(e, values));
            clauses.push(if !on.is_empty() {
                if on.iter().any(|e| e.kind == ElementKind::Check) {
                    marks.groups.entry(group_of(package, &on)).or_default().held_by_checks += 1;
                }
                Mark::Held(on)
            } else if !off.is_empty() {
                marks.groups.entry(group_of(package, &off)).or_default().off += 1;
                Mark::Off(off)
            } else if asked(&norm, clause, values) {
                Mark::Gap
            } else {
                Mark::TextOnly
            });
        }
        marks.norms.push((norm, clauses));
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class::{Class, Topic, create_element};
    use crate::package::Version;

    fn element(id: &str, kind: ElementKind, text: &str) -> Element {
        let made = create_element(id, kind, Topic::Other, Some(Class::Quality), text);
        made.unwrap_or_else(|_| unreachable!())
    }

    /// A package with a norm of one clause with lowest level 2, held by `holders`.
    fn package(holders: &str) -> Package {
        let norm = format!(
            "name = \"n\"\nversion = \"1\"\nlevel = \"level\"\n\
             [[clauses]]\nid = \"c\"\ntitle = \"t\"\nmin_level = 2\nelements = [{holders}]\n"
        );
        let setting = "name = \"lint\"\ngroup = \"code\"\ndomain = \"words\"\ndefault = []\nreason = \"r\"\n";
        let mut elements = vec![
            element("check", ElementKind::Check, "#kapel setting: lint\ntrue\n"),
            element("guard", ElementKind::Guard, "g"),
            element("rule", ElementKind::Rule, "r"),
            element("lint", ElementKind::Setting, setting),
            element("norm", ElementKind::Norm, &norm),
        ];
        elements[2].enabled = false;
        Package {
            version: Version(1),
            elements,
            docs: Vec::new(),
        }
    }

    /// Checks the mark by holder ids, and the only group count as (group, held by checks, off).
    fn assert_marks(
        package: &Package,
        values: &[(&str, Value)],
        expected: &str,
        group: Option<(Option<&str>, usize, usize)>,
    ) {
        let values = values.iter().map(|(name, v)| (name.to_string(), v.clone()));
        let marks = mark_norms(package, &values.collect());
        let found = match &marks.norms[0].1[0] {
            Mark::Held(h) => format!("held {}", h.iter().map(|e| e.id.as_str()).collect::<Vec<_>>().join(" ")),
            Mark::Off(h) => format!("off {}", h.iter().map(|e| e.id.as_str()).collect::<Vec<_>>().join(" ")),
            other => format!("{other:?}"),
        };
        assert_eq!(found, expected);
        let groups = group.map(|(name, held_by_checks, off)| (name.map(String::from), Count { held_by_checks, off }));
        assert_eq!(marks.groups, groups.into_iter().collect());
    }

    #[test]
    fn a_clause_is_held_by_the_holders_that_are_on() {
        let all = package("\"check\", \"guard\", \"rule\"");
        assert_marks(&all, &[], "held check guard", Some((Some("code"), 1, 0)));
        assert_marks(&package("\"guard\""), &[], "held guard", None);
    }

    #[test]
    fn a_switched_off_setting_element_gives_no_group() {
        let mut lint = package("\"check\"");
        lint.elements[3].enabled = false;
        assert_marks(&lint, &[], "held check", Some((None, 1, 0)));
    }

    #[test]
    fn a_clause_is_off_when_all_holders_are_switched_off() {
        let both = package("\"check\", \"rule\"");
        for value in ["off", "none"] {
            let values = [("lint", Value::Text(value.into()))];
            assert_marks(&both, &values, "off check rule", Some((Some("code"), 0, 1)));
        }
        assert_marks(&package("\"rule\""), &[], "off rule", Some((None, 0, 1)));
    }

    #[test]
    fn a_clause_without_a_holder_is_text_only_or_a_gap() {
        let bare = package("");
        for (level, mark) in [(1.0, "TextOnly"), (2.0, "Gap"), (3.0, "Gap")] {
            assert_marks(&bare, &[("level", Value::Number(level))], mark, None);
        }
        assert_marks(&bare, &[("level", Value::Text("2".into()))], "Gap", None);
        assert_marks(&bare, &[], "TextOnly", None);
    }
}
