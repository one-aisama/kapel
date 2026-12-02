//! A counter that cannot exist without the action recorded for its threshold (R-090).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Why a counter was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterError {
    BlankId,
    ZeroThreshold,
    /// The action is absent or blank.
    MissingAction,
}

impl fmt::Display for CounterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CounterError::BlankId => "counter id is blank",
            CounterError::ZeroThreshold => "counter threshold is 0",
            CounterError::MissingAction => "counter has no action at its threshold",
        })
    }
}

impl std::error::Error for CounterError {}

/// A count with its threshold and the action recorded in advance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawCounter")]
pub struct Counter {
    id: String,
    threshold: u32,
    action: String,
    count: u32,
}

/// The stored form, not yet checked.
#[derive(Deserialize)]
struct RawCounter {
    id: String,
    threshold: u32,
    action: Option<String>,
    #[serde(default)]
    count: u32,
}

impl TryFrom<RawCounter> for Counter {
    type Error = CounterError;

    fn try_from(raw: RawCounter) -> Result<Counter, CounterError> {
        let counter = Counter::new(&raw.id, raw.threshold, raw.action.as_deref())?;
        Ok(Counter {
            count: raw.count,
            ..counter
        })
    }
}

/// The signal that a counter reached its threshold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    pub counter: String,
    pub threshold: u32,
    pub count: u32,
    pub action: String,
}

impl Counter {
    /// Refuses a blank id, a threshold of 0 and a missing or blank action.
    pub fn new(id: &str, threshold: u32, action: Option<&str>) -> Result<Counter, CounterError> {
        if id.trim().is_empty() {
            return Err(CounterError::BlankId);
        }
        if threshold == 0 {
            return Err(CounterError::ZeroThreshold);
        }
        let action = action
            .filter(|a| !a.trim().is_empty())
            .ok_or(CounterError::MissingAction)?;
        Ok(Counter {
            id: id.to_string(),
            threshold,
            action: action.to_string(),
            count: 0,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn threshold(&self) -> u32 {
        self.threshold
    }

    pub fn action(&self) -> &str {
        &self.action
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    /// Adds one; signals only on the call where the count becomes the threshold.
    pub fn record(&mut self) -> Option<Reached> {
        let before = self.count;
        self.count = before.saturating_add(1);
        // A saturated count does not change, so it does not become the threshold again.
        (before != self.count && self.count == self.threshold).then(|| Reached {
            counter: self.id.clone(),
            threshold: self.threshold,
            count: self.count,
            action: self.action.clone(),
        })
    }

    pub fn reset(&mut self) {
        self.count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creating_without_an_action_is_refused() {
        for action in [None, Some(""), Some(" \t\n")] {
            assert_eq!(Counter::new("c", 3, action), Err(CounterError::MissingAction));
        }
    }

    #[test]
    fn blank_id_and_zero_threshold_are_refused() {
        for id in ["", " \t\n"] {
            assert_eq!(Counter::new(id, 3, Some("a")), Err(CounterError::BlankId));
        }
        assert_eq!(Counter::new("c", 0, Some("a")), Err(CounterError::ZeroThreshold));
    }

    #[test]
    fn loading_keeps_the_checks_and_round_trips_the_count() -> Result<(), Box<dyn std::error::Error>> {
        let load = serde_json::from_str::<Counter>;
        assert!(load(r#"{"id":"c","threshold":3}"#).is_err());
        assert!(load(r#"{"id":"c","threshold":0,"action":"a"}"#).is_err());
        let mut counter = load(r#"{"id":"c","threshold":3,"action":"a"}"#)?;
        assert_eq!(counter.count(), 0);
        counter.record();
        assert_eq!(load(&serde_json::to_string(&counter)?)?, counter);
        Ok(())
    }

    #[test]
    fn reached_fires_once_at_the_threshold_and_again_after_reset() -> Result<(), CounterError> {
        let mut counter = Counter::new("c", 2, Some("cut the unit"))?;
        let reached = Some(Reached {
            counter: "c".into(),
            threshold: 2,
            count: 2,
            action: "cut the unit".into(),
        });
        for _ in 0..2 {
            assert_eq!(counter.record(), None);
            assert_eq!(counter.record(), reached);
            assert_eq!(counter.record(), None);
            counter.reset();
            assert_eq!(counter.count(), 0);
        }
        Ok(())
    }
}
