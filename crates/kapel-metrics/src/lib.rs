//! Metrics computed from the journal: the catalogue of 24 metrics and the value type (R-105, R-153).

pub mod branch;
pub mod catalogue;
pub mod context;
pub mod cost;
mod datafield;
pub mod freshness;
pub mod helpshare;
pub mod load;
pub mod plan;
pub mod projshare;
pub mod release;
pub mod rules;
pub mod settings;
pub mod shortrun;
#[cfg(test)]
mod testjournal;
pub mod threshold;
pub mod waiting;

/// Journal event kinds the metrics read: the contract with the producers, shared by the catalogue and the functions.
pub mod kind {
    pub const STATUS: &str = kapel_journal::state::STATUS_KIND;
    pub const RUN_QUEUED: &str = "run_queued";
    pub const RUN_STARTED: &str = "run_started";
    pub const RUN_FINISHED: &str = "run_finished";
    /// Data field `run` is the run number (unsigned integer).
    pub const RUN_RETURNED: &str = "run_returned";
    /// Data field `state`: green, red or unknown (unknown means not checked).
    pub const MAIN_STATE: &str = "main_state";
    /// A full run of the main branch passed: the branch is green.
    pub const SNAPSHOT_GREEN: &str = "snapshot_green";
    /// A full run of the main branch failed: the branch is red.
    pub const SNAPSHOT_RED: &str = "snapshot_red";
    /// A merge moves the main branch; merges with no state at all mean the branch was not checked.
    pub const MAIN_MOVE_STARTED: &str = "main_move_started";
    /// A version released to the fast channel; data `version` and `commit`.
    pub const VERSION_PUBLISHED: &str = "version_published";
    pub const VERSION_RELEASED: &str = "version_released";
    /// A release judged bad and rolled back.
    pub const VERSION_RESTORED: &str = "version_restored";
    /// One 'did not help' mark set by the center; data `check` (check name) and `reason` (text, required).
    pub const CHECK_MARKED: &str = "check_marked";
    /// One trigger of a check; data `check`.
    pub const CHECK_TRIGGERED: &str = "check_triggered";
    /// Data field `change`: added, removed or changed; for added, an optional `parent`, a string or a list of strings.
    pub const PLAN_CHANGE: &str = "plan_change";
    /// An appeal to the owner: an item added to the inbox, recorded with role program; its answer is another kind.
    pub const OWNER_APPEAL: &str = "inbox_item_added";
    /// A guard refused an action; with the optional data `check` it also counts as a trigger of that check.
    pub const GUARD_TRIGGER: &str = "guard_trigger";
    /// Data field `tokens` (u64); the role is the event's `who.role`.
    pub const TOKENS_USED: &str = "tokens_used";
    /// The context a session has used: data `used` and `available` (unsigned integers).
    pub const CONTEXT_USE: &str = "context_use";
    pub const CODEMAP_BUILT: &str = "codemap_built";
    pub const MERGE_FINISHED: &str = "merge_finished";
    /// Data field `rule`, the rule name.
    pub const RULE_VIOLATED: &str = "rule_violated";
    /// Data field `rules`, a list of rule names; the session is `who.session`. When the harness cannot give a field,
    /// data `no_data` lists the names of those fields (here `["rules"]`). The harness wrapper is named by `who.env`,
    /// so there is no data field for it. A session with a session_started event and no usable rules_loaded event counts
    /// as 'no data' too.
    pub const RULES_LOADED: &str = "rules_loaded";
    /// Data field `context_chars` is the size of the agent's permanent context in characters (unsigned integer); the
    /// role is the event's `who.role`. Data `no_data` listing "context_chars" means the harness could not give it (the
    /// wrapper is named by `who.env`). The event also makes its session known to loaded rules, so a session without a
    /// usable rules_loaded event shows 'no data'.
    pub const SESSION_STARTED: &str = "session_started";
    /// Data `test` (name) and `on` (true: taken out of the gate, false: released).
    pub const TEST_QUARANTINED: &str = "test_quarantined";
}
pub use branch::{MainState, failed_release_share, green_share, green_share_known, mean_recovery, recovery_times};
pub use catalogue::{MetricId, MetricValue};
pub use context::{ContextSize, context_size, context_sizes, largest_context};
pub use cost::{CostRole, TokenRecord, UnitCost, unit_cost, unmerged_run_share};
pub use freshness::{CodemapTimes, Freshness, code_map_staleness, codemap_times, freshness};
pub use helpshare::{CheckCounts, check_counts, did_not_help_share, overall_did_not_help};
pub use load::{RunSpan, device_load, run_spans, tests_out_of_gate};
pub use plan::{
    PlanChange, Window, count_kind, guard_triggers, items_without_parent, owner_appeals, plan_growth, plan_volatility,
};
pub use projshare::{finished_runs, project_share};
pub use release::{ReleaseMetrics, release_metrics};
pub use rules::{
    LoadedRules, RulesLoaded, loaded_rules, never_loaded, rule_violations, rules_loaded, total_violations,
    violated_rules,
};
pub use settings::{Change, LIST_SETTINGS, ListChange, Settings, SettingsError};
pub use shortrun::{RunTimes, is_short, run_times, short_run_waiting, wait_ms};
pub use threshold::{
    Direction, JOURNAL_WRITE_FAILURE, Rule, Signal, ThresholdError, evaluate, journal_failure_signal, signal_event_data,
};
pub use waiting::{EventView, attempts_per_unit, rework_share, waiting_per_unit};
