//! What a gate on an ssh device keeps for the journal: the end of each step, the steps without a runner, why the device is unfit (R-112, R-064).

use kapel_core::core::Core;
use kapel_runs::local::Unstarted;

use crate::findingsjournal::{ENDED_BYTES, StepEnd, record_end};

/// How a step that ran on the device ended, and the end of its output.
pub(crate) struct Ended {
    pub(crate) step: String,
    pub(crate) exit: Option<i32>,
    pub(crate) tail: String,
    pub(crate) missing_tool: bool,
}

/// What a gate on a device tells besides its result.
#[derive(Default)]
pub(crate) struct Notes {
    pub(crate) ends: Vec<Ended>,
    /// Steps that did not start because the environment lacks their runner.
    pub(crate) unstarted: Vec<Unstarted>,
    /// Why the device could not make the Python environment, when it could not.
    pub(crate) unfit: Option<String>,
    /// Whether the device made the Python gate environment.
    pub(crate) made: bool,
}

impl Notes {
    /// Keeps the end of the `output` of `step`, cut as the end of a local step is.
    pub(crate) fn ended(&mut self, step: &str, exit: Option<i32>, output: &str) {
        let from = output.len().saturating_sub(ENDED_BYTES as usize);
        let tail = String::from_utf8_lossy(&output.as_bytes()[from..]).into_owned();
        self.ends.push(Ended {
            step: step.to_owned(),
            exit,
            tail,
            missing_tool: false,
        });
    }

    /// Keeps that the ended `step` waits for a missing tool.
    pub(crate) fn missed_tool(&mut self, step: &str) {
        for end in self.ends.iter_mut().filter(|end| end.step == step) {
            end.missing_tool = true;
        }
    }

    /// Keeps that `step` did not start for want of `runner`.
    pub(crate) fn lacked(&mut self, step: &str, runner: &str) {
        self.unstarted.push(Unstarted {
            step: step.to_owned(),
            text: format!("{runner} is not in the gate environment"),
        });
    }
}

/// Journals the `ends` of the steps of the gate of `commit` of `unit`, each as a local step end is.
pub(crate) fn journal(core: &mut Core, project: &str, (unit, commit): (&str, &str), ends: Vec<Ended>) {
    for end in ends {
        let (unit, commit) = (unit.to_owned(), commit.to_owned());
        let told = StepEnd {
            unit,
            commit,
            step: end.step,
            exit: end.exit,
            tail: end.tail,
            missing_tool: end.missing_tool,
        };
        record_end(core, project, told);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_wire::inbox::waiting_from_events;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn the_kept_output_is_its_end_as_for_a_local_step() {
        let mut notes = Notes::default();
        let long = format!("start\n{}end", "x".repeat(ENDED_BYTES as usize));
        notes.ended("lint", Some(1), &long);
        notes.ended("test", Some(0), "short\n");
        assert_eq!(notes.ends[0].tail.len(), ENDED_BYTES as usize);
        assert!(notes.ends[0].tail.ends_with("xend") && !notes.ends[0].tail.contains("start"));
        assert_eq!(
            (
                notes.ends[1].step.as_str(),
                notes.ends[1].exit,
                notes.ends[1].tail.as_str()
            ),
            ("test", Some(0), "short\n")
        );
    }

    #[test]
    fn a_runner_that_is_absent_is_an_unstarted_step_with_the_local_text() {
        let mut notes = Notes::default();
        notes.lacked("lint", "ruff");
        assert_eq!(
            (notes.unstarted[0].step.as_str(), notes.unstarted[0].text.as_str()),
            ("lint", "ruff is not in the gate environment")
        );
    }

    #[test]
    fn every_end_is_journaled_with_its_commit_secrets_replaced_and_only_a_no_result_tells_the_owner() -> R {
        let dir = TestDir::new("kapel-stepjournal", "ends")?;
        let pairs = vec![("MY_TOKEN".to_owned(), "hunter-2-secret".to_owned())];
        let mut core = Core::open_with_secrets(&dir.join("j.jsonl"), pairs)?;
        let mut notes = Notes::default();
        notes.ended("build", Some(0), "fine\n");
        notes.ended("lint", Some(1), "E501 token hunter-2-secret\n");
        notes.ended("test", None, "timed out\n");
        journal(&mut core, "demo", ("U-1", "abc"), notes.ends);
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let told: Vec<_> = events.filter(|event| event.kind == "gate_step_output").collect();
        let seen: Vec<_> = told
            .iter()
            .map(|event| {
                let data = event.data.clone().unwrap_or_default();
                (event.commit.clone(), data["step"].clone(), data["exit"].clone())
            })
            .collect();
        let commit = Some("abc".to_owned());
        let expected = [
            (commit.clone(), serde_json::json!("build"), serde_json::json!(0)),
            (commit.clone(), serde_json::json!("lint"), serde_json::json!(1)),
            (commit, serde_json::json!("test"), serde_json::Value::Null),
        ];
        assert_eq!(seen, expected);
        let lint = told[1]
            .data
            .as_ref()
            .map(|data| data["output"].to_string())
            .unwrap_or_default();
        assert!(
            lint.contains("secret:MY_TOKEN") && !lint.contains("hunter-2-secret"),
            "{lint}"
        );
        let waiting = waiting_from_events(core.events_after(0));
        let titles: Vec<_> = waiting.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["Gate has no result: U-1, step test\ntimed out"]);
        Ok(())
    }
}
