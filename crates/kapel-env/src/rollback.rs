//! Package history with restore, and the response to a broken guard: block and restore the previous version.

use serde_json::json;

use crate::devicecheck::EnvEvent;
use crate::package::{InstallError, InstallPlan, Package, Version, plan};

/// A restore is a normal plan that is allowed to go down.
pub type RestorePlan = InstallPlan;

/// Why a restore is impossible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreError {
    NoPrevious,
    Plan(InstallError),
}

impl RestoreError {
    fn reason(&self) -> &'static str {
        match self {
            Self::NoPrevious => "no_previous_version",
            Self::Plan(_) => "invalid_plan",
        }
    }
}

#[derive(Debug, Clone)]
struct Entry {
    package: Package,
    abandoned: bool,
}

/// Installed packages in install order; none is ever dropped, a version left by a restore is marked abandoned.
#[derive(Debug, Clone, Default)]
pub struct PackageHistory {
    entries: Vec<Entry>,
    current: Option<usize>,
}

impl PackageHistory {
    pub fn current(&self) -> Option<&Package> {
        self.current.and_then(|i| self.entries.get(i)).map(|e| &e.package)
    }

    /// The nearest earlier version that was not abandoned.
    pub fn previous(&self) -> Option<&Package> {
        self.previous_index()
            .and_then(|i| self.entries.get(i))
            .map(|e| &e.package)
    }

    fn previous_index(&self) -> Option<usize> {
        let end = self.current?;
        self.entries[..end].iter().rposition(|e| !e.abandoned)
    }

    /// The version must be strictly higher than every version in the history, abandoned ones included,
    /// so an abandoned number is never reused; the package must validate.
    pub fn install(&mut self, package: Package) -> Result<(), InstallError> {
        if self.entries.iter().any(|e| e.package.version >= package.version) {
            return Err(InstallError::Downgrade);
        }
        plan(&package, self.current(), false)?;
        self.entries.push(Entry {
            package,
            abandoned: false,
        });
        self.current = Some(self.entries.len() - 1);
        Ok(())
    }

    /// Moves current back one step, marks the version left as abandoned, returns the plan for it.
    pub fn restore_previous(&mut self) -> Result<RestorePlan, RestoreError> {
        let (prev, cur) = self
            .previous_index()
            .zip(self.current)
            .ok_or(RestoreError::NoPrevious)?;
        let result =
            plan(&self.entries[prev].package, Some(&self.entries[cur].package), true).map_err(RestoreError::Plan)?;
        self.entries[cur].abandoned = true;
        self.current = Some(prev);
        Ok(result)
    }
}

/// What a guard reported; a guard that panics or errors is reported as `Broke` by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardOutcome {
    Passed,
    Broke {
        guard_id: String,
        why: String,
        /// The package version the guard ran on.
        version: Version,
    },
}

/// The decision for the action and what to restore and record.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardResponse {
    pub allow_action: bool,
    pub restored: Option<RestorePlan>,
    pub events: Vec<EnvEvent>,
}

/// A broken guard always blocks the action; the previous version is restored when there is one and the
/// guard ran on the current version, so a repeated report of the same guard restores only once.
/// The fix then goes in as a new higher version through `install`.
pub fn on_guard_result(outcome: GuardOutcome, history: &mut PackageHistory, device: &str) -> GuardResponse {
    let GuardOutcome::Broke { guard_id, why, version } = outcome else {
        return GuardResponse {
            allow_action: true,
            restored: None,
            events: vec![],
        };
    };
    let is_current = history.current().is_some_and(|p| p.version == version);
    let from = Some(version.0);
    let event = |kind: &str, data| EnvEvent {
        kind: kind.into(),
        device: device.into(),
        package_version: from.map(|v| v.to_string()),
        data,
    };
    let mut events = vec![event("guard_broke", json!({ "guard_id": guard_id, "why": why }))];
    if !is_current {
        return GuardResponse {
            allow_action: false,
            restored: None,
            events,
        };
    }
    let restored = history.restore_previous();
    events.push(match &restored {
        Ok(p) => event(
            "package_restored",
            json!({ "guard_id": guard_id, "from": p.from.map(|v| v.0), "to": p.to.0 }),
        ),
        Err(e) => event(
            "package_restore_failed",
            json!({ "guard_id": guard_id, "why": why, "reason": e.reason() }),
        ),
    });
    GuardResponse {
        allow_action: false,
        restored: restored.ok(),
        events,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class::{Class, Element, ElementKind, Topic};
    use crate::package::{PackageError, Version};

    fn pkg(v: u32) -> Package {
        let e = Element {
            id: "g".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: v.to_string(),
        };
        Package {
            version: Version(v),
            elements: vec![e],
            docs: vec![],
        }
    }

    fn history(vs: &[u32]) -> PackageHistory {
        let mut h = PackageHistory::default();
        for v in vs {
            assert_eq!(h.install(pkg(*v)), Ok(()));
        }
        h
    }

    fn cur(h: &PackageHistory) -> Option<u32> {
        h.current().map(|p| p.version.0)
    }

    fn prev(h: &PackageHistory) -> Option<u32> {
        h.previous().map(|p| p.version.0)
    }

    fn broke(version: u32) -> GuardOutcome {
        GuardOutcome::Broke {
            guard_id: "g".into(),
            why: "failed".into(),
            version: Version(version),
        }
    }

    #[test]
    fn broken_guard_blocks_and_goes_back_one_with_two_events() {
        let mut h = history(&[1, 2]);
        let r = on_guard_result(broke(2), &mut h, "dev-a");
        assert!(!r.allow_action);
        assert_eq!(cur(&h), Some(1));
        assert!(
            r.restored
                .is_some_and(|p| p.allow_downgrade && p.from == Some(Version(2)) && p.to == Version(1))
        );
        let kinds: Vec<&str> = r.events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["guard_broke", "package_restored"]);
        assert!(
            r.events
                .iter()
                .all(|e| e.device == "dev-a" && e.data["guard_id"] == json!("g"))
        );
        assert_eq!(
            (&r.events[1].data["from"], &r.events[1].data["to"]),
            (&json!(2), &json!(1))
        );
    }

    #[test]
    fn passed_guard_changes_nothing() {
        let mut h = history(&[1, 2]);
        let r = on_guard_result(GuardOutcome::Passed, &mut h, "dev-a");
        assert!(r.allow_action && r.restored.is_none() && r.events.is_empty());
        assert_eq!(cur(&h), Some(2));
    }

    #[test]
    fn broken_guard_on_first_version_blocks_and_reports_failure() {
        let mut h = history(&[1]);
        let r = on_guard_result(broke(1), &mut h, "dev-a");
        assert!(!r.allow_action && r.restored.is_none());
        let kinds: Vec<&str> = r.events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["guard_broke", "package_restore_failed"]);
        assert!(
            r.events
                .iter()
                .all(|e| e.device == "dev-a" && e.data["guard_id"] == json!("g"))
        );
        assert_eq!(r.events[1].data["reason"], json!("no_previous_version"));
        assert_eq!(r.events[1].data["why"], json!("failed"));
        assert_eq!(cur(&h), Some(1));
    }

    #[test]
    fn events_carry_the_version_the_guard_reported() {
        let mut h = history(&[1, 2, 3]);
        let r = on_guard_result(broke(2), &mut h, "dev-a");
        assert!(!r.events.is_empty());
        assert!(r.events.iter().all(|e| e.package_version.as_deref() == Some("2")));
        assert_eq!(cur(&h), Some(3));
    }

    #[test]
    fn repeated_report_of_one_broken_guard_restores_once() {
        let mut h = history(&[1, 2, 3]);
        let first = on_guard_result(broke(3), &mut h, "dev-a");
        assert!(first.restored.is_some());
        let second = on_guard_result(broke(3), &mut h, "dev-b");
        assert!(!second.allow_action && second.restored.is_none());
        let kinds: Vec<&str> = second.events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["guard_broke"]);
        assert_eq!(cur(&h), Some(2));
        let kept: Vec<bool> = h.entries.iter().map(|e| e.abandoned).collect();
        assert_eq!(kept, [false, false, true]);
    }

    #[test]
    fn fix_after_broken_guard_needs_a_version_above_all() {
        let mut h = history(&[1, 2, 3]);
        on_guard_result(broke(3), &mut h, "dev-a");
        assert_eq!(h.install(pkg(3)), Err(InstallError::Downgrade));
        assert_eq!(h.install(pkg(4)), Ok(()));
        assert_eq!((cur(&h), prev(&h)), (Some(4), Some(2)));
    }

    #[test]
    fn restore_goes_back_by_one_with_a_downgrade_plan() {
        let mut h = history(&[1, 2]);
        let p = h.restore_previous();
        assert!(p.is_ok_and(|p| p.allow_downgrade && p.from == Some(Version(2)) && p.to == Version(1)));
        assert_eq!((cur(&h), prev(&h)), (Some(1), None));
    }

    #[test]
    fn restore_without_previous_is_refused() {
        assert_eq!(
            PackageHistory::default().restore_previous(),
            Err(RestoreError::NoPrevious)
        );
        assert_eq!(history(&[1]).restore_previous(), Err(RestoreError::NoPrevious));
    }

    #[test]
    fn after_restore_higher_install_works_and_lower_is_refused() {
        let mut h = history(&[1, 2, 3]);
        assert!(h.restore_previous().is_ok());
        assert_eq!(h.install(pkg(2)), Err(InstallError::Downgrade));
        assert_eq!(h.install(pkg(1)), Err(InstallError::Downgrade));
        let bad = Package {
            version: Version(4),
            elements: vec![],
            docs: vec![],
        };
        assert_eq!(h.install(bad), Err(InstallError::Invalid(PackageError::NoElements)));
        assert_eq!(cur(&h), Some(2));
        assert_eq!(h.install(pkg(4)), Ok(()));
        assert_eq!((cur(&h), prev(&h)), (Some(4), Some(2)));
    }

    #[test]
    fn abandoned_version_number_is_never_reused() {
        let mut h = history(&[1, 2, 3]);
        assert!(h.restore_previous().is_ok());
        assert_eq!(h.install(pkg(3)), Err(InstallError::Downgrade));
        assert_eq!(h.entries.len(), 3);
        assert_eq!((cur(&h), prev(&h)), (Some(2), Some(1)));
        assert_eq!(h.install(pkg(4)), Ok(()));
        assert_eq!(cur(&h), Some(4));
    }

    #[test]
    fn restore_twice_walks_back_two_steps() {
        let mut h = history(&[1, 2, 3]);
        assert!(h.restore_previous().is_ok());
        assert!(h.restore_previous().is_ok());
        assert_eq!(cur(&h), Some(1));
    }

    #[test]
    fn abandoned_version_stays_in_history_and_is_not_previous() {
        let mut h = history(&[1, 2, 3]);
        assert!(h.restore_previous().is_ok());
        assert_eq!(h.install(pkg(4)), Ok(()));
        let kept: Vec<(u32, bool)> = h.entries.iter().map(|e| (e.package.version.0, e.abandoned)).collect();
        assert_eq!(kept, [(1, false), (2, false), (3, true), (4, false)]);
        assert_eq!(prev(&h), Some(2));
    }
}
