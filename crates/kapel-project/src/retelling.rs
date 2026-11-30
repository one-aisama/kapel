//! The retelling to the owner, confirmed only by the owner's word (R-023).

use kapel_word::{OwnerWord, Verdict, WordKind};
use serde::{Deserialize, Serialize};

/// What the agent told back to the owner; each new version gets a new number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retelling {
    pub number: u32,
    pub text: String,
}

impl Retelling {
    /// The subject target under which the owner's word on this retelling is recorded.
    pub fn target(&self) -> String {
        format!("retelling-{}", self.number)
    }
}

/// Whether the latest view word on this retelling says yes; `words` are in journal order.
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

    fn view(verdict: Verdict) -> OwnerWord {
        word(WordKind::View, "p", "retelling-2", verdict)
    }

    #[test]
    fn target_carries_the_number() {
        assert_eq!(retelling("a todo list").target(), "retelling-2");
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
        let unrelated = [
            word(WordKind::Stack, "p", "retelling-2", Verdict::Yes),
            word(WordKind::View, "q", "retelling-2", Verdict::Yes),
            word(WordKind::View, "p", "retelling-1", Verdict::Yes),
        ];
        for other in unrelated {
            assert!(!confirmed("p", &told, std::slice::from_ref(&other)));
            assert!(confirmed("p", &told, &[view(Verdict::Yes), other]));
        }
    }

    #[test]
    fn blank_text_is_never_confirmed() {
        assert!(!confirmed("p", &retelling(" \n"), &[view(Verdict::Yes)]));
    }

    #[test]
    fn json_round_trip() -> Result<(), serde_json::Error> {
        let json = serde_json::to_string(&retelling("a todo list"))?;
        assert_eq!(serde_json::from_str::<Retelling>(&json)?, retelling("a todo list"));
        Ok(())
    }
}
