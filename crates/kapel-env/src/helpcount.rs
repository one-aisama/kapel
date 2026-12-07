//! The "did not help" count of a check and the verdict on whether it must be fixed.

use crate::class::{Class, Element};
use crate::devicecheck::EnvEvent;
use serde_json::json;
use std::fmt;

/// Default limit of the share of "did not help" marks, in percent.
pub const DEFAULT_LIMIT_PERCENT: u32 = 10;

/// One "did not help" mark with the reason the center gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub reason: String,
}

/// Why a mark was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkError {
    EmptyReason,
    MoreMarksThanTriggers,
}

impl fmt::Display for MarkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MarkError::EmptyReason => "a mark needs a reason",
            MarkError::MoreMarksThanTriggers => "there would be more marks than times the check was triggered",
        })
    }
}

/// Trigger and mark counts of one check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckStats {
    pub triggers: u32,
    pub not_helped: u32,
    pub marks: Vec<Mark>,
}

impl CheckStats {
    pub fn record_trigger(&mut self) {
        self.triggers = self.triggers.saturating_add(1);
    }

    /// Adds a mark; the reason is required and marks cannot outnumber triggers.
    pub fn mark_not_helped(&mut self, reason: &str) -> Result<(), MarkError> {
        if reason.trim().is_empty() {
            return Err(MarkError::EmptyReason);
        }
        if self.not_helped >= self.triggers {
            return Err(MarkError::MoreMarksThanTriggers);
        }
        self.not_helped += 1;
        self.marks.push(Mark { reason: reason.into() });
        Ok(())
    }
}

/// What the center must do about a check.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Fine,
    SwitchOff { record: EnvEvent },
    SecurityProtected { event: EnvEvent },
}

/// Stable text for the summary; it never becomes an inbox item.
pub fn metrics_line(stats: &CheckStats) -> String {
    format!("not_helped={} triggers={}", stats.not_helped, stats.triggers)
}

/// Judges a check; the limit is exceeded only when strictly above it.
pub fn evaluate(element: &Element, stats: &CheckStats, limit_percent: u32) -> Verdict {
    if stats.triggers == 0 {
        return Verdict::Fine;
    }
    let rate = u64::from(stats.not_helped) * 100 / u64::from(stats.triggers);
    if rate <= u64::from(limit_percent) {
        return Verdict::Fine;
    }
    let kind = match element.class {
        Class::Quality => "check_switched_off",
        Class::Security => "security_check_needs_fix",
    };
    let event = EnvEvent {
        kind: kind.into(),
        device: String::new(),
        package_version: None,
        data: json!({
            "check_id": element.id,
            "not_helped": stats.not_helped,
            "triggers": stats.triggers,
            "limit_percent": limit_percent,
        }),
    };
    match element.class {
        Class::Quality => Verdict::SwitchOff { record: event },
        Class::Security => Verdict::SecurityProtected { event },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class::{ElementKind, Topic, create_element};

    fn check(class: Class) -> Element {
        create_element("C-1", ElementKind::Check, Topic::Other, Some(class), "rule").unwrap_or_else(|_| unreachable!())
    }

    fn stats(not_helped: u32, triggers: u32) -> CheckStats {
        CheckStats {
            triggers,
            not_helped,
            marks: vec![],
        }
    }

    #[test]
    fn no_triggers_is_fine_for_both_classes() {
        for class in [Class::Quality, Class::Security] {
            let v = evaluate(&check(class), &stats(3, 0), DEFAULT_LIMIT_PERCENT);
            assert!(matches!(v, Verdict::Fine), "{v:?}");
        }
    }

    #[test]
    fn quality_above_limit_switches_off_with_record() {
        let v = evaluate(&check(Class::Quality), &stats(11, 100), DEFAULT_LIMIT_PERCENT);
        let Verdict::SwitchOff { record } = v else {
            unreachable!("{v:?}")
        };
        assert_eq!(record.kind, "check_switched_off");
        assert_eq!(record.data["check_id"], "C-1");
        assert_eq!(record.data["not_helped"], 11);
        assert_eq!(record.data["limit_percent"], 10);
        assert!(!record.kind.contains("inbox"));
    }

    #[test]
    fn at_limit_and_zero_triggers_are_fine() {
        let e = check(Class::Quality);
        assert_eq!(evaluate(&e, &stats(10, 100), 10), Verdict::Fine);
        assert_eq!(evaluate(&e, &stats(0, 0), 10), Verdict::Fine);
    }

    #[test]
    fn security_above_limit_is_protected() {
        let v = evaluate(&check(Class::Security), &stats(11, 100), 10);
        let Verdict::SecurityProtected { event } = v else {
            unreachable!("{v:?}")
        };
        assert_eq!(event.kind, "security_check_needs_fix");
    }

    #[test]
    fn custom_limit_is_respected() {
        let e = check(Class::Quality);
        assert_eq!(evaluate(&e, &stats(20, 100), 20), Verdict::Fine);
        assert!(matches!(evaluate(&e, &stats(21, 100), 20), Verdict::SwitchOff { .. }));
    }

    #[test]
    fn marks_need_reason_and_trigger() {
        let mut s = CheckStats::default();
        s.record_trigger();
        assert_eq!(s.mark_not_helped(""), Err(MarkError::EmptyReason));
        assert_eq!(s.mark_not_helped("noise"), Ok(()));
        assert_eq!(s.mark_not_helped("again"), Err(MarkError::MoreMarksThanTriggers));
        assert_eq!(s.marks.len(), 1);
        assert_eq!(metrics_line(&s), "not_helped=1 triggers=1");
    }

    #[test]
    fn a_refused_mark_is_told_in_words() {
        assert_eq!(MarkError::EmptyReason.to_string(), "a mark needs a reason");
        assert_eq!(
            MarkError::MoreMarksThanTriggers.to_string(),
            "there would be more marks than times the check was triggered"
        );
    }
}
