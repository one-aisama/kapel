//! A reached threshold runs the recorded action and signals the center; the owner only per R-018 (R-090).

use kapel_word::inbox_kind::InboxKind;
use kapel_word::reason::{CallReason, Trigger, inbox_entry_for};
use serde_json::json;

use crate::counter::Reached;
use crate::devicecheck::EnvEvent;

/// Stands in for whoever performs recorded actions.
pub trait ActionRunner {
    type Error;

    fn run(&mut self, reached: &Reached) -> Result<(), Self::Error>;
}

/// What followed a reached threshold.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome<E> {
    /// The signal to the center, produced even when the action fails.
    pub center: EnvEvent,
    pub action_result: Result<(), E>,
    /// The call to the owner; only for a cause with one of the reasons of R-018.
    pub inbox: Option<(InboxKind, CallReason)>,
}

/// Runs the recorded action once; reaching a threshold is by itself no reason to call the owner.
pub fn on_reached<R: ActionRunner>(reached: &Reached, cause: Option<&Trigger>, runner: &mut R) -> Outcome<R::Error> {
    let action_result = runner.run(reached);
    let center = EnvEvent {
        kind: "counter_reached".into(),
        device: String::new(),
        package_version: None,
        data: json!({
            "counter": reached.counter,
            "threshold": reached.threshold,
            "count": reached.count,
            "action": reached.action,
            "to": "center",
        }),
    };
    let inbox = cause
        .and_then(inbox_entry_for)
        .and_then(|(kind, reason)| reason.map(|reason| (kind, reason)));
    Outcome {
        center,
        action_result,
        inbox,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::counter::{Counter, CounterError};

    /// Keeps every action it was given and answers with `result`.
    struct Runner {
        ran: Vec<Reached>,
        result: Result<(), &'static str>,
    }

    impl ActionRunner for Runner {
        type Error = &'static str;

        fn run(&mut self, reached: &Reached) -> Result<(), &'static str> {
            self.ran.push(reached.clone());
            self.result
        }
    }

    fn runner(result: Result<(), &'static str>) -> Runner {
        Runner { ran: vec![], result }
    }

    fn reached() -> Reached {
        Reached {
            counter: "c".into(),
            threshold: 2,
            count: 2,
            action: "cut the unit".into(),
        }
    }

    fn signal() -> EnvEvent {
        EnvEvent {
            kind: "counter_reached".into(),
            device: String::new(),
            package_version: None,
            data: json!({ "counter": "c", "threshold": 2, "count": 2, "action": "cut the unit", "to": "center" }),
        }
    }

    #[test]
    fn threshold_reached_through_record_carries_out_the_recorded_action() -> Result<(), CounterError> {
        let mut counter = Counter::new("c", 2, Some("cut the unit"))?;
        let mut runner = runner(Ok(()));
        let outcomes: Vec<_> = (0..3)
            .filter_map(|_| counter.record())
            .map(|r| on_reached(&r, None, &mut runner))
            .collect();
        assert_eq!(runner.ran, [reached()]);
        let expected = Outcome {
            center: signal(),
            action_result: Ok(()),
            inbox: None,
        };
        assert_eq!(outcomes, [expected]);
        Ok(())
    }

    #[test]
    fn failing_runner_still_signals_the_center() {
        let mut runner = runner(Err("no performer"));
        let outcome = on_reached(&reached(), None, &mut runner);
        assert_eq!(runner.ran, [reached()]);
        assert_eq!(outcome.action_result, Err("no performer"));
        assert_eq!(outcome.center, signal());
    }

    #[test]
    fn no_inbox_item_without_a_cause_or_a_reason() {
        let causes = [
            None,
            Some(Trigger::UnitStuck { unit: "U-1".into() }),
            Some(Trigger::DeviceNeeded),
            Some(Trigger::RollbackNotice),
            Some(Trigger::CenterAsks { reason: None }),
        ];
        for cause in causes {
            let outcome = on_reached(&reached(), cause.as_ref(), &mut runner(Ok(())));
            assert_eq!(outcome.inbox, None, "{cause:?}");
        }
    }

    #[test]
    fn money_spend_cause_gives_an_inbox_entry() {
        let outcome = on_reached(&reached(), Some(&Trigger::MoneySpend), &mut runner(Ok(())));
        assert_eq!(outcome.inbox, Some((InboxKind::CenterQuestion, CallReason::Money)));
    }
}
