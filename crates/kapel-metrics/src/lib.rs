//! Metrics computed from the journal: the catalogue of 19 metrics and the value type (R-105).

pub mod branch;
pub mod catalogue;
pub mod settings;
pub mod waiting;

/// Journal event kinds the metrics read: the contract with the producers, shared by the catalogue and the functions.
pub mod kind {
    pub const STATUS: &str = kapel_journal::state::STATUS_KIND;
    pub const RUN_FINISHED: &str = "run_finished";
    /// Data field `state`: green, red or unknown (unknown means not checked).
    pub const MAIN_STATE: &str = "main_state";
    pub const RELEASE: &str = "release";
    pub const CHECK_MARKED: &str = "check_marked";
}
pub use branch::{MainState, failed_release_share, green_share, green_share_known, mean_recovery, recovery_times};
pub use catalogue::{MetricId, MetricValue};
pub use settings::{Change, Settings, SettingsError};
pub use waiting::{EventView, attempts_per_unit, rework_share, waiting_per_unit};
