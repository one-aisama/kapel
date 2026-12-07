//! A tool a gate run reported as missing is journaled and told to the owner once per project.

use kapel_core::core::{Core, CoreError};
use kapel_env::toolneed::install_note;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_wire::inbox::record_item;
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;

const TOOL_MISSING: &str = "tool_missing";

/// Records each of `tools` not yet told for `project`: one event and one owner notification.
pub fn record_missing_tools(core: &mut Core, project: &str, tools: &[String]) {
    for tool in tools {
        let told = core.events_after(0).iter().map(Recorded::event).any(|event| {
            let named = event.data.as_ref().is_some_and(|data| data["tool"] == tool.as_str());
            event.kind == TOOL_MISSING && event.project == project && named
        });
        if told {
            continue;
        }
        if let Err(error) = tell(core, project, tool) {
            eprintln!("kapel: the missing tool {tool:?} is not recorded: {error}");
        }
    }
}

/// The event and the item are written together, so a told tool always has its item.
fn tell(core: &mut Core, project: &str, tool: &String) -> Result<(), CoreError> {
    let note = install_note(std::slice::from_ref(tool)).unwrap_or_default();
    let id = format!("tool/{project}/{tool}");
    let title = format!("A gate misses a tool, {note}");
    // The closed list of kinds (R-017) has the device as the nearest one for a missing tool.
    let item = InboxItem::new(&id, project, InboxKind::DeviceNeeded, &title, tool)
        .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
    let event = Event {
        seq: 0,
        kind: TOOL_MISSING.to_owned(),
        project: project.to_owned(),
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
        data: Some(json!({"tool": tool, "note": note})),
    };
    core.batch(|core| {
        core.record(event)?;
        record_item(core, &item)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_wire::inbox::waiting_from_events;
    #[cfg(target_os = "linux")]
    use {
        crate::gatejob::{spawn_gate, with_system_checks},
        crate::remoteclone::core_git,
        crate::reviews::{ReviewCtx, Reviews},
        kapel_device::card::Os,
        kapel_model::RunOutcome,
        kapel_runs::local::Limiter,
        kapel_wire::systemchecks::SystemCheck,
        std::sync::{Arc, atomic::AtomicBool},
    };

    #[test]
    fn two_runs_missing_the_same_tool_give_one_event_and_one_notification() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "once")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let tools = ["zip".to_owned()];
        record_missing_tools(&mut core, "p", &tools);
        record_missing_tools(&mut core, "p", &tools);
        let events = core.events_after(0).iter().map(Recorded::event);
        let told: Vec<_> = events.filter(|e| e.kind == TOOL_MISSING).collect();
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].data, Some(json!({"tool": "zip", "note": "install: zip"})));
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_unit_gate_that_misses_a_tool_is_not_red_and_tells_the_owner() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "unitgate")?;
        let (repo, units) = (dir.join("repo"), dir.join("units"));
        std::fs::create_dir_all(&repo)?;
        let git = |args: &[&str]| core_git(&repo, args);
        git(&["init", "-q"])?;
        let ident = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        git(&[&ident[..], &["commit", "-q", "--allow-empty", "-m", "a"]].concat())?;
        let commit = String::from_utf8(git(&["rev-parse", "HEAD"])?)?.trim().to_owned();
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let handed = json!({"seq": 0, "kind": "result_handed_in", "project": "p", "who": {"role": "executor"},
            "data": {"unit": "U-1", "commit": commit, "session": "1"}});
        core.record(serde_json::from_value(handed)?)?;
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", &commit, &commit);
        let ctx = ReviewCtx {
            repo: &repo,
            project: "p",
            env_version: "env-1",
            system: Os::Linux,
        };
        let mut spawn = |_: &[Recorded], unit: &str, commit: &str, cancel: Arc<AtomicBool>| {
            let check = SystemCheck {
                id: "audit".to_owned(),
                script: r#"echo 'missing-tool: bandit' > "$KAPEL_TOOL_REPORT"; exit 69"#.to_owned(),
            };
            let steps = with_system_checks(Vec::new(), "", Ok(vec![check]), 30);
            let (unit, commit, project) = (unit.to_owned(), commit.to_owned(), "p".to_owned());
            let limiter = Limiter::default();
            spawn_gate(
                repo.clone(),
                units.clone(),
                unit,
                commit,
                steps,
                limiter,
                project,
                cancel,
            )
        };
        let ended = |core: &Core| core.events_after(0).iter().find_map(|r| r.event().outcome);
        while ended(&core).is_none() {
            reviews.advance(&mut core, &ctx, &mut spawn);
            std::thread::yield_now();
        }
        assert_eq!(ended(&core), Some(RunOutcome::NoResult));
        let events = core.events_after(0).iter().map(Recorded::event);
        assert_eq!(events.filter(|e| e.kind == TOOL_MISSING).count(), 1);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }
}
