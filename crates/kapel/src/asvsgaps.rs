//! Application security level of a project: which requirements a security rule holds and which stay open.

use std::collections::BTreeMap;

use kapel_env::class::Element;
use kapel_env::declared::Value;
use kapel_env::normmark::{Mark, mark_norms};
use kapel_journal::Recorded;
use kapel_project::projectsystem::current_system;
use kapel_wire::declaredvalue::effective_settings;
use kapel_wire::systemword::systems_from_journal;

const LEVEL_SETTING: &str = "asvs_level";

/// The application security level in force for the project (R-158), then the requirements of the level
/// that rules of its system hold and the open ones by chapter; empty without a system.
pub(crate) fn security_level_note(project: &str, events: &[Recorded]) -> String {
    let Ok(settings) = effective_settings(events, project) else {
        return String::new();
    };
    let current = settings.into_iter().map(|e| e.setting);
    let values: BTreeMap<String, Value> = current.map(|s| (s.declaration.name, s.current)).collect();
    let level = match values.get(LEVEL_SETTING) {
        Some(Value::Text(text)) => text.as_str(),
        _ => "none",
    };
    let note = format!("\napplication security level: {level}\n");
    let Ok(level) = level.parse::<u32>() else {
        return note;
    };
    let name = current_system(project, events).unwrap_or_default();
    let store = systems_from_journal(events).ok();
    let Some(entry) = store.as_ref().and_then(|store| store.get(&name)) else {
        return note;
    };
    note + &requirements(level, &mark_norms(&entry.system().package, &values).norms)
}

fn requirements(level: u32, norms: &[(kapel_env::norms::Norm, Vec<Mark<'_>>)]) -> String {
    let chosen = norms
        .iter()
        .filter(|(norm, _)| norm.level.as_deref() == Some(LEVEL_SETTING));
    let mut held = String::new();
    let mut open: Vec<(String, Vec<&str>)> = Vec::new();
    for (clause, mark) in chosen.flat_map(|(norm, marks)| norm.clauses.iter().zip(marks)) {
        if clause.min_level.is_none_or(|lowest| lowest > level) {
            continue;
        }
        if let Mark::Held(holders) = mark {
            let ids: Vec<&str> = holders.iter().map(|e: &&Element| e.id.as_str()).collect();
            held.push_str(&format!("held: {} by {}\n", clause.id, ids.join(", ")));
            continue;
        }
        let number = clause.id.split('.').next().unwrap_or_default();
        let title = clause.title.split(':').next().unwrap_or_default();
        let chapter = format!("{number} {title}");
        match open.iter_mut().find(|(name, _)| *name == chapter) {
            Some((_, ids)) => ids.push(&clause.id),
            None => open.push((chapter, vec![&clause.id])),
        }
    }
    let open = open
        .into_iter()
        .map(|(chapter, ids)| format!("open in {chapter}: {}\n", ids.join(", ")));
    held + &open.collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::class::ElementKind;
    use kapel_env::norms::{Norm, parse_norm};
    use kapel_env::package::Package;

    fn shipped() -> Result<(Package, Norm), String> {
        let package = crate::wire_register::default_package()?;
        let element = package.elements.iter().find(|e| e.id == "norm-owasp-asvs");
        let norm = parse_norm(&element.ok_or("norm missing")?.text).map_err(|e| format!("{e:?}"))?;
        Ok((package, norm))
    }

    fn note_at(level: u32) -> Result<String, String> {
        let (package, _) = shipped()?;
        Ok(requirements(level, &mark_norms(&package, &BTreeMap::new()).norms))
    }

    fn open_ids(note: &str) -> Vec<&str> {
        let lines = note.lines().filter(|line| line.starts_with("open in "));
        let ids = lines.filter_map(|line| line.split_once(": "));
        ids.flat_map(|(_, ids)| ids.split(", ")).collect()
    }

    #[test]
    fn the_norm_declares_every_requirement_with_its_level() -> Result<(), String> {
        let (_, norm) = shipped()?;
        assert_eq!(norm.version, "5.0.0");
        assert_eq!(norm.level.as_deref(), Some(LEVEL_SETTING));
        let count = |level| norm.clauses.iter().filter(|c| c.min_level == Some(level)).count();
        assert_eq!([count(1), count(2), count(3)], [70, 183, 92]);
        assert_eq!(norm.clauses.len(), 345);
        Ok(())
    }

    #[test]
    fn every_element_of_a_clause_is_a_security_rule_of_the_system() -> Result<(), String> {
        let (package, norm) = shipped()?;
        let named: Vec<&String> = norm.clauses.iter().flat_map(|c| &c.elements).collect();
        assert!(!named.is_empty());
        for id in named {
            assert!(id.starts_with("sec-"), "{id}");
            let found = package.elements.iter().find(|e| &e.id == id);
            assert_eq!(found.map(|e| e.kind), Some(ElementKind::Rule), "{id}");
        }
        Ok(())
    }

    #[test]
    fn a_requirement_with_a_rule_is_held_and_one_without_is_open() -> Result<(), String> {
        let note = note_at(1)?;
        assert!(note.contains("held: V1.2.4 by sec-sql\n"), "{note}");
        let open = open_ids(&note);
        assert!(open.contains(&"V1.2.5") && !open.contains(&"V1.2.4"), "{note}");
        assert!(
            note.contains("open in V1 Encoding and Sanitization: V1.2.1, "),
            "{note}"
        );
        Ok(())
    }

    #[test]
    fn a_requirement_whose_rule_is_switched_off_is_open() -> Result<(), String> {
        let (mut package, _) = shipped()?;
        for element in package.elements.iter_mut().filter(|e| e.id == "sec-sql") {
            element.enabled = false;
        }
        let note = requirements(1, &mark_norms(&package, &BTreeMap::new()).norms);
        assert!(
            !note.contains("sec-sql") && open_ids(&note).contains(&"V1.2.4"),
            "{note}"
        );
        Ok(())
    }

    #[test]
    fn a_level_lists_only_the_requirements_up_to_it() -> Result<(), String> {
        let (_, norm) = shipped()?;
        for level in 1..=3 {
            let note = note_at(level)?;
            let held = note.lines().filter_map(|line| line.strip_prefix("held: "));
            let mut listed: Vec<&str> = held.filter_map(|line| line.split(' ').next()).collect();
            listed.extend(open_ids(&note));
            listed.sort_unstable();
            let asked = norm
                .clauses
                .iter()
                .filter(|c| c.min_level.is_some_and(|min| min <= level));
            let mut asked: Vec<&str> = asked.map(|c| c.id.as_str()).collect();
            asked.sort_unstable();
            assert_eq!(listed, asked, "level {level}");
        }
        let (package, _) = shipped()?;
        let values = BTreeMap::from([(LEVEL_SETTING.to_string(), Value::Text("1".into()))]);
        let marks = mark_norms(&package, &values);
        let (norm, marks) = marks
            .norms
            .iter()
            .find(|(n, _)| n.name == "owasp-asvs")
            .ok_or("no marks")?;
        let gaps = norm.clauses.iter().zip(marks).filter(|(_, mark)| **mark == Mark::Gap);
        let levels: Vec<_> = gaps.map(|(clause, _)| clause.min_level).collect();
        assert!(
            !levels.is_empty() && levels.iter().all(|min| *min == Some(1)),
            "{levels:?}"
        );
        Ok(())
    }
}
