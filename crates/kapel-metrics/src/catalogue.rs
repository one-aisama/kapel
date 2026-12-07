//! Catalogue of the 24 metrics of R-105 and R-153 (name, definition, source event kinds) and the metric value type.

use crate::kind::{
    CHECK_MARKED, CHECK_TRIGGERED, CODEMAP_BUILT, GUARD_TRIGGER, MAIN_MOVE_STARTED, MAIN_STATE, MERGE_FINISHED,
    OWNER_APPEAL, PLAN_CHANGE, RULE_VIOLATED, RULES_LOADED, RUN_FINISHED, RUN_QUEUED, RUN_RETURNED, RUN_STARTED,
    SESSION_STARTED, SNAPSHOT_GREEN, SNAPSHOT_RED, STATUS, TEST_QUARANTINED, VERSION_PUBLISHED, VERSION_RELEASED,
    VERSION_RESTORED,
};
use serde::{Deserialize, Serialize};

macro_rules! metrics {
    ($($variant:ident, $name:literal, $def:literal, [$($src:expr),+];)+) => {
        /// The metrics of R-105 and R-153, in the order of the requirements.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum MetricId {
            $(#[serde(rename = $name)] $variant,)+
        }

        impl MetricId {
            /// All metrics in the order of the requirement.
            pub const ALL: [MetricId; 24] = [$(MetricId::$variant),+];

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
    UnitWaiting, "unit_waiting", "Time a unit spends in the waits_slot or waits_answer status.", [STATUS];
    ShortRunWaiting, "short_run_waiting", "Time short runs wait for a free place before they start.", [RUN_QUEUED, RUN_STARTED, RUN_FINISHED];
    MainGreenShare, "main_green_share", "Share of time the main branch is green, with a third state not checked.", [SNAPSHOT_GREEN, SNAPSHOT_RED, MAIN_STATE, MAIN_MOVE_STARTED];
    Repeats, "repeats", "Number of repeated attempts of the same unit.", [RUN_FINISHED];
    FailedReleaseShare, "failed_release_share", "Share of releases judged bad and rolled back.", [VERSION_RELEASED, VERSION_RESTORED];
    RecoveryTime, "recovery_time", "Time from a red main branch to the next green one.", [SNAPSHOT_GREEN, SNAPSHOT_RED, MAIN_STATE];
    ReworkShare, "rework_share", "Share of units that returned to running after at_gate or in_merge_queue, among units that ever ran.", [STATUS];
    DeviceLoad, "device_load", "Share of time each device is busy with runs.", [RUN_STARTED, RUN_FINISHED, RUN_RETURNED];
    ProjectShare, "project_share", "Share of all work that belongs to each project.", [RUN_FINISHED];
    PlanVolatility, "plan_volatility", "Share of removed or changed events among all plan_change events in a window; a sharp rise is a signal.", [PLAN_CHANGE];
    ItemsWithoutParent, "items_without_parent", "Number of plan items that have no parent.", [PLAN_CHANGE];
    PlanGrowth, "plan_growth", "Growth of the number of plan items over time.", [PLAN_CHANGE];
    CodeMapFreshness, "code_map_freshness", "How old the code map is compared with the code.", [CODEMAP_BUILT, MERGE_FINISHED];
    OwnerAppeals, "owner_appeals", "Number of appeals to the owner.", [OWNER_APPEAL];
    GuardTriggers, "guard_triggers", "Number of times a guard refused an action.", [GUARD_TRIGGER];
    DidNotHelpShare, "did_not_help_share", "Share of a check's triggers that the center marked 'did not help' (R-089, R-097).", [CHECK_MARKED, CHECK_TRIGGERED, GUARD_TRIGGER];
    RuleViolations, "rule_violations", "Number of rule violations found.", [RULE_VIOLATED];
    LoadedRules, "loaded_rules", "Which rules were loaded into sessions.", [RULES_LOADED, SESSION_STARTED];
    PermanentContextSize, "permanent_context_size", "Size of the permanent context of the agents.", [SESSION_STARTED];
    UnitCost, "unit_cost", "Tokens spent per merged unit by role (center, sub-center, executor, reviewer, other) and the share of runs that ended without a merge.", ["tokens_used", STATUS];
    TestsOutOfGate, "tests_out_of_gate", "The number of tests that left the gate by quarantine and are not released.", [TEST_QUARANTINED];
    CommitToRelease, "commit_to_release", "Per channel (fast: version_published, stable: version_released), the mean milliseconds, over the units released there, from the first journal event naming a commit of the unit to the first release in the channel that holds it.", ["result_handed_in", "unit_gate_ran", SNAPSHOT_GREEN, VERSION_PUBLISHED, VERSION_RELEASED];
    ReleasesPerPeriod, "releases_per_period", "Number of releases per channel (fast: version_published, stable: version_released) in the last 30 days.", [VERSION_PUBLISHED, VERSION_RELEASED];
    UntestedRequirementShare, "untested_requirement_share", "Share of the requirements of the main branch that no test names (R-149); not checked from the journal alone.", ["project_system_switched", "declared_setting_changed"];
}

/// A computed metric value; the third state of R-105 is `NotChecked`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
        assert_eq!(names.len(), 24);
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
    fn unit_cost_serde_name() {
        let json = serde_json::to_string(&MetricId::UnitCost).unwrap_or_default();
        assert_eq!(json, "\"unit_cost\"");
        assert_eq!(serde_json::from_str::<MetricId>(&json).ok(), Some(MetricId::UnitCost));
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

    #[test]
    fn value_names_and_sources() {
        let json = |v: MetricValue| serde_json::to_string(&v).unwrap_or_default();
        assert_eq!(json(MetricValue::NotChecked), "\"not_checked\"");
        assert_eq!(json(MetricValue::NoData), "\"no_data\"");
        assert_eq!(json(MetricValue::Number(1.5)), "{\"number\":1.5}");
        assert_eq!(
            json(MetricValue::Share { part: 1, whole: 2 }),
            "{\"share\":{\"part\":1,\"whole\":2}}"
        );
        assert_eq!(MetricId::UnitWaiting.sources(), [STATUS]);
        assert_eq!(
            MetricId::DidNotHelpShare.sources(),
            [CHECK_MARKED, CHECK_TRIGGERED, GUARD_TRIGGER]
        );
        assert_eq!(MetricId::Repeats.sources(), [RUN_FINISHED]);
    }

    #[test]
    fn kind_names_are_the_contract_with_producers() {
        assert_eq!(crate::kind::STATUS, "status");
        assert_eq!(crate::kind::RUN_FINISHED, "run_finished");
        assert_eq!(crate::kind::RUN_QUEUED, "run_queued");
        assert_eq!(crate::kind::RUN_STARTED, "run_started");
        assert_eq!(crate::kind::RUN_RETURNED, "run_returned");
        assert_eq!(crate::kind::MAIN_STATE, "main_state");
        assert_eq!(crate::kind::SNAPSHOT_GREEN, "snapshot_green");
        assert_eq!(crate::kind::SNAPSHOT_RED, "snapshot_red");
        assert_eq!(crate::kind::MAIN_MOVE_STARTED, "main_move_started");
        assert_eq!(crate::kind::VERSION_RELEASED, "version_released");
        assert_eq!(crate::kind::VERSION_RESTORED, "version_restored");
        assert_eq!(crate::kind::CHECK_MARKED, "check_marked");
        assert_eq!(crate::kind::CHECK_TRIGGERED, "check_triggered");
        assert_eq!(crate::kind::PLAN_CHANGE, "plan_change");
        assert_eq!(crate::kind::OWNER_APPEAL, "inbox_item_added");
        assert_eq!(crate::kind::GUARD_TRIGGER, "guard_trigger");
        assert_eq!(crate::kind::TOKENS_USED, "tokens_used");
        assert_eq!(crate::kind::CODEMAP_BUILT, "codemap_built");
        assert_eq!(crate::kind::MERGE_FINISHED, "merge_finished");
        assert_eq!(crate::kind::RULE_VIOLATED, "rule_violated");
        assert_eq!(crate::kind::RULES_LOADED, "rules_loaded");
        assert_eq!(crate::kind::SESSION_STARTED, "session_started");
    }
}
