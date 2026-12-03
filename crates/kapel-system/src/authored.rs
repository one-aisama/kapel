//! The edit steps that turn a stored system into a rewritten one (R-011, R-136).

use std::fmt;

use crate::edit::Edit;
use crate::system::System;

/// One step of a rewrite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Edit(Edit),
}

/// Why a rewrite is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffError {
    OtherName,
    ChangedDocs,
    ChangedHooks,
    ChangedElements,
    /// Rules, utilities, watchers or counters differ.
    ChangedParts,
}

impl fmt::Display for DiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OtherName => "the name of a system cannot be changed",
            Self::ChangedDocs => "the docs of a system cannot be changed here",
            Self::ChangedHooks => "the hooks of a system cannot be changed here",
            Self::ChangedElements => "the package elements of a system cannot be changed here",
            Self::ChangedParts => "the rules, utilities, watchers and counters of a system cannot be changed here",
        })
    }
}

/// The steps from `was` to `became`; the package version of `became` and the order of kept items are ignored.
/// The order of the steps is their sequence, so a new order of them is a change.
pub fn steps(was: &System, became: &System) -> Result<Vec<Step>, DiffError> {
    if was.name != became.name {
        return Err(DiffError::OtherName);
    }
    if !same_items(&was.package.docs, &became.package.docs) {
        return Err(DiffError::ChangedDocs);
    }
    if !same_items(&was.hooks, &became.hooks) {
        return Err(DiffError::ChangedHooks);
    }
    if !same_items(&was.package.elements, &became.package.elements) {
        return Err(DiffError::ChangedElements);
    }
    let sections = [
        (&was.rules, &became.rules),
        (&was.utilities, &became.utilities),
        (&was.watchers, &became.watchers),
        (&was.counters, &became.counters),
    ];
    if sections.iter().any(|(old, new)| !same_items(old, new)) {
        return Err(DiffError::ChangedParts);
    }
    let mut edits = Vec::new();
    if was.logic != became.logic {
        edits.push(Edit::SetLogic(became.logic.clone()));
    }
    if was.plan_template != became.plan_template {
        edits.push(Edit::SetPlanTemplate(became.plan_template.clone()));
    }
    if was.steps != became.steps {
        edits.push(Edit::SetSteps(became.steps.clone()));
    }
    Ok(edits.into_iter().map(Step::Edit).collect())
}

/// Equal up to order; the items of `was` have unique ids.
fn same_items<T: PartialEq>(was: &[T], became: &[T]) -> bool {
    was.len() == became.len() && was.iter().all(|item| became.contains(item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::apply;
    use kapel_env::package::{DocEntry, Version};
    use serde_json::json;

    fn system() -> System {
        let part = |id: &str| json!({"id": id, "description": "d", "location": "l", "body": "b"});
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
            "counters": [part("count")],
            "hooks": [hook("format"), hook("lint")],
            "package": {"version": 3, "elements": [element("guard"), element("check")], "docs": []},
        });
        serde_json::from_value(value).unwrap_or_else(|e| unreachable!("{e}"))
    }

    #[test]
    fn edit_steps_yield_the_rewritten_system() {
        let mut became = system();
        (became.logic, became.plan_template) = ("new logic".into(), "new template".into());
        became.steps[0].body = "new".into();
        let mut result = system();
        for Step::Edit(edit) in steps(&result, &became).unwrap_or_default() {
            result = apply(&result, &edit).unwrap_or_else(|e| unreachable!("{e:?}"));
        }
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
        refused(|s| s.hooks[0].enabled = false, DiffError::ChangedHooks, "hooks");
        let elements = |s: &mut System| s.package.elements[0].text = "new".into();
        refused(elements, DiffError::ChangedElements, "elements");
        let parts: [fn(&mut System); 4] = [
            |s| s.rules[0].body = "new".into(),
            |s| s.utilities.clear(),
            |s| s.watchers[0].body = "new".into(),
            |s| s.counters.clear(),
        ];
        for change in parts {
            refused(change, DiffError::ChangedParts, "rules");
        }
    }
}
