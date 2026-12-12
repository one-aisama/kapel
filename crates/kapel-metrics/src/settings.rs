//! Settings with built-in defaults and a history of changes (R-106).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Built-in defaults. Every value is a placeholder that metrics may refine later.
pub const DEFAULTS: &[(&str, u64)] = &[
    // Minutes a dirty checkout of the main branch may hold merges before the owner is told.
    ("dirty_checkout_notice_minutes", 15),
    // Share of a check's triggers in percent above which it is fixed (R-089).
    ("check_not_helped_percent", 10),
    // Maximum lines of code and tests in one unit (placeholder, refinable by metrics).
    ("unit_size_limit", 100),
    // Largest edit that counts as small and obvious (placeholder, refinable by metrics).
    ("small_edit_lines", 30),
    // Run length in seconds up to which a run is short (placeholder, refinable by metrics).
    ("short_run_seconds", 120),
    // Seconds a device that answered busy is tried after the others.
    ("busy_device_memory_secs", 300),
    // Minutes a device that cannot make the Python environment of a project is left out of its placement.
    ("device_env_unfit_minutes", 30),
    // Minutes a gate or merge run may find no place on any device before the owner is told once.
    ("gate_busy_notice_minutes", 30),
    // Initial size of the merge check window (placeholder, refinable by metrics).
    ("merge_window", 4),
    // Merge check window after a failed merge: 0 halves it, N jumps to N (R-074).
    ("merge_window_shrink", 0),
    // Items added to the merge check window after a merged change (R-074).
    ("merge_window_grow", 1),
    // Red attempts after which a unit is cut finer (placeholder, refinable by metrics).
    ("stuck_red_attempts", 3),
    // Cuts of a unit in a row after which it is stuck (R-048).
    ("cuts_before_stuck", 2),
    // Red attempts in a row on the same failed steps, after a cut, that count as no movement (R-048).
    ("no_movement_attempts", 3),
    // Minutes without an event of its own after which a running unit counts as without movement (R-119).
    ("no_movement_minutes", 60),
    // Ended waves in a row that list an item as open after which it is recorded as stalled (R-043).
    ("stalled_waves", 2),
    // Plan volatility share in percent that raises a signal (placeholder, refinable by metrics).
    ("plan_volatility_percent", 50),
    // Appeals to the owner per day that raise a signal (placeholder, refinable by metrics).
    ("owner_appeal_per_day", 20),
    // Usage percent of the plan window at which agents stop taking work (placeholder, refinable by metrics).
    ("usage_stop_percent", 99),
    // Seconds added after the usage window resets before agents wake (placeholder, refinable by metrics).
    ("wake_margin_secs", 300),
    // Failed reviews of the Base version after which the owner may accept it (R-106, R-028).
    ("base_review_rounds", 4),
    // Longest rules core in lines (R-085).
    ("rules_core_limit", 200),
    // Days a project build folder may stay unused before the program removes it (placeholder, refinable by metrics).
    ("unused_build_days", 7),
    // Seconds a gate step may run when the project declares no longest time (placeholder, refinable by metrics).
    ("gate_check_timeout_secs", 600),
    // Seconds a run may wait before it is raised in the order (R-066).
    ("run_aging_secs", 600),
    // Seconds between two sign-of-life probes of a device (placeholder, refinable by metrics).
    ("device_probe_secs", 30),
    // Seconds without a sign of life after which a device has vanished (R-063).
    ("device_silent_secs", 120),
    // Seconds between two load measurements of a device (placeholder, refinable by metrics).
    ("device_load_secs", 30),
    // Free memory in MB below which a measured device takes no new run (R-067).
    ("device_min_free_memory_mb", 512),
    // Retries of a line lost with its device before the unit goes to the center (placeholder, refinable by metrics).
    ("device_loss_retries", 2),
    // Longest file a session may read whole (placeholder, refinable by metrics).
    ("read_limit_lines", 400),
    // Seconds between two checks of the card of a device in the pool (R-062).
    ("device_check_secs", 3600),
    // Seconds without an event after which a working session counts as silent; 0 switches the check off (R-101).
    ("session_silent_secs", 1800),
    // Seconds before a failed removal of the folders of a unit is tried again (placeholder, refinable by metrics).
    ("unit_folder_retry_secs", 300),
    // Most sub-centers working at once (R-016).
    ("max_subcenters", 2),
    // Line runs after which a sub-center ends with its report (R-016).
    ("subcenter_line_cap", 15),
    // Seconds the prompt cache of a waiting session lives before it expires (R-091).
    ("cache_ttl_secs", 3600),
    // Minutes a hosted session with nothing to do stays open before it is closed; 0 switches this off (R-091).
    ("session_idle_minutes", 10),
    // Identical recorded answers of the center to one signal kind that make it a script (R-091).
    ("script_after_repeats", 3),
    // Longest estimated length in seconds of one part of a listed suite (R-071).
    ("run_part_secs", 120),
    // Minutes a pending view request waits behind cases before the center retells it first (R-016, R-091).
    ("view_wait_minutes", 10),
    // Most edit units one original unit gets from its reviews; the rest of the findings go to the project's notes (R-051, R-058).
    ("edit_units_per_unit", 3),
];

/// Prefix of the per-project run share settings; a project that has none has weight 1 (R-066).
pub const PROJECT_WEIGHT_PREFIX: &str = "project_weight_";

/// List settings: known names with no built-in default; the project's system sets the value (R-106).
pub const LIST_SETTINGS: &[&str] = &["required_systems"];

/// Why a settings operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    #[error("unknown setting: {0}")]
    UnknownName(String),
    #[error("who must not be empty")]
    EmptyWho,
    #[error("why must not be empty")]
    EmptyWhy,
    #[error("value of {0} is already that")]
    SameValue(String),
    #[error("history of {name} does not match: was {was}, current {current}")]
    WasMismatch { name: String, was: u64, current: u64 },
    #[error("history of {name} does not match: was {was:?}, current {current:?}")]
    ListWasMismatch {
        name: String,
        was: Vec<String>,
        current: Vec<String>,
    },
    #[error("list of {0} must not be empty")]
    EmptyList(String),
    #[error("list of {0} must not hold a blank item")]
    BlankItem(String),
}

/// One recorded change of a setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub name: String,
    pub was: u64,
    pub became: u64,
    pub who: String,
    pub why: String,
    pub at_ms: u64,
}

/// One recorded change of a list setting; `was` is empty when the list was not set before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListChange {
    pub name: String,
    pub was: Vec<String>,
    pub became: Vec<String>,
    pub who: String,
    pub why: String,
    pub at_ms: u64,
}

/// Current setting values and the history of their changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    values: BTreeMap<String, u64>,
    history: Vec<Change>,
    lists: BTreeMap<String, Vec<String>>,
    list_history: Vec<ListChange>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::with_defaults(DEFAULTS)
    }
}

impl Settings {
    /// Settings holding the given defaults and no history.
    pub fn with_defaults(defaults: &[(&str, u64)]) -> Settings {
        let values = defaults.iter().map(|(n, v)| (n.to_string(), *v)).collect();
        Settings {
            values,
            history: Vec::new(),
            lists: BTreeMap::new(),
            list_history: Vec::new(),
        }
    }

    /// Current value; `None` for an unknown name.
    pub fn get(&self, name: &str) -> Option<u64> {
        let weight = name.starts_with(PROJECT_WEIGHT_PREFIX).then_some(1);
        self.values.get(name).copied().or(weight)
    }

    /// Built-in default; `None` for an unknown name.
    pub fn default_of(name: &str) -> Option<u64> {
        DEFAULTS.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    /// Change a value and record who, why and when; the caller gives the time.
    pub fn change(&mut self, name: &str, new: u64, who: &str, why: &str, at_ms: u64) -> Result<(), SettingsError> {
        let was = self
            .get(name)
            .ok_or_else(|| SettingsError::UnknownName(name.to_string()))?;
        check_author(who, why)?;
        if was == new {
            return Err(SettingsError::SameValue(name.to_string()));
        }
        self.values.insert(name.to_string(), new);
        self.history.push(Change {
            name: name.into(),
            was,
            became: new,
            who: who.into(),
            why: why.into(),
            at_ms,
        });
        Ok(())
    }

    /// All changes in order.
    pub fn history(&self) -> &[Change] {
        &self.history
    }

    /// Changes of one setting in order.
    pub fn history_of<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Change> {
        self.history.iter().filter(move |c| c.name == name)
    }

    /// Current list value; `None` until set and for an unknown name.
    pub fn get_list(&self, name: &str) -> Option<&[String]> {
        self.lists.get(name).map(Vec::as_slice)
    }

    /// Change a list value and record who, why and when; the order of items is part of the value.
    pub fn change_list(
        &mut self,
        name: &str,
        new: &[String],
        who: &str,
        why: &str,
        at_ms: u64,
    ) -> Result<(), SettingsError> {
        if !LIST_SETTINGS.contains(&name) {
            return Err(SettingsError::UnknownName(name.to_string()));
        }
        check_author(who, why)?;
        if new.is_empty() {
            return Err(SettingsError::EmptyList(name.to_string()));
        }
        if new.iter().any(|item| item.trim().is_empty()) {
            return Err(SettingsError::BlankItem(name.to_string()));
        }
        if self.get_list(name) == Some(new) {
            return Err(SettingsError::SameValue(name.to_string()));
        }
        let was = self.lists.insert(name.to_string(), new.to_vec()).unwrap_or_default();
        self.list_history.push(ListChange {
            name: name.into(),
            was,
            became: new.to_vec(),
            who: who.into(),
            why: why.into(),
            at_ms,
        });
        Ok(())
    }

    /// All list changes in order.
    pub fn list_history(&self) -> &[ListChange] {
        &self.list_history
    }

    /// Changes of one list setting in order.
    pub fn list_history_of<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a ListChange> {
        self.list_history.iter().filter(move |c| c.name == name)
    }

    /// Rebuild the state from a history; a change whose `was` differs from the replayed value is refused.
    pub fn replay(defaults: &[(&str, u64)], changes: &[Change]) -> Result<Settings, SettingsError> {
        let mut s = Settings::with_defaults(defaults);
        for c in changes {
            let current = s
                .get(&c.name)
                .ok_or_else(|| SettingsError::UnknownName(c.name.clone()))?;
            if current != c.was {
                return Err(SettingsError::WasMismatch {
                    name: c.name.clone(),
                    was: c.was,
                    current,
                });
            }
            s.change(&c.name, c.became, &c.who, &c.why, c.at_ms)?;
        }
        Ok(s)
    }

    /// Apply a list history on top of this state; a change whose `was` differs from the current list is refused.
    pub fn replay_lists(mut self, changes: &[ListChange]) -> Result<Settings, SettingsError> {
        for c in changes {
            if !LIST_SETTINGS.contains(&c.name.as_str()) {
                return Err(SettingsError::UnknownName(c.name.clone()));
            }
            let current = self.get_list(&c.name).unwrap_or_default();
            if current != c.was.as_slice() {
                return Err(SettingsError::ListWasMismatch {
                    name: c.name.clone(),
                    was: c.was.clone(),
                    current: current.to_vec(),
                });
            }
            self.change_list(&c.name, &c.became, &c.who, &c.why, c.at_ms)?;
        }
        Ok(self)
    }
}

/// Refuse a change that does not say who made it and why.
fn check_author(who: &str, why: &str) -> Result<(), SettingsError> {
    if who.trim().is_empty() {
        return Err(SettingsError::EmptyWho);
    }
    if why.trim().is_empty() {
        return Err(SettingsError::EmptyWhy);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_readable() {
        let s = Settings::default();
        assert_eq!(s.get("unit_size_limit"), Some(100));
        let want = [
            ("unit_size_limit", 100),
            ("small_edit_lines", 30),
            ("short_run_seconds", 120),
            ("merge_window", 4),
            ("merge_window_shrink", 0),
            ("merge_window_grow", 1),
            ("stuck_red_attempts", 3),
            ("cuts_before_stuck", 2),
            ("no_movement_attempts", 3),
            ("no_movement_minutes", 60),
            ("stalled_waves", 2),
            ("plan_volatility_percent", 50),
            ("owner_appeal_per_day", 20),
            ("unused_build_days", 7),
            ("gate_check_timeout_secs", 600),
            ("read_limit_lines", 400),
            ("unit_folder_retry_secs", 300),
            ("session_silent_secs", 1800),
            ("dirty_checkout_notice_minutes", 15),
        ];
        for (name, value) in want {
            assert_eq!(s.get(name), Some(value), "{name}");
        }
        assert_eq!(s.get("edit_units_per_unit"), Some(3));
        assert_eq!(s.get("nope"), None);
        assert_eq!(Settings::default_of("merge_window"), Some(4));
        assert_eq!(Settings::default_of("base_review_rounds"), Some(4));
    }

    #[test]
    fn usage_defaults_and_recorded_change() {
        assert_eq!(Settings::default_of("usage_stop_percent"), Some(99));
        assert_eq!(Settings::default_of("wake_margin_secs"), Some(300));
        let mut s = Settings::default();
        assert_eq!(s.change("usage_stop_percent", 95, "center", "safer", 9), Ok(()));
        assert_eq!(s.history().len(), 1);
        assert_eq!(s.history()[0].name, "usage_stop_percent");
        assert_eq!(s.history()[0].was, 99);
        assert_eq!(s.history()[0].became, 95);
    }

    #[test]
    fn rules_core_limit_default_and_recorded_change() {
        assert_eq!(Settings::default_of("rules_core_limit"), Some(200));
        let mut s = Settings::default();
        assert_eq!(s.get("rules_core_limit"), Some(200));
        assert_eq!(s.change("rules_core_limit", 150, "center", "shorter", 5), Ok(()));
        let changes: Vec<(u64, u64)> = s.history_of("rules_core_limit").map(|c| (c.was, c.became)).collect();
        assert_eq!(changes, vec![(200, 150)]);
    }

    #[test]
    fn device_loop_defaults_and_changes() {
        let want = [
            ("device_probe_secs", 30),
            ("device_silent_secs", 120),
            ("device_load_secs", 30),
            ("device_min_free_memory_mb", 512),
            ("device_loss_retries", 2),
        ];
        let mut s = Settings::default();
        for (name, value) in want {
            assert_eq!(Settings::default_of(name), Some(value), "{name}");
            assert_eq!(s.get(name), Some(value), "{name}");
            assert_eq!(s.change(name, value + 1, "owner", "tune", 1), Ok(()), "{name}");
            assert_eq!(s.get(name), Some(value + 1), "{name}");
        }
        assert_eq!(s.history().len(), want.len());
    }

    #[test]
    fn subcenter_wake_and_script_defaults() {
        let want = [
            ("max_subcenters", 2),
            ("subcenter_line_cap", 15),
            ("cache_ttl_secs", 3600),
            ("script_after_repeats", 3),
            ("session_idle_minutes", 10),
        ];
        let s = Settings::default();
        for (name, value) in want {
            assert_eq!(Settings::default_of(name), Some(value), "{name}");
            assert_eq!(s.get(name), Some(value), "{name}");
        }
    }

    #[test]
    fn dirty_checkout_notice_default_and_recorded_change() {
        assert_eq!(Settings::default_of("dirty_checkout_notice_minutes"), Some(15));
        let mut s = Settings::default();
        assert_eq!(
            s.change("dirty_checkout_notice_minutes", 30, "owner", "calmer", 7),
            Ok(())
        );
        assert_eq!(s.get("dirty_checkout_notice_minutes"), Some(30));
        let changes: Vec<(u64, u64)> = s
            .history_of("dirty_checkout_notice_minutes")
            .map(|c| (c.was, c.became))
            .collect();
        assert_eq!(changes, vec![(15, 30)]);
    }

    #[test]
    fn change_records_all_fields() {
        let mut s = Settings::default();
        assert_eq!(s.change("merge_window", 6, "center", "more room", 7), Ok(()));
        assert_eq!(s.get("merge_window"), Some(6));
        let want = Change {
            name: "merge_window".into(),
            was: 4,
            became: 6,
            who: "center".into(),
            why: "more room".into(),
            at_ms: 7,
        };
        assert_eq!(s.history(), &[want]);
    }

    #[test]
    fn bad_changes_are_errors_and_keep_history() {
        let mut s = Settings::default();
        assert_eq!(
            s.change("nope", 1, "a", "b", 0),
            Err(SettingsError::UnknownName("nope".into()))
        );
        assert_eq!(s.change("merge_window", 5, "", "b", 0), Err(SettingsError::EmptyWho));
        assert_eq!(s.change("merge_window", 5, "a", " \t", 0), Err(SettingsError::EmptyWhy));
        assert_eq!(
            s.change("merge_window", 4, "a", "b", 0),
            Err(SettingsError::SameValue("merge_window".into()))
        );
        assert!(s.history().is_empty());
        assert_eq!(s.get("merge_window"), Some(4));
    }

    fn changed() -> Settings {
        let mut s = Settings::default();
        assert_eq!(s.change("merge_window", 6, "center", "more room", 7), Ok(()));
        assert_eq!(s.change("small_edit_lines", 40, "center", "wider", 8), Ok(()));
        assert_eq!(s.change("merge_window", 8, "center", "even more", 9), Ok(()));
        s
    }

    #[test]
    fn history_of_filters_by_name() {
        let s = changed();
        let became: Vec<u64> = s.history_of("merge_window").map(|c| c.became).collect();
        assert_eq!(became, vec![6, 8]);
        assert_eq!(s.history_of("small_edit_lines").count(), 1);
        assert_eq!(s.history_of("nope").count(), 0);
    }

    #[test]
    fn replay_rebuilds_settings_and_history() {
        let s = changed();
        assert_eq!(Settings::replay(DEFAULTS, s.history()), Ok(s));
    }

    #[test]
    fn replay_rejects_wrong_was_and_unknown_name() {
        let s = changed();
        let mut bad = s.history().to_vec();
        bad[2].was = 9;
        assert_eq!(
            Settings::replay(DEFAULTS, &bad),
            Err(SettingsError::WasMismatch {
                name: "merge_window".into(),
                was: 9,
                current: 6
            })
        );
        bad[0].name = "nope".into();
        assert_eq!(
            Settings::replay(DEFAULTS, &bad),
            Err(SettingsError::UnknownName("nope".into()))
        );
    }

    #[test]
    fn change_json_round_trip() {
        let s = changed();
        let json = serde_json::to_string(&s.history()[0]).unwrap_or_default();
        assert_eq!(serde_json::from_str::<Change>(&json).ok().as_ref(), s.history().first());
        assert!(serde_json::from_str::<Change>(&json.replace('}', ",\"x\":1}")).is_err());
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| i.to_string()).collect()
    }

    #[test]
    fn list_changes_are_recorded_and_order_counts() {
        let mut s = Settings::default();
        assert_eq!(s.get_list("required_systems"), None);
        assert_eq!(s.get_list("nope"), None);
        let first = list(&["linux", "windows"]);
        let second = list(&["windows", "linux"]);
        assert_eq!(s.change_list("required_systems", &first, "owner", "both", 3), Ok(()));
        assert_eq!(s.change_list("required_systems", &second, "center", "order", 4), Ok(()));
        assert_eq!(s.get_list("required_systems"), Some(second.as_slice()));
        let want = ListChange {
            name: "required_systems".into(),
            was: Vec::new(),
            became: first.clone(),
            who: "owner".into(),
            why: "both".into(),
            at_ms: 3,
        };
        assert_eq!(s.list_history().first(), Some(&want));
        assert_eq!(s.list_history().get(1).map(|c| &c.was), Some(&first));
        assert_eq!(s.list_history_of("required_systems").count(), 2);
        assert_eq!(s.list_history_of("nope").count(), 0);
        assert!(s.history().is_empty());
    }

    #[test]
    fn bad_list_changes_are_errors_and_keep_state() {
        let name = "required_systems";
        let mut s = Settings::default();
        let one = list(&["linux"]);
        assert_eq!(s.change_list(name, &one, "owner", "start", 1), Ok(()));
        let before = s.clone();
        let two = list(&["windows"]);
        for unknown in ["nope", "merge_window"] {
            let want = Err(SettingsError::UnknownName(unknown.into()));
            assert_eq!(s.change_list(unknown, &two, "a", "b", 2), want);
        }
        assert_eq!(
            s.change(name, 1, "a", "b", 2),
            Err(SettingsError::UnknownName(name.into()))
        );
        assert_eq!(s.change_list(name, &two, " ", "b", 2), Err(SettingsError::EmptyWho));
        assert_eq!(s.change_list(name, &two, "a", "", 2), Err(SettingsError::EmptyWhy));
        let empty = Err(SettingsError::EmptyList(name.into()));
        assert_eq!(s.change_list(name, &[], "a", "b", 2), empty);
        let blank = Err(SettingsError::BlankItem(name.into()));
        assert_eq!(s.change_list(name, &list(&["linux", " "]), "a", "b", 2), blank);
        let same = Err(SettingsError::SameValue(name.into()));
        assert_eq!(s.change_list(name, &one, "a", "b", 2), same);
        assert_eq!(s, before);
    }

    #[test]
    fn list_change_json_round_trip() {
        let mut s = Settings::default();
        let one = list(&["linux"]);
        assert_eq!(s.change_list("required_systems", &one, "owner", "start", 1), Ok(()));
        let json = serde_json::to_string(&s.list_history()[0]).unwrap_or_default();
        let back = serde_json::from_str::<ListChange>(&json).ok();
        assert_eq!(back.as_ref(), s.list_history().first());
        let extra = format!("{},\"x\":1}}", json.trim_end_matches('}'));
        assert!(serde_json::from_str::<ListChange>(&extra).is_err());
    }

    #[test]
    fn empty_and_blank_are_refused_on_a_list_never_set() {
        let name = "required_systems";
        let mut s = Settings::default();
        let before = s.clone();
        let refused = [
            (list(&[]), SettingsError::EmptyList(name.into())),
            (list(&["linux", " "]), SettingsError::BlankItem(name.into())),
        ];
        for (new, error) in refused {
            assert_eq!(s.change_list(name, &new, "a", "b", 1), Err(error));
            assert_eq!(s, before);
            assert_eq!(s.get_list(name), None);
            assert!(s.history().is_empty());
            assert!(s.list_history().is_empty());
        }
    }

    fn two_list_changes() -> Settings {
        let mut s = changed();
        let (one, two) = (list(&["linux"]), list(&["linux", "windows"]));
        assert_eq!(s.change_list("required_systems", &one, "owner", "start", 10), Ok(()));
        assert_eq!(s.change_list("required_systems", &two, "center", "more", 11), Ok(()));
        s
    }

    fn replay_both(s: &Settings, lists: &[ListChange]) -> Result<Settings, SettingsError> {
        Settings::replay(DEFAULTS, s.history())?.replay_lists(lists)
    }

    #[test]
    fn replay_lists_rebuilds_whole_state() {
        let s = two_list_changes();
        assert_eq!(replay_both(&s, s.list_history()), Ok(s));
    }

    #[test]
    fn replay_lists_rejects_wrong_was() {
        let s = two_list_changes();
        for (index, current) in [(0, list(&[])), (1, list(&["linux"]))] {
            let mut bad = s.list_history().to_vec();
            bad[index].was = list(&["windows"]);
            let want = SettingsError::ListWasMismatch {
                name: "required_systems".into(),
                was: list(&["windows"]),
                current,
            };
            assert_eq!(replay_both(&s, &bad), Err(want));
        }
    }

    #[test]
    fn replay_lists_rejects_unknown_name_and_empty_list() {
        let s = two_list_changes();
        let mut bad = s.list_history().to_vec();
        bad[1].became = Vec::new();
        let empty = SettingsError::EmptyList("required_systems".into());
        assert_eq!(replay_both(&s, &bad), Err(empty));
        bad[0].name = "nope".into();
        let unknown = SettingsError::UnknownName("nope".into());
        assert_eq!(replay_both(&s, &bad), Err(unknown));
    }

    #[test]
    fn replay_lists_refuses_unknown_name_before_comparing_was() {
        let s = two_list_changes();
        let mut bad = s.list_history().to_vec();
        bad[0].name = "nope".into();
        bad[0].was = list(&["windows"]);
        let unknown = SettingsError::UnknownName("nope".into());
        assert_eq!(replay_both(&s, &bad), Err(unknown));
    }
}
