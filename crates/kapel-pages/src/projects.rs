//! The rows of the projects page, folded from the journal (R-127, R-134, R-135).

use kapel_journal::{Recorded, State};
use kapel_link::ProjectRow;
use kapel_model::UnitStatus;
use kapel_project::{archive, projectsystem, registry};
use kapel_sessions::{Group, Registry, sessions_by_state};
use std::collections::BTreeSet;

const RUN_QUEUED: &str = "run_queued";

/// One row for every registered project, in the registry's order.
pub fn project_rows(events: &[Recorded], now_ms: u64) -> Vec<ProjectRow> {
    let overview = sessions_by_state(&Registry::from_events(events), events, &[], now_ms);
    let state = State::from_events(events);
    registry::registry(events)
        .into_iter()
        .map(|reg| {
            let name = reg.card.name;
            let (mut active_sessions, mut needs_owner) = (0, 0);
            for (group, rows) in &overview.groups {
                if *group == Group::Finished {
                    continue;
                }
                let own = rows.iter().filter(|row| row.project == name).map(|_| 1).sum::<u32>();
                active_sessions += own;
                if *group == Group::NeedsOwner {
                    needs_owner = own;
                }
            }
            let running: BTreeSet<&str> = events
                .iter()
                .map(Recorded::event)
                .filter(|event| event.kind == RUN_QUEUED && event.project == name)
                .filter_map(|event| event.unit.as_deref())
                .filter(|unit| {
                    matches!(
                        state.status_in(&name, unit),
                        Some(UnitStatus::Running | UnitStatus::AtGate)
                    )
                })
                .collect();
            ProjectRow {
                system: projectsystem::current_system(&name, events),
                archived: archive::archived(&name, events),
                number: reg.card.number,
                active_sessions,
                needs_owner,
                running_units: running.into_iter().map(|_| 1).sum(),
                name,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use serde_json::{Value, json};
    use std::path::PathBuf;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// Records an event of `project`; `who` is the role and, for a session's event, its number.
    fn put(
        core: &mut Core,
        project: &str,
        kind: &str,
        who: (&str, Option<&str>),
        unit: Option<&str>,
        data: Value,
    ) -> R {
        let who = json!({"role": who.0, "session": who.1});
        let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "unit": unit, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn two_projects_give_two_rows_with_their_counts() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-projects-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let program = ("program", None);
        for (number, name) in [(1, "p"), (2, "q")] {
            let package = json!({"version": 1, "elements": [], "docs": []});
            let card = json!({"number": number, "name": name, "kind": "new", "package": 1});
            let data = json!({"card": card, "package": package});
            put(&mut core, name, "project_registered", program, None, data)?;
        }
        let owner = ("owner", None);
        let system = json!({"system": "web"});
        put(&mut core, "p", projectsystem::SWITCHED, owner, None, system)?;
        let who = serde_json::from_value(json!({"role": "owner"}))?;
        let archived = archive::archive_project("q", core.events_after(0), who).map_err(|e| format!("{e:?}"))?;
        core.record(archived)?;
        // Of p: one session needs the owner, one works, one is finished. Of q: one works.
        let sessions: [(&str, &str, &[&str]); 4] = [
            ("1", "p", &["session_init", "permission_request"]),
            ("2", "p", &["session_init"]),
            ("3", "p", &["session_init", "session_result"]),
            ("4", "q", &["session_init"]),
        ];
        for (number, project, steps) in sessions {
            let data = json!({
                "number": number, "device": "d", "folder": "f", "role": "executor", "model": "m",
                "effort": "low", "permissions": "default", "variant": "executor",
                "system": {"name": "web", "package_version": "1"},
            });
            let executor = ("executor", Some(number));
            put(&mut core, project, "session_created", executor, None, data)?;
            for kind in steps {
                put(&mut core, project, kind, executor, None, json!({"tool": "Bash"}))?;
            }
        }
        // U-1 runs and is queued twice, U-2 is stuck.
        for unit in ["U-1", "U-1", "U-2"] {
            put(&mut core, "p", RUN_QUEUED, program, Some(unit), json!({}))?;
        }
        for (unit, status) in [("U-1", "running"), ("U-2", "stuck")] {
            let data = json!({"status": status});
            put(&mut core, "kapel", "status", program, Some(unit), data)?;
        }
        let row = |name: &str, number, system: Option<&str>, archived, counts: [u32; 3]| ProjectRow {
            name: name.into(),
            number,
            system: system.map(str::to_string),
            archived,
            active_sessions: counts[0],
            needs_owner: counts[1],
            running_units: counts[2],
        };
        let expected = [
            row("p", 1, Some("web"), false, [2, 1, 1]),
            row("q", 2, None, true, [1, 0, 0]),
        ];
        assert_eq!(project_rows(core.events_after(0), 0), expected);
        // A unit at the gate still counts as running.
        let data = json!({"status": "at_gate"});
        put(&mut core, "kapel", "status", program, Some("U-2"), data)?;
        assert_eq!(project_rows(core.events_after(0), 0)[0].running_units, 2);
        Ok(())
    }
}
