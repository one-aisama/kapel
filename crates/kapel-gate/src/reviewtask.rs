//! Reviewer task with the plan item and parent requirement texts (R-057).

use crate::review::REVIEW_QUESTION;

/// One parent requirement: its id and full text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentText {
    pub id: String,
    pub text: String,
}

/// The plan item has no parent requirement to review against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoParents;

/// Task text for the reviewer: question, unit title, item title, parents in order.
pub fn build_review_task(unit_title: &str, item_title: &str, parents: &[ParentText]) -> Result<String, NoParents> {
    if parents.is_empty() {
        return Err(NoParents);
    }
    let mut task = format!("{REVIEW_QUESTION}\nUnit: {unit_title}\nPlan item: {item_title}\n");
    for p in parents {
        task.push_str(&format!("Parent {}: {}\n", p.id, p.text));
    }
    Ok(task)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent(id: &str, text: &str) -> ParentText {
        ParentText {
            id: id.into(),
            text: text.into(),
        }
    }

    #[test]
    fn task_holds_question_titles_and_parents() {
        let ps = [parent("R-1", "first text"), parent("R-2", "second text")];
        let t = build_review_task("the unit", "the item", &ps).unwrap();
        assert!(t.contains(REVIEW_QUESTION));
        assert!(t.contains("the unit"));
        assert!(t.contains("the item"));
        assert!(t.contains("R-1") && t.contains("first text"));
        assert!(t.contains("R-2") && t.contains("second text"));
    }

    #[test]
    fn empty_parents_refused() {
        assert_eq!(build_review_task("u", "i", &[]), Err(NoParents));
    }

    #[test]
    fn parent_order_kept() {
        let ps = [parent("R-9", "nine"), parent("R-1", "one")];
        let t = build_review_task("u", "i", &ps).unwrap();
        assert!(t.find("R-9").unwrap() < t.find("R-1").unwrap());
    }
}
