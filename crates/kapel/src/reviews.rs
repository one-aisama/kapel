//! Pending reviews: the gate and the review of a handed-in commit join into the Gated signal (R-050, R-057, R-058).

use std::collections::BTreeMap;
use std::mem::take;
use std::path::Path;
use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_device::card::Os;
use kapel_gate::reviewtask::parse_verdict;
use kapel_gate::steps::Gate;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_wire::buildloop::Signal;
use kapel_wire::reviewfacts::unit_verdict;

use crate::reviewjournal::accepted_hand_in;

/// What every pending review of one project shares.
pub struct ReviewCtx<'a> {
    pub repo: &'a Path,
    pub project: &'a str,
    pub env_version: &'a str,
    pub system: Os,
}

struct Pending {
    commit: String,
    base: String,
    thread: Option<JoinHandle<Gate>>,
    gate: Option<Gate>,
    /// The reviewer's number, whether it passed the commit, and its reasons.
    answer: Option<(String, bool, String)>,
}

/// The pending review of each unit.
#[derive(Default)]
pub struct Reviews {
    pending: BTreeMap<String, Pending>,
}

impl Reviews {
    pub fn handed_in(&mut self, unit: &str, commit: &str, base: &str) {
        let review = Pending {
            commit: commit.to_owned(),
            base: base.to_owned(),
            thread: None,
            gate: None,
            answer: None,
        };
        self.pending.insert(unit.to_owned(), review);
    }

    pub fn waits_for_review(&self, unit: &str) -> bool {
        self.pending.get(unit).is_some_and(|review| review.answer.is_none())
    }

    /// Stores the verdict of the reviewer. No readable answer is never a pass: the unit goes to the center.
    pub fn answer(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        unit: &str,
        reviewer: &str,
        text: Option<&str>,
    ) -> Option<Signal> {
        let review = self.pending.get_mut(unit)?;
        let Some((accepted, reasons)) = text.and_then(parse_verdict) else {
            self.pending.remove(unit);
            return Some(failed(core, ctx, unit, "the reviewer gave no readable verdict"));
        };
        review.answer = Some((reviewer.to_owned(), accepted, reasons));
        None
    }

    /// Moves every pending review as far as the journal and its gate thread allow.
    pub fn advance(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        spawn: &mut dyn FnMut(&str, &str) -> JoinHandle<Gate>,
    ) -> Vec<Signal> {
        let mut signals = Vec::new();
        for (unit, mut review) in take(&mut self.pending) {
            match review.step(core.events_after(0), ctx, &unit, spawn) {
                Ok(Some(signal)) => signals.push(signal),
                Ok(None) => {
                    self.pending.insert(unit, review);
                }
                Err(reason) => signals.push(failed(core, ctx, &unit, &reason)),
            }
        }
        signals
    }
}

impl Pending {
    /// The Gated signal once gate and answer are both there; an error ends the review without one.
    fn step(
        &mut self,
        events: &[Recorded],
        ctx: &ReviewCtx,
        unit: &str,
        spawn: &mut dyn FnMut(&str, &str) -> JoinHandle<Gate>,
    ) -> Result<Option<Signal>, String> {
        if !accepted_hand_in(events, ctx.project, unit, &self.commit)? {
            return Ok(None);
        }
        if self.gate.is_none() {
            match self.thread.take() {
                None => self.thread = Some(spawn(unit, &self.commit)),
                Some(thread) if thread.is_finished() => {
                    self.gate = Some(thread.join().map_err(|_| "the gate thread panicked")?);
                }
                running => self.thread = running,
            }
        }
        let (Some(gate), Some((reviewer, passed, reasons))) = (&self.gate, &self.answer) else {
            return Ok(None);
        };
        let (project, env_version) = (ctx.project, ctx.env_version);
        let verdict = unit_verdict(
            events,
            project,
            unit,
            &self.commit,
            env_version,
            reviewer,
            *passed,
            reasons,
        )
        .map_err(|error| error.to_string())?;
        Ok(Some(Signal::Gated {
            unit: unit.to_owned(),
            repo: ctx.repo.to_path_buf(),
            base: self.base.clone(),
            commit: self.commit.clone(),
            env_version: env_version.to_owned(),
            system: ctx.system,
            gate: gate.clone(),
            verdict,
        }))
    }
}

/// Records why the review of a unit ended without a gate result, and sends the unit to the center.
fn failed(core: &mut Core, ctx: &ReviewCtx, unit: &str, reason: &str) -> Signal {
    let event = Event {
        seq: 0,
        kind: "review_failed".to_owned(),
        project: ctx.project.to_owned(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: Some(unit.to_owned()),
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::json!({"reason": reason})),
    };
    // A journal fault stays set in the core; the unit still goes to the center.
    if let Err(error) = core.record(event) {
        eprintln!("kapel: the failed review of unit {unit:?} is not recorded: {error}");
    }
    Signal::NoHandIn { unit: unit.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_gate::steps::StepResult;
    use serde_json::{Value, json};
    use std::error::Error;
    use std::path::PathBuf;

    type R = Result<(), Box<dyn Error>>;

    /// A core on a journal in a temp folder, which is removed on drop.
    struct Temp(PathBuf, Core);

    impl Temp {
        fn new(label: &str) -> Result<Self, Box<dyn Error>> {
            let dir = std::env::temp_dir().join(format!("kapel-reviews-{}-{label}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            let core = Core::open(&dir.join("j.jsonl"))?;
            Ok(Self(dir, core))
        }

        fn write(&mut self, kind: &str, role: &str, data: Value) -> R {
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": role}, "data": data});
            self.1.record(serde_json::from_value(event)?)?;
            Ok(())
        }

        fn hand_in(&mut self) -> R {
            let data = json!({"unit": "U-1", "commit": "c1", "session": "1"});
            self.write("result_handed_in", "executor", data)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn ctx() -> ReviewCtx<'static> {
        ReviewCtx {
            repo: Path::new("repo"),
            project: "p",
            env_version: "env-1",
            system: Os::Linux,
        }
    }

    fn green() -> Gate {
        let name = "test".to_owned();
        Gate {
            steps: vec![StepResult { name, exit: Some(0) }],
        }
    }

    fn handed_in() -> Reviews {
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", "c1", "b0");
        reviews
    }

    #[test]
    fn the_gate_starts_after_the_journalled_hand_in_and_joins_a_pass() -> R {
        let (mut temp, mut reviews) = (Temp::new("pass")?, handed_in());
        let mut spawned = Vec::new();
        let mut spawn = |unit: &str, commit: &str| {
            spawned.push(format!("{unit} {commit}"));
            std::thread::spawn(green)
        };
        assert_eq!(reviews.advance(&mut temp.1, &ctx(), &mut spawn), []);
        assert!(reviews.pending["U-1"].thread.is_none());
        temp.hand_in()?;
        temp.write(
            "session_created",
            "reviewer",
            json!({"number": "2", "role": "reviewer"}),
        )?;
        assert!(reviews.waits_for_review("U-1"));
        let early = reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nfine"));
        assert_eq!((early, reviews.waits_for_review("U-1")), (None, false));
        let mut signals = Vec::new();
        while signals.is_empty() {
            signals = reviews.advance(&mut temp.1, &ctx(), &mut spawn);
            std::thread::yield_now();
        }
        assert!(
            matches!(signals.as_slice(), [Signal::Gated { unit, base, commit, gate, verdict, .. }]
            if unit == "U-1" && base == "b0" && commit == "c1" && *gate == green() && verdict.accepted())
        );
        assert_eq!(spawned, ["U-1 c1"]);
        assert!(reviews.pending.is_empty());
        Ok(())
    }

    #[test]
    fn an_unreadable_answer_sends_the_unit_to_the_center_and_is_recorded() -> R {
        let (mut temp, mut reviews) = (Temp::new("unreadable")?, handed_in());
        let signal = reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("looks good"));
        assert_eq!(signal, Some(Signal::NoHandIn { unit: "U-1".into() }));
        let last = temp.1.events_after(0).last().map(Recorded::event);
        let last = last.map(|e| (e.kind.as_str(), e.who.role, e.unit.as_deref()));
        assert_eq!(last, Some(("review_failed", Role::Program, Some("U-1"))));
        assert_eq!(reviews.answer(&mut temp.1, &ctx(), "U-1", "2", None), None);
        Ok(())
    }

    #[test]
    fn a_readable_answer_is_stored_and_the_unit_no_longer_waits_for_a_review() -> R {
        let (mut temp, mut reviews) = (Temp::new("readable")?, handed_in());
        assert!(reviews.waits_for_review("U-1"));
        let signal = reviews.answer(&mut temp.1, &ctx(), "U-1", "2", Some("VERDICT: pass\nfine"));
        assert_eq!((signal, reviews.waits_for_review("U-1")), (None, false));
        Ok(())
    }

    #[test]
    fn a_rejected_reviewer_start_sends_the_unit_to_the_center() -> R {
        let (mut temp, mut reviews) = (Temp::new("rejected")?, handed_in());
        temp.hand_in()?;
        temp.write("session_start_rejected", "reviewer", json!({"unit": "U-1"}))?;
        let signals = reviews.advance(&mut temp.1, &ctx(), &mut |_, _| std::thread::spawn(green));
        assert_eq!(signals, [Signal::NoHandIn { unit: "U-1".into() }]);
        Ok(())
    }
}
