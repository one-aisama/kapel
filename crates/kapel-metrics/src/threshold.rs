//! Thresholds read from settings and the signals they raise (R-105, R-106).

use crate::{MetricId, MetricValue, Settings};
use serde::Serialize;

/// Which side of the limit raises the signal; the limit itself never does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Above,
    Below,
}

/// A rule for one metric. The number is not stored here: it is read from settings by `setting`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub metric: MetricId,
    pub setting: String,
    pub direction: Direction,
    pub action: String,
}

/// A threshold crossing: what was observed, the limit taken from settings, and the rule's action.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Signal {
    pub metric: MetricId,
    pub setting: String,
    pub observed: f64,
    pub limit: u64,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ThresholdError {
    #[error("unknown setting: {0}")]
    UnknownSetting(String),
}

/// Checks a value against the rule's limit from settings.
/// A share is compared as its ratio, scaled to percent (x100) when the setting name ends with `_percent`.
/// `NotChecked`, `NoData` and a share with whole 0 give no signal. An unknown setting is an error.
pub fn evaluate(rule: &Rule, value: &MetricValue, settings: &Settings) -> Result<Option<Signal>, ThresholdError> {
    let limit = settings
        .get(&rule.setting)
        .ok_or_else(|| ThresholdError::UnknownSetting(rule.setting.clone()))?;
    let observed = match *value {
        MetricValue::Number(n) => n,
        MetricValue::Share { part, whole } if whole > 0 && rule.setting.ends_with("_percent") => {
            part as f64 * 100.0 / whole as f64
        }
        MetricValue::Share { .. } => match value.ratio() {
            Some(r) => r,
            None => return Ok(None),
        },
        MetricValue::NotChecked | MetricValue::NoData => return Ok(None),
    };
    let raised = match rule.direction {
        Direction::Above => observed > limit as f64,
        Direction::Below => observed < limit as f64,
    };
    if !raised {
        return Ok(None);
    }
    Ok(Some(Signal {
        metric: rule.metric,
        setting: rule.setting.clone(),
        observed,
        limit,
        action: rule.action.clone(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(direction: Direction) -> Rule {
        Rule {
            metric: MetricId::PlanVolatility,
            setting: "plan_volatility_percent".into(),
            direction,
            action: "cut the plan".into(),
        }
    }

    fn share(part: u64) -> MetricValue {
        MetricValue::Share { part, whole: 100 }
    }

    #[test]
    fn above_the_limit_gives_a_signal_with_the_action() {
        let signal = evaluate(&rule(Direction::Above), &share(60), &Settings::default())
            .unwrap()
            .unwrap();
        assert_eq!(signal.action, "cut the plan");
        assert_eq!(signal.observed.round(), 60.0);
        assert_eq!(signal.limit, 50);
    }

    #[test]
    fn equal_to_the_limit_gives_none() {
        let settings = Settings::default();
        assert_eq!(evaluate(&rule(Direction::Above), &share(50), &settings), Ok(None));
        assert_eq!(evaluate(&rule(Direction::Below), &share(50), &settings), Ok(None));
    }

    #[test]
    fn share_exactly_at_a_percent_limit_gives_none() {
        let mut settings = Settings::default();
        settings
            .change("plan_volatility_percent", 7, "owner", "tighter", 1)
            .unwrap();
        assert_eq!(evaluate(&rule(Direction::Above), &share(7), &settings), Ok(None));
        settings
            .change("plan_volatility_percent", 29, "owner", "tighter", 2)
            .unwrap();
        assert_eq!(evaluate(&rule(Direction::Below), &share(29), &settings), Ok(None));
    }

    #[test]
    fn below_direction_works() {
        let settings = Settings::default();
        assert!(matches!(
            evaluate(&rule(Direction::Below), &share(10), &settings),
            Ok(Some(_))
        ));
        assert_eq!(evaluate(&rule(Direction::Below), &share(90), &settings), Ok(None));
    }

    #[test]
    fn changing_the_setting_changes_the_outcome_and_the_limit_in_the_signal() {
        let mut settings = Settings::default();
        let above = rule(Direction::Above);
        assert!(matches!(evaluate(&above, &share(60), &settings), Ok(Some(_))));
        settings
            .change("plan_volatility_percent", 70, "owner", "calmer", 1)
            .unwrap();
        assert_eq!(evaluate(&above, &share(60), &settings), Ok(None));
        settings
            .change("plan_volatility_percent", 40, "owner", "stricter", 2)
            .unwrap();
        let signal = evaluate(&above, &share(60), &settings).unwrap().unwrap();
        assert_eq!(signal.limit, 40);
    }

    #[test]
    fn missing_data_gives_no_signal_and_an_unknown_setting_is_an_error() {
        let settings = Settings::default();
        assert_eq!(
            evaluate(&rule(Direction::Above), &MetricValue::NotChecked, &settings),
            Ok(None)
        );
        assert_eq!(
            evaluate(&rule(Direction::Above), &MetricValue::NoData, &settings),
            Ok(None)
        );
        let unknown = Rule {
            setting: "nope".into(),
            ..rule(Direction::Above)
        };
        assert_eq!(
            evaluate(&unknown, &MetricValue::Number(1.0), &settings),
            Err(ThresholdError::UnknownSetting("nope".into()))
        );
    }
}
