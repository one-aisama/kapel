//! The state of one creation session's template steps and the messages it waits for (R-109, R-124).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kapel_journal::Recorded;
use kapel_project::template::Step;
use kapel_wire::word::words_from_events;

use crate::host::Host;
use crate::projectfiles::read_local;
use crate::remoteclone::core_git;
use crate::stepnotes::step_note;

/// How many times in all one distinct refusal text is sent.
const TELLINGS: u8 = 3;

/// The number of owner words and owner messages of the project in the events.
pub(crate) fn owner_words(project: &str, events: &[Recorded]) -> usize {
    let words = words_from_events(events);
    let words = words.iter().filter(|word| word.subject.project == project).count();
    let message = |r: &&Recorded| r.event().kind == "owner_message" && r.event().project == project;
    words + events.iter().filter(message).count()
}

#[derive(Clone)]
pub(crate) struct Judged(Vec<(PathBuf, Option<Vec<u8>>)>);

impl Judged {
    pub(crate) fn now(files: impl IntoIterator<Item = PathBuf>) -> Judged {
        let read = |path: PathBuf| {
            let content = std::fs::read(&path).ok();
            (path, content)
        };
        Judged(files.into_iter().map(read).collect())
    }

    pub(crate) fn of_step(folder: &Path, step: Step, tip: &[u8]) -> Option<Judged> {
        let (repo, file) = read_local(folder).ok()?;
        let tip = String::from_utf8_lossy(tip).trim().to_owned();
        if tip.is_empty() {
            return None;
        }
        let template = |name: &str| format!(".kapel/template/{name}.toml");
        let names = match step {
            Step::Description => vec![template("description")],
            Step::Principles => vec![template("principles")],
            Step::Requirements | Step::BaseVersion => vec![file.requirements],
            Step::ViewConfirmation => vec![template("retelling"), file.requirements],
            Step::Stack => vec![template("stack")],
            Step::Structure => vec![template("structure")],
            Step::Skeleton => vec![template("skeleton")],
            Step::Plan => vec![file.plan],
        };
        let held = |name: String| {
            let content = core_git(&repo, &["cat-file", "--filters", &format!("{tip}:{name}")]);
            (repo.join(name), content.ok())
        };
        Some(Judged(names.into_iter().map(held).collect()))
    }

    pub(crate) fn current(&self) -> bool {
        self.0
            .iter()
            .all(|(path, content)| std::fs::read(path).ok() == *content)
    }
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
    /// How many times each refusal or failure text was sent.
    pub(crate) told: HashMap<String, u8>,
    /// The text of the last refusal.
    pub(crate) last: Option<String>,
    pub(crate) judged: Option<Judged>,
    bound: Vec<(String, String, Judged)>,
    /// When a failed reviewer run is tried again by itself.
    pub(crate) retry_at: Option<Instant>,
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

    /// The attempt on `step` at the main tip `tip` is refused with `text`, which is then told.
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
        self.last = Some(text);
        self.again(project, events);
    }

    /// Sends the last refusal with the step note, at most `TELLINGS` times for one text.
    pub(crate) fn again(&mut self, project: &str, events: &[Recorded]) {
        let Some(text) = self.last.clone() else {
            return;
        };
        let times = self.told.entry(text.clone()).or_default();
        if *times < TELLINGS {
            *times += 1;
            let note = step_note(project, events);
            let message = format!("{text}{note}");
            if let Some(judged) = &self.judged {
                self.bound.push((message.clone(), text, judged.clone()));
            }
            self.outbox.push(message);
        }
    }

    pub(crate) fn tell_judged(&mut self, message: String, judged: Judged) {
        self.bound.push((message.clone(), message.clone(), judged));
        self.outbox.push(message);
    }

    fn drop_stale(&mut self, busy: bool) {
        let (bound, told, mut dropped) = (&self.bound, &mut self.told, false);
        self.outbox.retain(|message| {
            let found = bound.iter().rev().find(|(queued, _, _)| queued == message);
            let Some((_, text, _)) = found.filter(|(_, _, judged)| !judged.current()) else {
                return true;
            };
            if let Some(times) = told.get_mut(text) {
                *times = times.saturating_sub(1);
            }
            dropped = true;
            false
        });
        if dropped {
            self.refused = None;
            self.due |= !busy;
        }
    }

    /// The reviewer run on a step failed with `text`: said once, no refused marker, tried again after `pause`.
    pub(crate) fn retry(&mut self, text: String, project: &str, events: &[Recorded], pause: Duration) {
        self.refused = None;
        self.retry_at = Some(Instant::now() + pause);
        if self.told.insert(text.clone(), 1).is_none() {
            let note = step_note(project, events);
            self.outbox.push(format!("{text}{note}"));
        }
    }

    pub(crate) fn busy(&mut self, pause: Duration) {
        self.refused = None;
        self.retry_at = Some(Instant::now() + pause);
    }

    /// The attempt on `step` waits for the owner: the refusal is kept from the session.
    pub(crate) fn held(&mut self, step: Step, tip: Vec<u8>, words: usize) {
        self.refused = Some((step, tip, words));
        self.last = None;
        self.waits(step);
    }

    /// Sends the kept messages as one while the session `number` is open and between turns.
    pub(crate) fn deliver(&mut self, number: &str, host: &Host, attempting: bool) {
        self.drop_stale(attempting || host.talk(number).is_some_and(|talk| talk.busy));
        let idle = || host.talk(number).is_some_and(|talk| talk.open && !talk.busy);
        if !self.outbox.is_empty() && idle() {
            host.send(number, &std::mem::take(&mut self.outbox).join("\n"));
            self.bound.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_words_count_the_words_and_the_messages_of_the_project() -> Result<(), Box<dyn std::error::Error>> {
        use crate::testdir::TestDir;
        use kapel_core::core::Core;
        use kapel_word::{OwnerWord, Subject, WordKind};
        let dir = TestDir::new("kapel-stepmail", "count")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let subject = Subject {
            project: "demo".into(),
            target: "v1".into(),
        };
        let (kind, text, at_ms) = (WordKind::View, "ok".to_string(), 1);
        let word = OwnerWord {
            kind,
            text,
            subject,
            at_ms,
            verdict: None,
            reason: None,
            plan_change: None,
        };
        core.record(kapel_wire::word::word_event(&word))?;
        for project in ["demo", "demo", "other"] {
            let who = serde_json::json!({"role": "owner", "session": "creation-1"});
            let event = serde_json::json!({"seq": 0, "kind": "owner_message", "project": project, "who": who});
            core.record(serde_json::from_value(event)?)?;
        }
        assert_eq!(owner_words("demo", core.events_after(0)), 3);
        assert_eq!(owner_words("other", core.events_after(0)), 1);
        Ok(())
    }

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
        assert_eq!(session.outbox.len(), 4);
        assert_eq!(session.outbox[2], format!("broken{}", step_note("demo", &[])));
        session.not_written("demo", &[], Step::Principles);
        session.waits(Step::Principles);
        assert_eq!(session.outbox.len(), 6);
    }

    #[test]
    fn a_refusal_of_a_changed_file_is_not_delivered() -> Result<(), Box<dyn std::error::Error>> {
        use crate::testdir::TestDir;
        let dir = TestDir::new("kapel-stepmail", "stale")?;
        let file = dir.join("judged");
        std::fs::write(&file, "old")?;
        let mut session = Creation {
            judged: Some(Judged::now([file.clone()])),
            ..Creation::default()
        };
        session.refused(Step::Description, b"a".to_vec(), 0, "broken".into(), "demo", &[]);
        session.outbox.push("kept".into());
        let host = Host::new()?;
        session.deliver("creation-1", &host, false);
        assert_eq!(session.outbox.len(), 2);
        std::fs::write(&file, "new")?;
        session.deliver("creation-1", &host, false);
        assert_eq!(session.outbox, ["kept"]);
        assert!(session.due && session.refused.is_none());
        assert_eq!(session.told["broken"], 0);
        Ok(())
    }

    #[test]
    fn an_unknown_or_busy_session_keeps_its_outbox() -> Result<(), Box<dyn std::error::Error>> {
        use crate::sessiontask::tests::launching_script;
        use crate::testdir::TestDir;
        use kapel_link::ConversationEntry;
        use std::time::{Duration, Instant};

        const DONE: &str = r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}"#;

        let dir = TestDir::new("kapel-stepmail", "busy")?;
        let gate = dir.join("gate");
        let host = Host::new()?;
        let script = format!(
            "serve\non\t\"type\":\"user\"\twait-file\t{}\nthen\tprint\t{DONE}\n",
            gate.display()
        );
        let mut l = launching_script(&script)?;
        l.tag.record.number = "creation-1".into();
        l.tag.unit = String::new();
        host.launch(l)?;
        let mut session = Creation {
            outbox: vec!["one".into(), "two".into()],
            ..Creation::default()
        };
        session.deliver("creation-9", &host, false);
        session.deliver("creation-1", &host, false);
        assert_eq!(session.outbox, ["one", "two"]);
        std::fs::write(&gate, "")?;
        let sent = ConversationEntry::Note {
            text: "one\ntwo".into(),
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        while !host.talk("creation-1").is_some_and(|talk| talk.entries.contains(&sent)) {
            assert!(Instant::now() < deadline, "the messages did not arrive");
            session.deliver("creation-1", &host, false);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(session.outbox.is_empty());
        Ok(())
    }
}
