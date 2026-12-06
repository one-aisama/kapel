//! The steps and tests of an attempt of a unit, folded from journal events (R-104).

use kapel_gate::path::{ATTEMPT_PATH, AttemptStep};
use kapel_journal::Event;
use kapel_link::{AttemptStepRow, StepState, TestRow, TestState};
use kapel_model::UnitStatus;
use serde_json::Value;

/// What the events of one unit since its latest `run_queued` say.
#[derive(Debug, Default)]
pub struct Attempt {
    pub number: Option<u32>,
    pub tests: Vec<TestRow>,
    handed_in: bool,
    gate_open: bool,
    reviewed: bool,
    /// The fast checks: `None` before any event, `Some(true)` after a green verdict.
    fast: Option<bool>,
}

impl Attempt {
    /// Folds the next event of the unit; a `run_queued` forgets everything before it.
    pub fn apply(&mut self, event: &Event) {
        if event.kind == "run_queued" {
            *self = Self::default();
        }
        self.number = event.attempt.or(self.number);
        let field = |key: &str| event.data.as_ref().and_then(|data| data.get(key));
        let listed = || field("tests").and_then(Value::as_array).into_iter().flatten();
        match event.kind.as_str() {
            "result_handed_in" => (self.handed_in, self.reviewed) = (true, false),
            // A rejected result goes back to editing until it is handed in again.
            "review_verdict" if field("accepted") == Some(&Value::Bool(false)) => {
                (self.handed_in, self.fast) = (false, None);
            }
            "after_edit_check" => self.fast = Some(false),
            "fast_checks" => self.fast = Some(field("outcome") == Some(&Value::from("green"))),
            "review_verdict" => self.reviewed = true,
            "gate_result" => self.gate_open = false,
            "gate_tests_planned" => {
                self.gate_open = true;
                let names = listed().filter_map(Value::as_str);
                self.tests = names.map(|name| row(name, TestState::Pending)).collect();
            }
            "gate_test_started" => {
                let name = field("test").and_then(Value::as_str);
                if let Some(test) = self.tests.iter_mut().find(|t| Some(t.name.as_str()) == name) {
                    test.state = TestState::Running;
                }
            }
            "gate_tests_finished" => {
                self.gate_open = false;
                let ended = |test: &Value| {
                    let state = match test.get("exit").and_then(Value::as_i64) {
                        Some(0) => TestState::Passed,
                        Some(_) => TestState::Failed,
                        None => TestState::NotRun,
                    };
                    Some(row(test.get("name")?.as_str()?, state))
                };
                self.tests = listed().filter_map(ended).collect();
            }
            _ => {}
        }
    }

    /// The steps of the attempt path for a unit in `status`: done, current and pending.
    pub fn steps(&self, status: Option<UnitStatus>) -> Vec<AttemptStepRow> {
        let current = match status {
            Some(UnitStatus::Merged | UnitStatus::Done) => ATTEMPT_PATH.len(),
            Some(UnitStatus::InMergeQueue) => AttemptStep::MergeQueue.index(),
            _ if !self.handed_in => match self.fast {
                None => AttemptStep::Edit.index(),
                Some(false) => AttemptStep::FastChecks.index(),
                Some(true) => AttemptStep::Review.index(),
            },
            _ if self.gate_open => AttemptStep::Gate.index(),
            _ if !self.reviewed => AttemptStep::Review.index(),
            _ => AttemptStep::MergeQueue.index(),
        };
        let state = |at: usize| match at.cmp(&current) {
            std::cmp::Ordering::Less => StepState::Done,
            std::cmp::Ordering::Equal => StepState::Current,
            std::cmp::Ordering::Greater => StepState::Pending,
        };
        let steps = ATTEMPT_PATH.iter().map(|step| AttemptStepRow {
            step: step.label().to_owned(),
            state: state(step.index()),
        });
        steps.collect()
    }
}

fn row(name: &str, state: TestState) -> TestRow {
    TestRow {
        name: name.to_owned(),
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StepState::{Current, Done, Pending};
    use TestState::{Failed, NotRun, Passed, Running};
    use serde_json::json;

    #[test]
    fn each_stage_of_an_attempt_shows_its_step_and_tests() -> Result<(), serde_json::Error> {
        let mut attempt = Attempt::default();
        let mut after = |kind: &str, mut event: Value, status: Option<UnitStatus>| {
            event["seq"] = 0.into();
            event["kind"] = kind.into();
            event["project"] = "p".into();
            event["who"] = json!({"role": "program"});
            attempt.apply(&serde_json::from_value(event)?);
            let steps: Vec<_> = attempt.steps(status).iter().map(|s| s.state).collect();
            let tests: Vec<_> = attempt.tests.iter().map(|t| t.state).collect();
            Ok::<_, serde_json::Error>((steps, tests, attempt.number))
        };
        let edit = [Current, Pending, Pending, Pending, Pending];
        let review = [Done, Done, Current, Pending, Pending];
        let merge = [Done, Done, Done, Done, Current];
        after("result_handed_in", json!({}), None)?;
        let queued = after("run_queued", json!({"attempt": 2}), None)?;
        assert_eq!((queued.0, queued.2), (edit.to_vec(), Some(2)));
        assert_eq!(after("result_handed_in", json!({}), None)?.0, review);
        let rejected = after("review_verdict", json!({"data": {"accepted": false}}), None)?;
        assert_eq!((rejected.0, rejected.2), (edit.to_vec(), Some(2)));
        after("result_handed_in", json!({}), None)?;
        after("gate_tests_planned", json!({"data": {"tests": ["a", "b"]}}), None)?;
        let gate = after("gate_test_started", json!({"data": {"test": "a"}}), None)?;
        assert_eq!(gate.0, [Done, Done, Done, Current, Pending]);
        assert_eq!(gate.1, [Running, TestState::Pending]);
        let ended = json!([{"name": "a", "exit": 0}, {"name": "b", "exit": 1}, {"name": "c", "exit": null}]);
        let finished = after("gate_tests_finished", json!({"data": {"tests": ended}}), None)?;
        assert_eq!(
            (finished.0, finished.1),
            (review.to_vec(), vec![Passed, Failed, NotRun])
        );
        let accepted = after("review_verdict", json!({"data": {"accepted": true}}), None)?;
        assert_eq!(accepted.0, merge);
        let in_queue = after("status", json!({}), Some(UnitStatus::InMergeQueue))?;
        assert_eq!(in_queue.0, merge);
        assert_eq!(after("status", json!({}), Some(UnitStatus::Merged))?.0, [Done; 5]);
        let again = after("run_queued", json!({}), None)?;
        assert_eq!(again, (edit.to_vec(), vec![], None));
        Ok(())
    }

    #[test]
    fn the_fast_checks_step_follows_its_events() -> Result<(), serde_json::Error> {
        let mut attempt = Attempt::default();
        let mut after = |kind: &str, data: Value| {
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": "program"}, "data": data});
            attempt.apply(&serde_json::from_value(event)?);
            Ok::<_, serde_json::Error>(attempt.steps(None).iter().map(|s| s.state).collect::<Vec<_>>())
        };
        assert_eq!(after("run_queued", json!({}))?[..2], [Current, Pending]);
        let lint = after("after_edit_check", json!({"step": "lint", "exit": 0}))?;
        assert_eq!(lint[..3], [Done, Current, Pending]);
        let red = after("fast_checks", json!({"commit": "c", "outcome": "red", "steps": []}))?;
        assert_eq!(red[..3], [Done, Current, Pending]);
        let green = after("fast_checks", json!({"commit": "c", "outcome": "green", "steps": []}))?;
        assert_eq!(green[..3], [Done, Done, Current]);
        assert_eq!(
            after("review_verdict", json!({"accepted": false}))?[..2],
            [Current, Pending]
        );
        Ok(())
    }
}
