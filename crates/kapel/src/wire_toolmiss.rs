//! A tool a gate run reported as missing is journaled and told to the owner once per project.

use kapel_core::core::{Core, CoreError};
use kapel_env::toolneed::{install_note, tool_setting};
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
    let id = format!("tool/{project}/{tool}");
    let setting = tool_setting(tool);
    // These names are no tools: the check ran and could not judge, so nothing is to be installed.
    let blind = match tool.as_str() {
        "nothing-to-analyse" => Some("there was nothing to analyse"),
        "advisory-list" => Some("there was no usable advisory list"),
        "registry-list" => Some("there was no usable registry list"),
        _ => None,
    };
    let note = match blind {
        Some(_) => None,
        None => install_note(std::slice::from_ref(tool)),
    };
    let title = match (blind, &note, setting) {
        (Some(why), _, setting) => {
            // Checks of both settings report that they had nothing to analyse.
            let setting = setting.unwrap_or("static_analysis or dependency_audit (the one of this check)");
            format!(
                "A check had no result: {why}. \
                 To switch this check off for the project, set {setting} to off with your reason"
            )
        }
        (None, note, setting) => {
            let note = note.as_deref().unwrap_or_default();
            let answer = match setting {
                Some(setting) => format!(
                    "Either {note} (the device card names the tool), \
                     or switch this check off for the project: set {setting} to off with your reason"
                ),
                None => format!("To go on, {note} (the device card names the tool)"),
            };
            format!("The gate could not install {tool}. {answer}")
        }
    };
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
        data: Some(json!({"tool": tool, "note": note, "setting": setting})),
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
    use crate::wire_register::register_event;
    use kapel_pages::declared;
    use kapel_project::card::ProjectKind;
    use kapel_project::systemuse::given_out_event;
    use kapel_system::shipped::DEFAULT_SYSTEM;
    use kapel_wire::inbox::waiting_from_events;
    use kapel_wire::projectlife::switch_project_system;
    use kapel_wire::systemchecks::{SystemChecksError, system_checks};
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
        let data = json!({"tool": "zip", "note": "install: zip", "setting": null});
        assert_eq!(told[0].data, Some(data));
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert!(!waiting[0].title.contains("switch"), "{}", waiting[0].title);
        Ok(())
    }

    #[test]
    fn the_notification_names_both_answers_and_the_off_answer_removes_the_check()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "off")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let owner: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "p", ProjectKind::New, owner.clone())?;
        core.record(registered.ok_or("registered twice")?.1)?;
        switch_project_system(&mut core, "p", owner, DEFAULT_SYSTEM)?;
        let given = given_out_event("p", "U-1", core.events_after(0)).ok_or("no system")?;
        core.record(given)?;
        let analysed = |core: &Core| {
            let checks = system_checks("p", "U-1", core.events_after(0))?;
            Ok::<_, SystemChecksError>(checks.iter().any(|check| check.id == "static-analysis-gate"))
        };
        assert!(analysed(&core)?);
        record_missing_tools(&mut core, "p", &["bandit".to_owned()]);
        let waiting = waiting_from_events(core.events_after(0));
        let title = &waiting.first().ok_or("no notification")?.title;
        for answer in ["install: bandit", "device card", "set static_analysis to off", "reason"] {
            assert!(title.contains(answer), "{title}");
        }
        let why = "no analyser on this device";
        declared::set(&mut core, "p", "static_analysis", "off", why, 1).map_err(|e| format!("{e:?}"))?;
        assert!(!analysed(&core)?);
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        let data = last.data.as_ref().ok_or("no data")?;
        assert_eq!(last.kind, "declared_setting_changed");
        assert_eq!(
            (&data["became"], &data["why"], &data["who"]),
            (&json!("off"), &json!(why), &json!("owner"))
        );
        Ok(())
    }

    #[test]
    fn the_event_and_the_title_name_the_setting_of_the_tool() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "setting")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let cases = [
            ("registry-list", "dependency_audit"),
            ("npm-licence-data", "licence_check"),
        ];
        for (tool, setting) in cases {
            record_missing_tools(&mut core, tool, &[tool.to_owned()]);
            let mut last = core.events_after(0).iter().map(Recorded::event);
            let told = last.rfind(|e| e.kind == TOOL_MISSING).ok_or("no event")?;
            assert_eq!(told.data.as_ref().ok_or("no data")?["setting"], setting);
            let waiting = waiting_from_events(core.events_after(0));
            let answer = format!("set {setting} to off");
            assert!(waiting.iter().any(|item| item.title.contains(&answer)), "{answer}");
        }
        Ok(())
    }

    #[test]
    fn a_check_without_a_result_says_why_and_offers_no_install() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "blind")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let cases = [
            (
                "nothing-to-analyse",
                "nothing to analyse",
                "static_analysis or dependency_audit",
            ),
            (
                "advisory-list",
                "no usable advisory list",
                "set dependency_audit to off",
            ),
            (
                "registry-list",
                "no usable registry list",
                "set dependency_audit to off",
            ),
        ];
        for (name, why, answer) in cases {
            record_missing_tools(&mut core, name, &[name.to_owned()]);
            let waiting = waiting_from_events(core.events_after(0));
            let title = &waiting.iter().find(|item| item.project == name).ok_or("no item")?.title;
            for part in ["no result", why, answer, "reason"] {
                assert!(title.contains(part), "{title}");
            }
            assert!(!title.contains("install"), "{title}");
        }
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
