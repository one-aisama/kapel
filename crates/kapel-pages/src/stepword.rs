//! The owner's answer to a template step that waits for the word, recorded as an owner word (R-108, R-110, R-124).

use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::{Done, Reply};
use kapel_project::template::Step;
use kapel_wire::word::record_word;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};

/// Records the owner's yes or no to the view or stack step of `project` on `target`; other steps and replies are refused.
pub fn answer_step(
    core: &mut Core,
    project: &str,
    step: Step,
    target: &str,
    reply: &Reply,
    now_ms: u64,
) -> Result<Done, Refusal> {
    if target.trim().is_empty() {
        return Err(Refusal::Refused("the step has no target".into()));
    }
    let kind = match step {
        Step::ViewConfirmation => WordKind::View,
        Step::Stack => WordKind::Stack,
        other => return Err(Refusal::Refused(format!("step {} waits for no word", other.label()))),
    };
    let (text, verdict, reason) = match reply {
        Reply::Yes { text } => (text.clone(), Verdict::Yes, None),
        Reply::No { reason } => (reason.clone(), Verdict::No, Some(reason.clone())),
        _ => return Err(Refusal::Refused("the step takes a yes or a no".into())),
    };
    let subject = Subject {
        project: project.into(),
        target: target.into(),
    };
    let word = OwnerWord::new(kind, text, subject, now_ms, Some(verdict), reason, None)
        .map_err(|e| Refusal::Refused(e.to_string()))?;
    record_word(core, &word).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    let seq = core.events_after(0).last().map(|r| r.event().seq);
    Ok(Done { seq })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_project::retelling::{Retelling, confirmed};
    use kapel_project::stack::StackRecord;
    use kapel_wire::word::words_from_events;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn core(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-stepword-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let core = Core::open(&dir.0.join("j.jsonl"))?;
        Ok((dir, core))
    }

    fn yes() -> Reply {
        Reply::Yes { text: "yes".into() }
    }

    #[test]
    fn a_yes_confirms_the_view_and_a_no_does_not() -> R {
        let (_dir, mut core) = core("view")?;
        let retelling = Retelling {
            number: 1,
            text: "a thing".into(),
            open: Vec::new(),
        };
        let target = retelling.target();
        let done =
            answer_step(&mut core, "p", Step::ViewConfirmation, &target, &yes(), 5).map_err(|e| format!("{e:?}"))?;
        assert!(done.seq.is_some());
        assert!(confirmed("p", &retelling, &words_from_events(core.events_after(0))));
        let no = Reply::No { reason: "wrong".into() };
        answer_step(&mut core, "p", Step::ViewConfirmation, &target, &no, 6).map_err(|e| format!("{e:?}"))?;
        let words = words_from_events(core.events_after(0));
        assert_eq!(words.len(), 2);
        assert!(!confirmed("p", &retelling, &words));
        Ok(())
    }

    #[test]
    fn the_stack_word_is_on_the_stack_target() -> R {
        let (_dir, mut core) = core("stack")?;
        answer_step(&mut core, "p", Step::Stack, StackRecord::target(), &yes(), 5).map_err(|e| format!("{e:?}"))?;
        let words = words_from_events(core.events_after(0));
        assert_eq!(words.len(), 1);
        assert_eq!(
            (words[0].kind, words[0].subject.target.as_str()),
            (WordKind::Stack, "stack")
        );
        Ok(())
    }

    #[test]
    fn other_steps_blank_targets_and_replies_are_refused_without_a_trace() -> R {
        let (_dir, mut core) = core("refused")?;
        let before = core.events_after(0).len();
        let refused = |r: Result<Done, Refusal>| matches!(r, Err(Refusal::Refused(_)));
        let other = answer_step(&mut core, "p", Step::BaseVersion, "t", &yes(), 5);
        assert!(matches!(&other, Err(Refusal::Refused(why)) if why == "step Base version waits for no word"));
        let blank = Reply::Yes { text: " ".into() };
        let unsaid = answer_step(&mut core, "p", Step::Stack, "stack", &blank, 5);
        assert!(matches!(&unsaid, Err(Refusal::Refused(why)) if why == "the word has no text"));
        assert!(refused(answer_step(&mut core, "p", Step::Stack, " ", &yes(), 5)));
        assert!(refused(answer_step(
            &mut core,
            "p",
            Step::Stack,
            "stack",
            &Reply::Allow,
            5
        )));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
