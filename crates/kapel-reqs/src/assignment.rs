//! The assignment of the project review by a fresh read-only agent before the baseline version (R-027).

use std::fmt;

use kapel_gate::review::REVIEW_QUESTION;
use kapel_gate::reviewban::allowed_tools;
/// The check of a reviewer tool list: the error names the write tools it holds.
pub use kapel_gate::reviewban::check_reviewer_tools;

/// What the reviewer is given: the task text and the tool set of its session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    pub text: String,
    /// The offered tools without the write tools: the write ban lives here.
    pub tools: Vec<String>,
}

/// The document that is empty, so there is nothing to review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyDocument {
    Requirements,
    Structure,
}

impl fmt::Display for EmptyDocument {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Requirements => "requirements",
            Self::Structure => "structure",
        };
        write!(out, "the {name} text is empty: nothing to review")
    }
}

impl std::error::Error for EmptyDocument {}

/// The review conditions: the question, the style ban and the write ban, one per line.
pub fn review_conditions() -> String {
    format!("{REVIEW_QUESTION}\nDo not touch style.\nYou have no write permission.")
}

/// Builds the assignment; a blank document is refused.
pub fn assignment(requirements: &str, structure: &str, tools: &[String]) -> Result<Assignment, EmptyDocument> {
    if requirements.trim().is_empty() {
        return Err(EmptyDocument::Requirements);
    }
    if structure.trim().is_empty() {
        return Err(EmptyDocument::Structure);
    }
    let text = format!(
        "Review the requirements and the structure of the project before the baseline version.\n\
         {}\n\n\
         Requirements:\n{requirements}\n\n\
         Structure:\n{structure}\n",
        review_conditions()
    );
    Ok(Assignment {
        text,
        tools: allowed_tools(tools),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUIREMENTS: &str = "### R-001 The thing works";
    const STRUCTURE: &str = "One program and one journal.";

    fn tools(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn the_text_has_the_question_the_style_condition_and_the_ban() {
        let text = assignment(REQUIREMENTS, STRUCTURE, &[]).map(|a| a.text);
        let has = |part| text.as_ref().is_ok_and(|text| text.contains(part));
        assert!(has(REVIEW_QUESTION), "{text:?}");
        assert!(has("Do not touch style."), "{text:?}");
        assert!(has("You have no write permission."), "{text:?}");
    }

    #[test]
    fn the_text_holds_both_documents() {
        let text = assignment(REQUIREMENTS, STRUCTURE, &[]).map(|a| a.text);
        let has = |part| text.as_ref().is_ok_and(|text| text.contains(part));
        assert!(has(REQUIREMENTS), "{text:?}");
        assert!(has(STRUCTURE), "{text:?}");
    }

    #[test]
    fn write_tools_are_removed_from_the_assignment_and_refused() {
        let offered = tools(&["Read", "Edit", "Grep", "Write", "NotebookEdit"]);
        let made = assignment(REQUIREMENTS, STRUCTURE, &offered).map(|a| a.tools);
        assert_eq!(made, Ok(tools(&["Read", "Grep"])));
        assert_eq!(
            check_reviewer_tools(&offered),
            Err(tools(&["Edit", "Write", "NotebookEdit"]))
        );
    }

    #[test]
    fn an_empty_document_is_refused_and_named() {
        assert_eq!(assignment(" \n", STRUCTURE, &[]), Err(EmptyDocument::Requirements));
        assert_eq!(assignment(REQUIREMENTS, "", &[]), Err(EmptyDocument::Structure));
    }
}
