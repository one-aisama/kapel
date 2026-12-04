//! The state of one creation session's template steps and the messages it waits for (R-109, R-124).

#![allow(dead_code, reason = "the step keeper uses this in a later unit")]

use std::collections::HashSet;

use kapel_journal::Recorded;
use kapel_project::template::Step;
use kapel_wire::word::words_from_events;

use crate::host::Host;
use crate::stepnotes::step_note;

/// The number of owner words of the project in the events.
pub(crate) fn owner_words(project: &str, events: &[Recorded]) -> usize {
    let words = words_from_events(events);
    words.iter().filter(|word| word.subject.project == project).count()
}

/// What is kept for one creation session.
#[derive(Default)]
pub(crate) struct Creation {
    pub(crate) due: bool,
    /// The owner words of the project at the last attempt.
    pub(crate) words: usize,
    pub(crate) noted: Option<Step>,
    pub(crate) waiting: Option<Step>,
    /// The step, the main tip and the number of owner words of the last refused attempt.
    pub(crate) refused: Option<(Step, Vec<u8>, usize)>,
    pub(crate) told: HashSet<String>,
    /// The messages the session has not taken yet.
    pub(crate) outbox: Vec<String>,
}

impl Creation {
    /// The evidence of `step` is not written: the session is told how to write it, once per step.
    pub(crate) fn not_written(&mut self, project: &str, events: &[Recorded], step: Step) {
        if self.noted.replace(step) != Some(step) {
            self.outbox.push(step_note(project, events));
        }
    }

    /// Only the owner's word is missing for `step`: said once per step. The caller raises the inbox item.
    pub(crate) fn waits(&mut self, step: Step) {
        if self.waiting.replace(step) != Some(step) {
            let text = format!("The step \"{}\" waits for the owner in Notifications.", step.label());
            self.outbox.push(text);
        }
    }

    /// The attempt on `step` at the main tip `tip` is refused with `text`; the same text is said only once.
    pub(crate) fn refused(
        &mut self,
        step: Step,
        tip: Vec<u8>,
        words: usize,
        text: String,
        project: &str,
        events: &[Recorded],
    ) {
        self.refused = Some((step, tip, words));
        if self.told.insert(text.clone()) {
            let note = step_note(project, events);
            self.outbox.push(format!("{text}{note}"));
        }
    }

    /// Sends the kept messages as one while the session `number` is open and between turns.
    pub(crate) fn deliver(&mut self, number: &str, host: &Host) {
        let idle = || host.talk(number).is_some_and(|talk| talk.open && !talk.busy);
        if !self.outbox.is_empty() && idle() {
            host.send(number, &std::mem::take(&mut self.outbox).join("\n"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_message_is_kept_once_on_repeated_outcomes() {
        let mut session = Creation::default();
        let step = Step::Description;
        for _ in 0..2 {
            session.not_written("demo", &[], step);
        }
        assert_eq!(session.outbox, [step_note("demo", &[])]);
        for _ in 0..2 {
            session.waits(step);
        }
        assert_eq!(session.outbox.len(), 2);
        assert!(session.outbox[1].contains("waits for the owner in Notifications"));
        for tip in [b"a", b"b"] {
            session.refused(step, tip.to_vec(), 1, "broken".into(), "demo", &[]);
        }
        assert_eq!(session.refused, Some((step, b"b".to_vec(), 1)));
        assert_eq!(session.outbox.len(), 3);
        assert_eq!(session.outbox[2], format!("broken{}", step_note("demo", &[])));
        session.not_written("demo", &[], Step::Principles);
        session.waits(Step::Principles);
        assert_eq!(session.outbox.len(), 5);
    }

    #[cfg(unix)]
    #[test]
    fn an_unknown_or_busy_session_keeps_its_outbox() -> Result<(), Box<dyn std::error::Error>> {
        use crate::sessiontask::tests::launching;
        use crate::testdir::TestDir;
        use kapel_link::ConversationEntry;
        use std::time::{Duration, Instant};

        /// A stand-in whose turns end only once the file `$0` is there.
        const GATED: &str = r#"while read -r line; do case "$line" in *'"type":"user"'*)
            while [ ! -e "$0" ]; do sleep 0.01; done
            echo '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}'
        ;; esac; done"#;

        let dir = TestDir::new("kapel-stepmail", "busy")?;
        let gate = dir.join("gate");
        let host = Host::new()?;
        let mut l = launching("sh")?;
        l.tag.record.number = "creation-1".into();
        l.tag.unit = String::new();
        l.args = vec!["-c".into(), GATED.into(), gate.display().to_string()];
        host.launch(l)?;
        let mut session = Creation {
            outbox: vec!["one".into(), "two".into()],
            ..Creation::default()
        };
        session.deliver("creation-9", &host);
        session.deliver("creation-1", &host);
        assert_eq!(session.outbox, ["one", "two"]);
        std::fs::write(&gate, "")?;
        let sent = ConversationEntry::Note {
            text: "one\ntwo".into(),
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        while !host.talk("creation-1").is_some_and(|talk| talk.entries.contains(&sent)) {
            assert!(Instant::now() < deadline, "the messages did not arrive");
            session.deliver("creation-1", &host);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(session.outbox.is_empty());
        Ok(())
    }
}
