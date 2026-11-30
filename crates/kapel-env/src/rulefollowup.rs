//! What follows a violated text rule: a plan item to make it a guard or check, or a clarification (R-087).

use kapel_plan::Item;
use serde_json::json;

use crate::devicecheck::EnvEvent;
use crate::violation::Violation;

/// The start of the title of a conversion item; the rule follows it.
pub const CONVERT_TITLE_PREFIX: &str = "convert the rule to a guard or check: ";

/// The event kind of a clarified rule.
pub const RULE_CLARIFIED: &str = "rule_clarified";

/// Whether the rule can be checked mechanically; the center decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checkability {
    Mechanical,
    NotMechanical { clarified_text: String, reason: String },
}

/// The step after a violation.
#[derive(Debug, Clone, PartialEq)]
pub enum FollowUp {
    AddItem(Item),
    AlreadyPlanned { item: String },
    ClarifyRule(EnvEvent),
}

/// Why no follow-up can be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowUpError {
    BlankNewId,
    UsedNewId,
    BlankClarifiedText,
    BlankReason,
}

/// The flag of each plan item says it is still open. The violation record itself is written
/// by the caller from `Violation::event` in every case.
pub fn follow_up(
    violation: &Violation,
    how: &Checkability,
    plan_items: &[(Item, bool)],
    new_id: &str,
    wave: u32,
) -> Result<FollowUp, FollowUpError> {
    let rule = violation.rule();
    if let Checkability::NotMechanical { clarified_text, reason } = how {
        if clarified_text.trim().is_empty() {
            return Err(FollowUpError::BlankClarifiedText);
        }
        if reason.trim().is_empty() {
            return Err(FollowUpError::BlankReason);
        }
        return Ok(FollowUp::ClarifyRule(EnvEvent {
            kind: RULE_CLARIFIED.into(),
            device: String::new(),
            package_version: None,
            data: json!({ "rule": rule, "clarified_text": clarified_text, "reason": reason }),
        }));
    }
    let title = format!("{CONVERT_TITLE_PREFIX}{rule}");
    let planned = plan_items
        .iter()
        .find(|(item, open)| *open && item.title == title && item.parent.iter().any(|p| p == rule));
    if let Some((item, _)) = planned {
        return Ok(FollowUp::AlreadyPlanned { item: item.id.clone() });
    }
    if new_id.trim().is_empty() {
        return Err(FollowUpError::BlankNewId);
    }
    if plan_items.iter().any(|(item, _)| item.id == new_id) {
        return Err(FollowUpError::UsedNewId);
    }
    Ok(FollowUp::AddItem(Item {
        id: new_id.to_string(),
        title,
        parent: vec![rule.to_string()],
        wave,
        unclear: false,
        view: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::violation::{FoundBy, RULE_VIOLATED, ViolationError};

    fn violation() -> Result<Violation, ViolationError> {
        Violation::new("R-001", "a.rs", "agent", FoundBy::Review)
    }

    fn item(id: &str) -> Item {
        Item {
            id: id.into(),
            title: format!("{CONVERT_TITLE_PREFIX}R-001"),
            parent: vec!["R-001".into()],
            wave: 3,
            unclear: false,
            view: false,
        }
    }

    fn mechanical(plan: &[(Item, bool)], new_id: &str) -> Result<FollowUp, FollowUpError> {
        let v = violation().map_err(|_| FollowUpError::BlankReason)?;
        follow_up(&v, &Checkability::Mechanical, plan, new_id, 3)
    }

    #[test]
    fn recorded_violation_gives_an_item_whose_parent_is_the_rule() {
        assert_eq!(violation().map(|v| v.event().kind), Ok(RULE_VIOLATED.to_string()));
        assert_eq!(mechanical(&[], "P-001"), Ok(FollowUp::AddItem(item("P-001"))));
    }

    #[test]
    fn only_an_open_item_with_the_title_and_parent_counts() {
        let planned = Ok(FollowUp::AlreadyPlanned { item: "P-001".into() });
        assert_eq!(mechanical(&[(item("P-001"), true)], "P-002"), planned);
        let added = Ok(FollowUp::AddItem(item("P-002")));
        assert_eq!(mechanical(&[(item("P-001"), false)], "P-002"), added);
        let mut other_title = item("P-001");
        other_title.title = "another".into();
        assert_eq!(mechanical(&[(other_title, true)], "P-002"), added);
        let mut other_parent = item("P-001");
        other_parent.parent = vec!["R-002".into()];
        assert_eq!(mechanical(&[(other_parent, true)], "P-002"), added);
    }

    #[test]
    fn not_mechanical_gives_the_record_and_no_item() {
        let how = Checkability::NotMechanical {
            clarified_text: "new text".into(),
            reason: "needs judgement".into(),
        };
        let got = violation().map(|v| (v.event().kind, follow_up(&v, &how, &[], "", 3)));
        let record = EnvEvent {
            kind: "rule_clarified".into(),
            device: String::new(),
            package_version: None,
            data: json!({ "rule": "R-001", "clarified_text": "new text", "reason": "needs judgement" }),
        };
        assert_eq!(got, Ok((RULE_VIOLATED.to_string(), Ok(FollowUp::ClarifyRule(record)))));
    }

    #[test]
    fn each_error() {
        assert_eq!(mechanical(&[], ""), Err(FollowUpError::BlankNewId));
        assert_eq!(mechanical(&[], " \t"), Err(FollowUpError::BlankNewId));
        let used = [(item("P-001"), false)];
        assert_eq!(mechanical(&used, "P-001"), Err(FollowUpError::UsedNewId));
        let cases = [
            (" ", "why", FollowUpError::BlankClarifiedText),
            ("text", " ", FollowUpError::BlankReason),
        ];
        for (text, why, error) in cases {
            let how = Checkability::NotMechanical {
                clarified_text: text.into(),
                reason: why.into(),
            };
            let got = violation().map(|v| follow_up(&v, &how, &[], "P-001", 3));
            assert_eq!(got, Ok(Err(error)));
        }
    }
}
