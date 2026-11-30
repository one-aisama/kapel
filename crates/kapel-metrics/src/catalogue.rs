//! Catalogue of the 19 metrics of R-105 (name, definition, source event kinds) and the metric value type.

use serde::{Deserialize, Serialize};

macro_rules! metrics {
    ($($variant:ident, $name:literal, $def:literal, [$($src:literal),+];)+) => {
        /// The metrics of R-105, in the order of the requirement.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum MetricId {
            $(#[serde(rename = $name)] $variant,)+
        }

        impl MetricId {
            /// All metrics in the order of the requirement.
            pub const ALL: [MetricId; 19] = [$(MetricId::$variant),+];

            /// Stable snake_case name, the same as in serde.
            pub fn name(self) -> &'static str {
                match self { $(MetricId::$variant => $name,)+ }
            }

            /// One English sentence saying what the metric measures.
            pub fn definition(self) -> &'static str {
                match self { $(MetricId::$variant => $def,)+ }
            }

            /// Journal event kinds the metric is computed from.
            pub fn sources(self) -> &'static [&'static str] {
                match self { $(MetricId::$variant => &[$($src),+],)+ }
            }
        }
    };
}

metrics! {
    UnitWaiting, "unit_waiting", "Time a unit waits between being queued and being started.", ["unit.queued", "unit.started"];
    ShortRunWaiting, "short_run_waiting", "Time short runs wait for a free place before they start.", ["run.queued", "run.started"];
    MainGreenShare, "main_green_share", "Share of time the main branch is green, with a third state not checked.", ["gate.finished", "merge.finished"];
    Repeats, "repeats", "Number of repeated attempts of the same unit.", ["attempt.started"];
    FailedReleaseShare, "failed_release_share", "Share of releases that failed.", ["release.finished"];
    RecoveryTime, "recovery_time", "Time from a red main branch to the next green one.", ["gate.finished", "merge.finished"];
    ReworkShare, "rework_share", "Share of attempts that redo earlier work.", ["attempt.started", "attempt.finished"];
    DeviceLoad, "device_load", "Share of time each device is busy with runs.", ["run.started", "run.finished"];
    ProjectShare, "project_share", "Share of all work that belongs to each project.", ["run.finished"];
    PlanVolatility, "plan_volatility", "Number of plan changes in a window; a sharp rise is a signal.", ["plan.changed"];
    ItemsWithoutParent, "items_without_parent", "Number of plan items that have no parent.", ["plan.changed"];
    PlanGrowth, "plan_growth", "Growth of the number of plan items over time.", ["plan.changed"];
    CodeMapFreshness, "code_map_freshness", "How old the code map is compared with the code.", ["codemap.built", "merge.finished"];
    OwnerAppeals, "owner_appeals", "Number of appeals to the owner.", ["owner.asked"];
    GuardTriggers, "guard_triggers", "Number of times a guard refused an action.", ["guard.triggered"];
    DidNotHelpShare, "did_not_help_share", "Share of checks that did not help to find a defect.", ["check.finished"];
    RuleViolations, "rule_violations", "Number of rule violations found.", ["rule.violated"];
    LoadedRules, "loaded_rules", "Which rules were loaded into sessions.", ["rules.loaded"];
    PermanentContextSize, "permanent_context_size", "Size of the permanent context of the agents.", ["session.started"];
}

/// A computed metric value; the third state of R-105 is `NotChecked`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum MetricValue {
    Number(f64),
    /// A share kept as parts so it is computed on demand.
    Share {
        part: u64,
        whole: u64,
    },
    NotChecked,
    NoData,
}

impl MetricValue {
    /// Ratio of a share; `None` for other values or when the whole is 0.
    pub fn ratio(&self) -> Option<f64> {
        match *self {
            MetricValue::Share { part, whole } if whole > 0 => Some(part as f64 / whole as f64),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_distinct_with_definition_and_sources() {
        let names: std::collections::HashSet<_> = MetricId::ALL.iter().map(|m| m.name()).collect();
        assert_eq!(names.len(), 19);
        for m in MetricId::ALL {
            assert!(!m.definition().is_empty());
            assert!(!m.sources().is_empty());
        }
    }

    #[test]
    fn names_round_trip_and_unknown_fails() {
        for m in MetricId::ALL {
            let json = serde_json::to_string(&m).unwrap_or_default();
            assert_eq!(json, format!("\"{}\"", m.name()));
            assert_eq!(serde_json::from_str::<MetricId>(&json).ok(), Some(m));
        }
        assert!(serde_json::from_str::<MetricId>("\"nope\"").is_err());
    }

    #[test]
    fn values() {
        assert_eq!(MetricValue::Share { part: 1, whole: 0 }.ratio(), None);
        assert_eq!(MetricValue::Share { part: 1, whole: 4 }.ratio(), Some(0.25));
        assert_ne!(MetricValue::NotChecked, MetricValue::NoData);
        let v = MetricValue::Share { part: 2, whole: 3 };
        let back = serde_json::to_string(&v)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        assert_eq!(back, Some(v));
    }
}
