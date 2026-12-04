//! The numeric settings of a project: the page rows and the owner's change, with their history (R-106).

use crate::backend::registered;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::Recorded;
use kapel_link::{Done, LimitChange, LimitRow};
use kapel_metrics::settings::{Change, DEFAULTS, Settings};
use kapel_wire::settingslog::{SettingsLogError, change_setting, settings_from_events};

/// A journal whose setting records do not rebuild is not the asker's fault: it answers `Unavailable`.
fn settings(events: &[Recorded], project: &str) -> Result<Settings, Refusal> {
    settings_from_events(events, project).map_err(|e| Refusal::Unavailable(e.to_string()))
}

fn shown(change: &Change) -> LimitChange {
    LimitChange {
        was: change.was,
        became: change.became,
        who: change.who.clone(),
        why: change.why.clone(),
        at_ms: change.at_ms,
    }
}

/// One row for each built-in setting: the project's current value and its changes in order.
pub fn rows(events: &[Recorded], project: &str) -> Result<Vec<LimitRow>, Refusal> {
    let settings = settings(events, project)?;
    let row = |(name, default): &(&str, u64)| LimitRow {
        name: name.to_string(),
        value: settings.get(name).unwrap_or(*default),
        history: settings.history_of(name).map(shown).collect(),
    };
    Ok(DEFAULTS.iter().map(row).collect())
}

/// Records the owner's change of one setting of a registered project; a refusal records nothing.
pub fn change(core: &mut Core, project: &str, name: &str, value: u64, why: &str, at_ms: u64) -> Result<Done, Refusal> {
    if !registered(core.events_after(0), project) {
        return Err(Refusal::Refused(format!("no project {project}")));
    }
    let mut settings = settings(core.events_after(0), project)?;
    change_setting(core, &mut settings, project, name, value, "owner", why, at_ms).map_err(|error| match error {
        SettingsLogError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    })?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

#[cfg(test)]
mod tests {
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_core::pages::{Pages, Refusal};
    use kapel_link::{Action, LimitChange, LimitRow, Page, Query};
    use kapel_metrics::settings::DEFAULTS;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-limits-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": package});
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": "project_registered", "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok((dir, core))
    }

    fn set(project: &str, name: &str, value: u64, why: &str) -> Action {
        Action::SetLimit {
            project: project.into(),
            name: name.into(),
            value,
            why: why.into(),
        }
    }

    fn page(core: &mut Core, project: &str) -> Result<Vec<LimitRow>, Refusal> {
        let query = Query::ProjectLimits {
            project: project.into(),
        };
        match Backend::new(NoLive).page(core, &query)? {
            Page::ProjectLimits(rows) => Ok(rows),
            other => Err(Refusal::Unavailable(format!("{other:?}"))),
        }
    }

    #[test]
    fn a_change_shows_a_history_entry_with_all_five_fields() -> R {
        let (_dir, mut core) = open("change")?;
        let done = Backend::new(NoLive).act(&mut core, &set("p", "merge_window", 6, "room"));
        let done = done.map_err(|e| format!("{e:?}"))?;
        assert_eq!(done.seq, core.events_after(0).last().map(|r| r.event().seq));
        let rows = page(&mut core, "p").map_err(|e| format!("{e:?}"))?;
        let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, DEFAULTS.iter().map(|(n, _)| *n).collect::<Vec<_>>());
        let row = rows.iter().find(|r| r.name == "merge_window").ok_or("no row")?;
        let at_ms = row.history.first().map_or(0, |c| c.at_ms);
        assert!(at_ms > 0);
        let want = LimitChange {
            was: 4,
            became: 6,
            who: "owner".into(),
            why: "room".into(),
            at_ms,
        };
        assert_eq!((row.value, row.history.as_slice()), (6, [want].as_slice()));
        Ok(())
    }

    #[test]
    fn refusals_leave_the_journal_unchanged() -> R {
        let (_dir, mut core) = open("refused")?;
        let before = core.events_after(0).len();
        for (action, text) in [
            (set("p", "nope", 6, "room"), "unknown setting: nope"),
            (set("p", "merge_window", 4, "room"), "already that"),
            (set("p", "merge_window", 6, " "), "why must not be empty"),
            (set("p", "rules_core_limit", 150, "shorter"), "rules_core_limit"),
            (set("p", "device_silent_secs", 0, "off"), "must not be zero"),
            (set("q", "merge_window", 6, "room"), "no project q"),
        ] {
            let refused = Backend::new(NoLive).act(&mut core, &action);
            assert!(
                matches!(&refused, Err(Refusal::Refused(m)) if m.contains(text)),
                "{refused:?}"
            );
        }
        assert_eq!(core.events_after(0).len(), before);
        let unknown = page(&mut core, "q");
        assert!(matches!(unknown, Err(Refusal::Refused(_))), "{unknown:?}");
        Ok(())
    }

    #[test]
    fn a_corrupt_setting_record_makes_the_page_and_the_change_unavailable() -> R {
        let unparsed = json!({"name": "merge_window"});
        let unknown = json!({"name": "nope", "was": 1, "became": 2, "who": "owner", "why": "x", "at_ms": 1});
        for (name, data) in [("unparsed", unparsed), ("unreplayed", unknown)] {
            let (_dir, mut core) = open(name)?;
            let who = json!({"role": "program"});
            let event = json!({"seq": 0, "kind": "setting_changed", "project": "p", "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
            let before = core.events_after(0).len();
            let shown = page(&mut core, "p");
            assert!(matches!(shown, Err(Refusal::Unavailable(_))), "{shown:?}");
            let changed = Backend::new(NoLive).act(&mut core, &set("p", "merge_window", 6, "room"));
            assert!(matches!(changed, Err(Refusal::Unavailable(_))), "{changed:?}");
            assert_eq!(core.events_after(0).len(), before);
        }
        Ok(())
    }
}
