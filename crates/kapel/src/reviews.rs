//! Pending reviews of handed-in commits: an answer with no readable verdict sends the unit to the center (R-057, R-058).

use std::collections::BTreeMap;
use std::path::Path;
use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_device::card::Os;
use kapel_gate::reviewtask::parse_verdict;
use kapel_gate::steps::Gate;
use kapel_journal::{Event, Who};
use kapel_model::Role;
use kapel_wire::buildloop::Signal;

/// What every pending review of one project shares.
pub struct ReviewCtx<'a> {
    pub repo: &'a Path,
    pub project: &'a str,
    pub env_version: &'a str,
    pub system: Os,
}

#[allow(
    dead_code,
    reason = "advancing a pending review, which reads these, comes in a later unit"
)]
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
    use kapel_journal::Recorded;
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

    fn handed_in() -> Reviews {
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", "c1", "b0");
        reviews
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
}
