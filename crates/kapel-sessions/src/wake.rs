//! Decision for a waiting session: wake before the cache expires, or end and start fresh (R-091).

/// What to do with a waiting session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitDecision {
    KeepWaiting,
    WakeNow,
    EndAndStartFresh,
}

/// Inputs of the decision; times in seconds, costs in one common unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaitInput {
    pub idle_secs: u64,
    pub cache_ttl_secs: u64,
    pub wake_margin_secs: u64,
    /// Expected remaining wait; `None` if unknown (counts as outlasting the cache).
    pub expected_wait_secs: Option<u64>,
    /// Cost of one wake, paid again for every cache period of the wait.
    pub wake_cost: f64,
    pub fresh_start_cost: f64,
}

/// Decide whether to keep waiting, wake now, or end and start fresh.
pub fn decide_wait(input: &WaitInput) -> WaitDecision {
    let due = input.idle_secs.saturating_add(input.wake_margin_secs) >= input.cache_ttl_secs;
    let outlasts = input
        .expected_wait_secs
        .is_none_or(|wait| input.idle_secs.saturating_add(wait) >= input.cache_ttl_secs);
    let wakes = match input.expected_wait_secs {
        Some(wait) => (wait / input.cache_ttl_secs.max(1)).max(1) as f64,
        None => 1.0,
    };
    if outlasts && input.fresh_start_cost < input.wake_cost * wakes {
        WaitDecision::EndAndStartFresh
    } else if due {
        WaitDecision::WakeNow
    } else {
        WaitDecision::KeepWaiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> WaitInput {
        WaitInput {
            idle_secs: 0,
            cache_ttl_secs: 300,
            wake_margin_secs: 30,
            expected_wait_secs: Some(10),
            wake_cost: 1.0,
            fresh_start_cost: 5.0,
        }
    }

    #[test]
    fn keeps_waiting_while_cache_is_fresh() {
        assert_eq!(decide_wait(&input()), WaitDecision::KeepWaiting);
    }

    #[test]
    fn wakes_at_ttl_minus_margin() {
        let mut i = input();
        i.idle_secs = 269;
        assert_eq!(decide_wait(&i), WaitDecision::KeepWaiting);
        i.idle_secs = 270;
        assert_eq!(decide_wait(&i), WaitDecision::WakeNow);
    }

    #[test]
    fn ends_when_wait_outlasts_cache_and_fresh_is_cheaper() {
        let mut i = input();
        i.expected_wait_secs = Some(3600);
        i.fresh_start_cost = 5.0;
        i.wake_cost = 1.0;
        assert_eq!(decide_wait(&i), WaitDecision::EndAndStartFresh);
        i.fresh_start_cost = 50.0;
        assert_eq!(decide_wait(&i), WaitDecision::KeepWaiting);
    }

    #[test]
    fn unknown_wait_counts_as_outlasting() {
        let mut i = input();
        i.expected_wait_secs = None;
        i.fresh_start_cost = 0.5;
        assert_eq!(decide_wait(&i), WaitDecision::EndAndStartFresh);
    }
}
