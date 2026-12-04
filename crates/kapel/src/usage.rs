//! The usage reading of a local run: of the listed connections, else of the default login or the assumed percent (R-039, R-140).

use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Who};
use kapel_model::Role;
use kapel_plan::UsageReading;
use kapel_wire::usagemeter::{default_login_percent, project_percent};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

const ASSUMED_KEY: &str = "usage_assumed_percent";

/// The `usage_assumed_percent` key of the local config text; other keys are ignored, a bad value is an error.
pub fn assumed_percent(config_text: &str) -> Result<Option<u32>, String> {
    let table: toml::Table = toml::from_str(config_text).map_err(|e| format!("cannot read the local config: {e}"))?;
    let Some(value) = table.get(ASSUMED_KEY) else {
        return Ok(None);
    };
    value
        .as_integer()
        .and_then(|number| u32::try_from(number).ok())
        .filter(|percent| *percent <= 100)
        .map(Some)
        .ok_or_else(|| format!("{ASSUMED_KEY} must be an integer from 0 to 100"))
}

/// The percent of the project's listed connections (R-140). Without a listing: the percent of the default login of
/// this device, which its sessions run on (`runs_default` tells the connections that run on it), else the assumed one.
/// With neither the reading is 0, and the journal says once per project that usage is not read.
pub fn usage_reading(
    core: &mut Core,
    project: &str,
    assumed: Option<u32>,
    runs_default: impl Fn(&str) -> bool,
) -> Result<UsageReading, CoreError> {
    // Seconds, as `resets_at` (the journal's `at_ms` is milliseconds). A clock before the epoch keeps a rejection.
    let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let events = core.events_after(0);
    let read = project_percent(events, project, now_secs, assumed)
        .or_else(|| default_login_percent(events, runs_default, now_secs));
    if let Some(percent) = read.or(assumed) {
        return Ok(UsageReading { percent });
    }
    let noted = core.events_after(0).iter().any(|r| {
        let event = r.event();
        event.kind == "usage_not_read" && event.project == project
    });
    if !noted {
        core.record(draft(project, "usage_not_read", json!({"text": "usage not read"})))?;
    }
    Ok(UsageReading { percent: 0 })
}

/// A program event with seq 0; `Core::record` sets the seq.
fn draft(project: &str, kind: &str, data: Value) -> Event {
    Event {
        seq: 0,
        kind: kind.to_string(),
        project: project.to_string(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::package::{Package, Version};
    use kapel_journal::KAPEL_WIDE;
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::connections::CONNECTIONS_SET;
    use kapel_project::projectsystem::SWITCHED;
    use kapel_project::registry::registration_event;
    use kapel_system::connection::{Connection, added_event};
    use std::path::PathBuf;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> std::io::Result<Self> {
            let dir = std::env::temp_dir().join(format!("kapel-usage-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }

        fn open(&self) -> Result<Core, CoreError> {
            Core::open(&self.0.join("journal.jsonl"))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    type R = Result<(), Box<dyn std::error::Error>>;

    fn limit(core: &mut Core, kind: &str, status: &str) -> Result<(), CoreError> {
        core.record(draft("p", "rate_limit", json!({"kind": kind, "status": status})))?;
        Ok(())
    }

    fn notes(core: &Core) -> Vec<(&str, Role, Option<&Value>)> {
        let events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.kind == "usage_not_read")
            .map(|e| (e.project.as_str(), e.who.role, e.data.as_ref()))
            .collect()
    }

    #[test]
    fn config_key_absent_or_in_range() {
        assert_eq!(assumed_percent(""), Ok(None));
        assert_eq!(assumed_percent("limiter = \"x\""), Ok(None));
        assert_eq!(assumed_percent("usage_assumed_percent = 0\nother = true"), Ok(Some(0)));
        assert_eq!(assumed_percent("usage_assumed_percent = 100"), Ok(Some(100)));
    }

    #[test]
    fn config_bad_value_or_toml_is_an_error() {
        for bad in ["-1", "101", "4294967296", "50.0", "\"50\"", "true", ""] {
            assert!(
                assumed_percent(&format!("usage_assumed_percent = {bad}")).is_err(),
                "{bad}"
            );
        }
        assert!(assumed_percent("not toml [").is_err());
    }

    #[test]
    fn rejected_is_100_despite_a_later_allowed_of_another_kind() -> R {
        let dir = Dir::new("rejected")?;
        let mut core = dir.open()?;
        limit(&mut core, "five_hour", "rejected")?;
        limit(&mut core, "seven_day", "allowed")?;
        assert_eq!(usage_reading(&mut core, "p", Some(40), |_| false)?.percent, 100);
        assert_eq!(usage_reading(&mut core, "p", None, |_| false)?.percent, 100);
        assert!(notes(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_rejection_counts_only_until_its_reset_time() -> R {
        let dir = Dir::new("reset")?;
        let mut core = dir.open()?;
        // Seconds: 1_000_000_000 is long past, 100_000_000_000 is far ahead (yet below the time in milliseconds).
        for (resets_at, percent) in [(1_000_000_000_u64, 40), (100_000_000_000, 100)] {
            let data = json!({"kind": "five_hour", "status": "rejected", "resets_at": resets_at});
            core.record(draft("p", "rate_limit", data))?;
            assert_eq!(
                usage_reading(&mut core, "p", Some(40), |_| false)?.percent,
                percent,
                "{resets_at}"
            );
        }
        limit(&mut core, "five_hour", "rejected")?;
        assert_eq!(usage_reading(&mut core, "p", Some(40), |_| false)?.percent, 100);
        Ok(())
    }

    #[test]
    fn a_later_allowed_of_the_same_kind_clears_the_rejection() -> R {
        let dir = Dir::new("cleared")?;
        let mut core = dir.open()?;
        limit(&mut core, "five_hour", "rejected")?;
        limit(&mut core, "five_hour", "allowed")?;
        assert_eq!(usage_reading(&mut core, "p", Some(40), |_| false)?.percent, 40);
        assert!(notes(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_rejection_before_the_latest_core_start_is_not_counted() -> R {
        let dir = Dir::new("restart")?;
        limit(&mut dir.open()?, "five_hour", "rejected")?;
        assert_eq!(usage_reading(&mut dir.open()?, "p", Some(40), |_| false)?.percent, 40);
        Ok(())
    }

    #[test]
    fn not_read_is_recorded_once_per_project() -> R {
        let dir = Dir::new("once")?;
        let mut core = dir.open()?;
        assert_eq!(usage_reading(&mut core, "p", None, |_| false)?.percent, 0);
        drop(core);
        let mut core = dir.open()?;
        assert_eq!(usage_reading(&mut core, "p", None, |_| false)?.percent, 0);
        let data = json!({"text": "usage not read"});
        assert_eq!(notes(&core), [("p", Role::Program, Some(&data))]);
        usage_reading(&mut core, "q", None, |_| false)?;
        assert_eq!(notes(&core).len(), 2);
        Ok(())
    }

    fn owned(project: &str, kind: &str, data: Value) -> Event {
        let mut event = draft(project, kind, data);
        event.who.role = Role::Owner;
        event
    }

    /// Records connections `a` and `b` on two logins and the project "p", built by "web", that lists both with `a`
    /// primary.
    fn listed(core: &mut Core) -> R {
        for name in ["a", "b"] {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: "h".into(),
                login: name.into(),
                device: "d1".into(),
            }))?;
        }
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let switched = owned("p", SWITCHED, json!({"system": "web"}));
        core.record(registration_event(
            &Registration { card, package },
            switched.who.clone(),
        )?)?;
        core.record(switched)?;
        let listing = json!({"connections": ["a", "b"], "primary": "a"});
        core.record(owned("p", CONNECTIONS_SET, listing))?;
        Ok(())
    }

    #[test]
    fn a_listed_project_reads_its_own_connections() -> R {
        // The rejected connection, then the readings under stop and under hand over.
        for (rejected, stop, hand_over) in [("b", 40, 40), ("a", 100, 40)] {
            let dir = Dir::new(&format!("listed-{rejected}"))?;
            let mut core = dir.open()?;
            listed(&mut core)?;
            let data = json!({"connection": rejected, "kind": "five_hour", "status": "rejected",
                "resets_at": 100_000_000_000_u64});
            core.record(draft("p", "rate_limit", data))?;
            assert_eq!(
                usage_reading(&mut core, "p", Some(40), |_| false)?.percent,
                stop,
                "{rejected}"
            );
            let data = json!({"system": "web", "action": "hand_over"});
            core.record(owned(KAPEL_WIDE, "system_usage_action_set", data))?;
            assert_eq!(
                usage_reading(&mut core, "p", Some(40), |_| false)?.percent,
                hand_over,
                "{rejected}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_project_without_a_listing_reads_the_default_login() -> R {
        let dir = Dir::new("default-login")?;
        let mut core = dir.open()?;
        listed(&mut core)?;
        // "a" runs on the default login of this device, "b" has a mapped folder.
        for (name, percent) in [("a", 99), ("b", 100)] {
            let data = json!({"connection": name, "kind": "five_hour", "status": "allowed",
                "resets_at": 100_000_000_000_u64, "percent": percent});
            core.record(draft("p", "rate_limit", data))?;
        }
        assert_eq!(usage_reading(&mut core, "q", Some(40), |name| name == "a")?.percent, 99);
        assert_eq!(usage_reading(&mut core, "q", None, |name| name == "a")?.percent, 99);
        assert_eq!(usage_reading(&mut core, "q", Some(40), |_| false)?.percent, 40);
        assert!(notes(&core).is_empty());
        Ok(())
    }
}
