//! The retelling to the owner, confirmed only by the owner's word (R-023).

use kapel_word::{OwnerWord, Verdict, WordKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What the agent told back to the owner; each new version gets a new number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retelling {
    pub number: u32,
    pub text: String,
    /// The points still to settle; a sound version holds at most one.
    #[serde(default)]
    pub open: Vec<OpenPoint>,
}

/// A point still to settle, asked in the same item as the retelling (R-111).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPoint {
    pub question: String,
    pub options: Vec<String>,
}

impl Retelling {
    /// The subject target under which the owner's word on this retelling is recorded:
    /// `retelling-<number>@<SHA-256 of the text>`, over its bytes as stored, so a changed
    /// text, whitespace included, needs a new yes.
    pub fn target(&self) -> String {
        format!("retelling-{}@{:x}", self.number, Sha256::digest(&self.text))
    }

    /// Why the open points cannot be asked, if they cannot: one point per version, with two
    /// non-blank options; the others wait for the next version.
    pub fn problem(&self) -> Option<String> {
        if self.open.len() > 1 {
            return Some(format!("{} open points, at most one per version", self.open.len()));
        }
        let point = self.open.first()?;
        let sound = point.options.len() == 2 && point.options.iter().all(|option| !option.trim().is_empty());
        (!sound).then(|| format!("the open point {:?} needs two non-blank options", point.question))
    }

    /// The answer options of the owner's item: those of the open point and `No`, else `Yes`
    /// and `No`.
    pub fn item_options(&self) -> Vec<String> {
        let mut options = match self.open.first() {
            Some(point) => point.options.clone(),
            None => vec!["Yes".into()],
        };
        options.push("No".into());
        options
    }

    /// The title of the owner's item: the text, with the open question if the text lacks it.
    pub fn item_title(&self) -> String {
        match self.open.first() {
            Some(point) if !self.text.contains(&point.question) => {
                format!("{}\nStill to settle: {}", self.text, point.question)
            }
            _ => self.text.clone(),
        }
    }
}

/// Whether the latest view word on the current [`Retelling::target`] says yes; `words` are
/// in journal order. A blank text is never confirmed.
pub fn confirmed(project: &str, retelling: &Retelling, words: &[OwnerWord]) -> bool {
    if retelling.text.trim().is_empty() {
        return false;
    }
    let target = retelling.target();
    words
        .iter()
        .rev()
        .find(|word| word.kind == WordKind::View && word.subject.project == project && word.subject.target == target)
        .is_some_and(|word| word.verdict == Some(Verdict::Yes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_word::{PlanChange, Subject};

    fn retelling(text: &str) -> Retelling {
        Retelling {
            number: 2,
            text: text.into(),
            open: Vec::new(),
        }
    }

    fn point(question: &str, options: &[&str]) -> OpenPoint {
        OpenPoint {
            question: question.into(),
            options: options.iter().map(|option| (*option).into()).collect(),
        }
    }

    fn with_open(open: Vec<OpenPoint>) -> Retelling {
        Retelling {
            open,
            ..retelling("a todo list")
        }
    }

    fn word(kind: WordKind, project: &str, target: &str, verdict: Verdict) -> OwnerWord {
        OwnerWord {
            kind,
            text: "so be it".into(),
            subject: Subject {
                project: project.into(),
                target: target.into(),
            },
            at_ms: 1,
            verdict: Some(verdict),
            reason: None,
            plan_change: (kind == WordKind::PlanItem).then_some(PlanChange::Defer),
        }
    }

    fn view_on(told: &Retelling, verdict: Verdict) -> OwnerWord {
        word(WordKind::View, "p", &told.target(), verdict)
    }

    fn view(verdict: Verdict) -> OwnerWord {
        view_on(&retelling("a todo list"), verdict)
    }

    #[test]
    fn target_carries_the_number_and_the_digest_of_the_text() {
        // The digest is the output of `sha256sum` on the bytes of the text.
        assert_eq!(
            retelling("a todo list").target(),
            "retelling-2@81603b4838b1bb4576e4f25527c5a8fdaa5391c3809658b241970653b5ecf5dc"
        );
    }

    #[test]
    fn a_yes_on_the_bare_number_is_refused() {
        let bare = word(WordKind::View, "p", "retelling-2", Verdict::Yes);
        assert!(!confirmed("p", &retelling("a todo list"), &[bare]));
    }

    #[test]
    fn a_changed_text_needs_a_new_yes() {
        let old = view(Verdict::Yes);
        for text in ["a shared todo list", "a todo list ", " a todo list", "a todo list\n"] {
            let changed = retelling(text);
            assert!(!confirmed("p", &changed, std::slice::from_ref(&old)), "{text:?}");
            assert!(confirmed(
                "p",
                &changed,
                &[old.clone(), view_on(&changed, Verdict::Yes)]
            ));
        }
    }

    #[test]
    fn the_same_text_under_another_number_needs_its_own_yes() {
        let renumbered = Retelling {
            number: 3,
            ..retelling("a todo list")
        };
        let old = view(Verdict::Yes);
        assert!(!confirmed("p", &renumbered, std::slice::from_ref(&old)));
        assert!(confirmed("p", &renumbered, &[old, view_on(&renumbered, Verdict::Yes)]));
    }

    #[test]
    fn a_later_word_on_an_older_target_changes_nothing() {
        let older = retelling("a list");
        let told = retelling("a todo list");
        for (current, later) in [(Verdict::Yes, Verdict::No), (Verdict::No, Verdict::Yes)] {
            let words = [view(current), view_on(&older, later)];
            assert_eq!(confirmed("p", &told, &words), current == Verdict::Yes);
        }
    }

    #[test]
    fn no_word_does_not_confirm() {
        assert!(!confirmed("p", &retelling("a todo list"), &[]));
    }

    #[test]
    fn a_yes_view_word_confirms_until_a_later_no() {
        let told = retelling("a todo list");
        assert!(confirmed("p", &told, &[view(Verdict::Yes)]));
        assert!(!confirmed("p", &told, &[view(Verdict::Yes), view(Verdict::No)]));
        assert!(confirmed("p", &told, &[view(Verdict::No), view(Verdict::Yes)]));
    }

    #[test]
    fn unrelated_words_do_not_count() {
        let told = retelling("a todo list");
        let target = told.target();
        let unrelated = [
            word(WordKind::Stack, "p", &target, Verdict::Yes),
            word(WordKind::View, "q", &target, Verdict::Yes),
        ];
        for other in unrelated {
            assert!(!confirmed("p", &told, std::slice::from_ref(&other)));
            assert!(confirmed("p", &told, &[view(Verdict::Yes), other]));
        }
    }

    #[test]
    fn blank_text_is_never_confirmed() {
        let blank = retelling(" \n");
        assert!(!confirmed("p", &blank, &[view_on(&blank, Verdict::Yes)]));
    }

    #[test]
    fn nothing_open_asks_yes_or_no_on_the_text() {
        let told = retelling("a todo list");
        assert_eq!(told.problem(), None);
        assert_eq!(told.item_options(), ["Yes", "No"]);
        assert_eq!(told.item_title(), "a todo list");
    }

    #[test]
    fn an_open_point_gives_its_options_and_its_question() {
        let told = with_open(vec![point("Shared or private?", &["Shared", "Private"])]);
        assert_eq!(told.problem(), None);
        assert_eq!(told.item_options(), ["Shared", "Private", "No"]);
        assert_eq!(told.item_title(), "a todo list\nStill to settle: Shared or private?");
        assert_eq!(told.target(), retelling("a todo list").target());
    }

    #[test]
    fn a_question_already_in_the_text_is_not_repeated() {
        let told = with_open(vec![point("todo list", &["a", "b"])]);
        assert_eq!(told.item_title(), "a todo list");
    }

    #[test]
    fn two_points_or_not_two_options_are_a_problem() {
        let sound = point("Which?", &["a", "b"]);
        assert!(with_open(vec![sound.clone(), sound]).problem().is_some());
        let bad: [&[&str]; 4] = [&[], &["a"], &["a", "b", "c"], &["a", " "]];
        for options in bad {
            let told = with_open(vec![point("Which?", options)]);
            assert!(told.problem().is_some(), "{options:?}");
        }
    }

    #[test]
    fn open_points_are_read_and_default_to_none() -> Result<(), serde_json::Error> {
        let bare = serde_json::from_str::<Retelling>(r#"{"number":2,"text":"a todo list"}"#)?;
        assert_eq!(bare, retelling("a todo list"));
        let told = with_open(vec![point("Which?", &["a", "b"])]);
        let json = serde_json::to_string(&told)?;
        assert_eq!(serde_json::from_str::<Retelling>(&json)?, told);
        Ok(())
    }

    #[test]
    fn json_round_trip() -> Result<(), serde_json::Error> {
        let json = serde_json::to_string(&retelling("a todo list"))?;
        assert_eq!(serde_json::from_str::<Retelling>(&json)?, retelling("a todo list"));
        Ok(())
    }
}
