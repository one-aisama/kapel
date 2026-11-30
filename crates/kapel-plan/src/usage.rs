//! Usage threshold decision and the stop plan that follows from it (R-039).

/// A reading of the usage meter, in percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageReading {
    pub percent: u32,
}

/// What to do about the reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageDecision {
    Proceed,
    Stop,
}

/// What the build must do when usage is high.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopPlan {
    pub refuse_give_out: bool,
    pub stop: Vec<String>,
    pub notice: Option<String>,
}

/// Stop when the reading has reached the threshold.
pub fn decide(reading: UsageReading, stop_percent: u32) -> UsageDecision {
    if reading.percent >= stop_percent {
        UsageDecision::Stop
    } else {
        UsageDecision::Proceed
    }
}

/// The plan for a decision: on Stop, refuse give-out, stop every running sub-center and tell the owner.
pub fn stop_plan(decision: UsageDecision, running_subcenters: &[String]) -> StopPlan {
    match decision {
        UsageDecision::Proceed => StopPlan {
            refuse_give_out: false,
            stop: Vec::new(),
            notice: None,
        },
        UsageDecision::Stop => StopPlan {
            refuse_give_out: true,
            stop: running_subcenters.to_vec(),
            notice: Some(
                "Usage reached the stop threshold: no new work is given out and running sub-centers are stopped."
                    .to_string(),
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn below_threshold_proceeds() {
        assert_eq!(decide(UsageReading { percent: 79 }, 80), UsageDecision::Proceed);
        let plan = stop_plan(UsageDecision::Proceed, &["a".to_string()]);
        assert!(!plan.refuse_give_out && plan.stop.is_empty() && plan.notice.is_none());
    }

    #[test]
    fn at_threshold_stops_everything() {
        let decision = decide(UsageReading { percent: 80 }, 80);
        assert_eq!(decision, UsageDecision::Stop);
        let running = vec!["a".to_string(), "b".to_string()];
        let plan = stop_plan(decision, &running);
        assert!(plan.refuse_give_out);
        assert_eq!(plan.stop, running);
        assert!(plan.notice.is_some());
    }

    #[test]
    fn stop_without_running_still_refuses() {
        let plan = stop_plan(UsageDecision::Stop, &[]);
        assert!(plan.refuse_give_out && plan.stop.is_empty() && plan.notice.is_some());
    }
}
