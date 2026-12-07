//! Edits of one system's parts: a pure change that returns a validated copy (R-012, R-084).

use crate::content::{Hook, Part};
use crate::system::{System, SystemError, check_counter};

/// A section of parts that is edited one part at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Rules,
    Utilities,
    Watchers,
    Counters,
}

/// One change of a system. Guards, checks and docs of the package are not edited here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    SetLogic(String),
    SetPlanTemplate(String),
    SetSteps(Vec<Part>),
    /// Replaces the part with the same id in place, or appends it.
    PutPart {
        section: Section,
        part: Part,
    },
    RemovePart {
        section: Section,
        id: String,
    },
    /// Replaces the hook with the same id in place, or appends it.
    PutHook(Hook),
    RemoveHook {
        id: String,
    },
}

/// Why an edit is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// There is nothing with this id to remove.
    Missing(String),
    NoChange,
    Invalid(SystemError),
}

/// Returns a changed and validated copy; name and version stay as they were.
pub fn apply(system: &System, edit: &Edit) -> Result<System, EditError> {
    let mut changed = system.clone();
    match edit {
        Edit::SetLogic(logic) => changed.logic.clone_from(logic),
        Edit::SetPlanTemplate(template) => changed.plan_template.clone_from(template),
        Edit::SetSteps(steps) => changed.steps.clone_from(steps),
        Edit::PutPart { section, part } => put(parts(&mut changed, *section), part, |p| &p.id),
        Edit::RemovePart { section, id } => remove(parts(&mut changed, *section), id, |p| &p.id)?,
        Edit::PutHook(hook) => put(&mut changed.hooks, hook, |h| &h.part.id),
        Edit::RemoveHook { id } => remove(&mut changed.hooks, id, |h| &h.part.id)?,
    }
    if changed == *system {
        return Err(EditError::NoChange);
    }
    changed.validate().map_err(EditError::Invalid)?;
    // Only new and changed counters, so that an old system can still be edited.
    let mut fresh = changed.counters.iter().filter(|c| !system.counters.contains(c));
    fresh.try_for_each(check_counter).map_err(EditError::Invalid)?;
    Ok(changed)
}

fn parts(system: &mut System, section: Section) -> &mut Vec<Part> {
    match section {
        Section::Rules => &mut system.rules,
        Section::Utilities => &mut system.utilities,
        Section::Watchers => &mut system.watchers,
        Section::Counters => &mut system.counters,
    }
}

fn put<T: Clone>(items: &mut Vec<T>, item: &T, id: fn(&T) -> &String) {
    match items.iter_mut().find(|old| id(old) == id(item)) {
        Some(old) => old.clone_from(item),
        None => items.push(item.clone()),
    }
}

fn remove<T>(items: &mut Vec<T>, wanted: &str, id: fn(&T) -> &String) -> Result<(), EditError> {
    let found = items.iter().position(|item| id(item) == wanted);
    items.remove(found.ok_or_else(|| EditError::Missing(wanted.into()))?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};

    fn part(id: &str, body: &str) -> Part {
        Part {
            id: id.into(),
            description: "d".into(),
            location: "l".into(),
            body: body.into(),
            roles: Vec::new(),
        }
    }

    fn system() -> System {
        System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![part("build", "b")],
            rules: vec![part("english", "b"), part("short", "b")],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(3),
                elements: vec![Element {
                    id: "secrets".into(),
                    kind: ElementKind::Guard,
                    class: Class::Security,
                    topic: Topic::Secrets,
                    enabled: true,
                    text: "no secrets".into(),
                }],
                docs: vec![],
            },
        }
    }

    fn put_rule(id: &str, body: &str) -> Edit {
        Edit::PutPart {
            section: Section::Rules,
            part: part(id, body),
        }
    }

    #[test]
    fn put_replaces_in_place_and_appends_without_touching_the_input() {
        let input = system();
        let replaced = apply(&input, &put_rule("english", "new"));
        let mut expected = system();
        expected.rules[0] = part("english", "new");
        assert_eq!(replaced, Ok(expected));
        let appended = apply(&input, &put_rule("tests", "b"));
        let mut expected = system();
        expected.rules.push(part("tests", "b"));
        assert_eq!(appended, Ok(expected));
        assert_eq!(input, system());
    }

    #[test]
    fn remove_of_a_missing_id_is_refused() {
        let missing = Err(EditError::Missing("english".into()));
        let edit = Edit::RemovePart {
            section: Section::Utilities,
            id: "english".into(),
        };
        assert_eq!(apply(&system(), &edit), missing);
        let edit = Edit::RemoveHook { id: "english".into() };
        assert_eq!(apply(&system(), &edit), missing);
    }

    #[test]
    fn edit_that_changes_nothing_is_refused() {
        for edit in [put_rule("english", "b"), Edit::SetLogic("build in steps".into())] {
            assert_eq!(apply(&system(), &edit), Err(EditError::NoChange));
        }
    }

    #[test]
    fn a_counter_needs_a_threshold_and_an_action() {
        let put = |body: &str| {
            let edit = Edit::PutPart {
                section: Section::Counters,
                part: part("fails", body),
            };
            apply(&system(), &edit)
        };
        let error = SystemError::Counter {
            id: "fails".into(),
            reason: "counter has no action at its threshold".into(),
        };
        let counted = "threshold = 3\nevent = \"gate\"\nwindow_days = 0";
        assert_eq!(put(counted), Err(EditError::Invalid(error)));
        assert!(put(&format!("{counted}\naction = \"cut\"")).is_ok());
    }

    #[test]
    fn id_of_another_section_is_refused() {
        let error = EditError::Invalid(SystemError::DuplicateId("build".into()));
        assert_eq!(apply(&system(), &put_rule("build", "b")), Err(error));
    }
}
