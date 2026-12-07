//! The edit steps that turn a stored system into a rewritten one (R-011, R-136).

use std::fmt;

use kapel_env::change::Change;
use kapel_env::class::Element;

use crate::edit::{Edit, Section};
use crate::system::System;

/// One step of a rewrite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Edit(Edit),
    Guard { id: String, change: Change },
    AddGuard(Element),
}

/// Why a rewrite is refused; element variants carry the element id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffError {
    OtherName,
    ChangedDocs,
    RemovedElement(String),
    ChangedTopic(String),
    ChangedKind(String),
}

impl fmt::Display for DiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OtherName => write!(f, "the name of a system cannot be changed"),
            Self::ChangedDocs => write!(f, "the docs of a system cannot be changed here"),
            Self::RemovedElement(id) => write!(f, "element {id} cannot be removed"),
            Self::ChangedTopic(id) => write!(f, "the topic of element {id} cannot be changed"),
            Self::ChangedKind(id) => write!(f, "the kind of element {id} cannot be changed"),
        }
    }
}

/// The steps from `was` to `became`, element steps after the edit steps; the package version of `became` and the order of kept items are ignored.
/// The order of the steps is their sequence, so a new order of them is a change.
/// Removals of parts come first and puts last, so an id may move between sections.
pub fn steps(was: &System, became: &System) -> Result<Vec<Step>, DiffError> {
    if was.name != became.name {
        return Err(DiffError::OtherName);
    }
    if !same_items(&was.package.docs, &became.package.docs) {
        return Err(DiffError::ChangedDocs);
    }
    let guards = element_steps(&was.package.elements, &became.package.elements)?;
    let (mut edits, mut puts) = (Vec::new(), Vec::new());
    for (section, old, new) in [
        (Section::Rules, &was.rules, &became.rules),
        (Section::Utilities, &was.utilities, &became.utilities),
        (Section::Watchers, &was.watchers, &became.watchers),
        (Section::Counters, &was.counters, &became.counters),
    ] {
        let gone = old.iter().filter(|o| new.iter().all(|n| n.id != o.id));
        edits.extend(gone.map(|o| Edit::RemovePart {
            section,
            id: o.id.clone(),
        }));
        let fresh = new.iter().filter(|n| !old.contains(n)).cloned();
        puts.extend(fresh.map(|part| Edit::PutPart { section, part }));
    }
    let gone = was
        .hooks
        .iter()
        .filter(|o| became.hooks.iter().all(|n| n.part.id != o.part.id));
    edits.extend(gone.map(|o| Edit::RemoveHook { id: o.part.id.clone() }));
    let fresh = became.hooks.iter().filter(|n| !was.hooks.contains(n));
    puts.extend(fresh.cloned().map(Edit::PutHook));
    if was.logic != became.logic {
        edits.push(Edit::SetLogic(became.logic.clone()));
    }
    if was.plan_template != became.plan_template {
        edits.push(Edit::SetPlanTemplate(became.plan_template.clone()));
    }
    if was.steps != became.steps {
        edits.push(Edit::SetSteps(became.steps.clone()));
    }
    let edits = edits.into_iter().chain(puts).map(Step::Edit);
    Ok(edits.chain(guards).collect())
}

/// The steps for the package elements, matched by id; an element is never removed.
fn element_steps(was: &[Element], became: &[Element]) -> Result<Vec<Step>, DiffError> {
    if let Some(old) = was.iter().find(|o| became.iter().all(|n| n.id != o.id)) {
        return Err(DiffError::RemovedElement(old.id.clone()));
    }
    let mut steps = Vec::new();
    for new in became {
        let Some(old) = was.iter().find(|o| o.id == new.id) else {
            steps.push(Step::AddGuard(new.clone()));
            continue;
        };
        if old.topic != new.topic {
            return Err(DiffError::ChangedTopic(new.id.clone()));
        }
        if old.kind != new.kind {
            return Err(DiffError::ChangedKind(new.id.clone()));
        }
        let text = (old.text != new.text).then(|| Change::Edit {
            new_text: new.text.clone(),
        });
        let switched = (old.enabled != new.enabled).then_some(if new.enabled {
            Change::SwitchOn
        } else {
            Change::SwitchOff
        });
        let class = (old.class != new.class).then_some(Change::SetClass(new.class));
        let changes = [text, switched, class].into_iter().flatten();
        steps.extend(changes.map(|change| Step::Guard {
            id: new.id.clone(),
            change,
        }));
    }
    Ok(steps)
}

/// Equal up to order; the items of `was` have unique ids.
fn same_items<T: PartialEq>(was: &[T], became: &[T]) -> bool {
    was.len() == became.len() && was.iter().all(|item| became.contains(item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::apply;
    use kapel_env::class::{Class, ElementKind, Topic};
    use kapel_env::package::{DocEntry, Version};
    use serde_json::json;

    fn system() -> System {
        let part = |id: &str| json!({"id": id, "description": "d", "location": "l", "body": "b"});
        let counter = |id: &str| {
            let mut counter = part(id);
            counter["body"] = json!("threshold = 1\naction = \"a\"\nevent = \"e\"\nwindow_days = 0");
            counter
        };
        let hook = |id: &str| {
            json!({"part": part(id), "moment": "after_action", "action": "change_file",
                "enabled": true, "class": "quality", "topic": "other"})
        };
        let element = |id: &str| {
            json!({"id": id, "kind": "guard", "class": "quality", "topic": "other",
                "enabled": true, "text": "t"})
        };
        let value = json!({
            "name": "web", "logic": "logic", "plan_template": "template",
            "steps": [part("build")],
            "rules": [part("english"), part("short")],
            "utilities": [part("tool")],
            "watchers": [part("watch")],
            "counters": [counter("count")],
            "hooks": [hook("format"), hook("lint")],
            "package": {"version": 3, "elements": [element("guard"), element("check")], "docs": []},
        });
        serde_json::from_value(value).unwrap_or_else(|e| unreachable!("{e}"))
    }

    #[test]
    fn edit_steps_yield_the_rewritten_system() {
        let mut became = system();
        (became.logic, became.plan_template) = ("new logic".into(), "new template".into());
        // "short" moves to the steps, "build" to the rules, "tool" to the watchers.
        became.steps = vec![became.rules.remove(1)];
        became.rules[0].body = "new".into();
        became.rules.extend(system().steps);
        became.watchers = std::mem::take(&mut became.utilities);
        became.counters.push(became.counters[0].clone());
        became.counters[1].id = "added".into();
        let mut result = system();
        for step in steps(&result, &became).unwrap_or_default() {
            let Step::Edit(edit) = step else { unreachable!() };
            result = apply(&result, &edit).unwrap_or_else(|e| unreachable!("{e:?}"));
        }
        assert_eq!(result, became);
    }

    #[test]
    fn added_changed_and_removed_hooks_become_steps() {
        let mut became = system();
        // "format" leaves the hooks and its id moves to the rules; "lint" changes and goes last.
        let mut format = became.hooks.remove(0);
        became.rules.push(format.part.clone());
        became.hooks[0].enabled = false;
        format.part.id = "added".into();
        became.hooks.insert(0, format);
        let mut result = system();
        for step in steps(&result, &became).unwrap_or_default() {
            let Step::Edit(edit) = step else { unreachable!() };
            result = apply(&result, &edit).unwrap_or_else(|e| unreachable!("{e:?}"));
        }
        became.hooks.reverse();
        assert_eq!(result, became);
    }

    #[test]
    fn order_of_kept_items_and_version_are_not_a_change() {
        let mut became = system();
        became.rules.reverse();
        became.hooks.reverse();
        became.package.elements.reverse();
        became.package.version = Version(9);
        assert_eq!(steps(&system(), &became), Ok(vec![]));
    }

    #[test]
    fn each_refusal_says_why() {
        let refused = |change: fn(&mut System), error: DiffError, word: &str| {
            let mut became = system();
            change(&mut became);
            assert!(error.to_string().contains(word));
            assert_eq!(steps(&system(), &became), Err(error));
        };
        refused(|s| s.name = "other".into(), DiffError::OtherName, "name");
        let docs = |s: &mut System| {
            s.package.docs.push(DocEntry {
                id: "d".into(),
                path: "a.md".into(),
            });
        };
        refused(docs, DiffError::ChangedDocs, "docs");
        let id = || "guard".to_string();
        let removed = |s: &mut System| {
            s.package.elements.remove(0);
        };
        refused(removed, DiffError::RemovedElement(id()), "removed");
        let topic = |s: &mut System| s.package.elements[0].topic = Topic::Secrets;
        refused(topic, DiffError::ChangedTopic(id()), "topic");
        let kind = |s: &mut System| s.package.elements[0].kind = ElementKind::Check;
        refused(kind, DiffError::ChangedKind(id()), "kind");
    }

    #[test]
    fn element_steps_follow_the_edit_steps() {
        let mut became = system();
        became.logic = "new logic".into();
        let changed = &mut became.package.elements[0];
        (changed.text, changed.enabled, changed.class) = ("new".into(), false, Class::Security);
        let mut added = changed.clone();
        added.id = "added".into();
        became.package.elements.push(added.clone());
        let guard = |change| Step::Guard {
            id: "guard".into(),
            change,
        };
        let new_text = "new".into();
        let expected = vec![
            Step::Edit(Edit::SetLogic("new logic".into())),
            guard(Change::Edit { new_text }),
            guard(Change::SwitchOff),
            guard(Change::SetClass(Class::Security)),
            Step::AddGuard(added),
        ];
        assert_eq!(steps(&system(), &became), Ok(expected));
        let mut off = system();
        off.package.elements[0].enabled = false;
        assert_eq!(steps(&off, &system()), Ok(vec![guard(Change::SwitchOn)]));
    }
}
