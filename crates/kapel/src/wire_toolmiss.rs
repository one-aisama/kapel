//! A tool a gate run reported as missing is journaled and told to the owner once per owner answer.

use kapel_core::core::{Core, CoreError};
use kapel_env::toolanswers::{tool_answers, ways_out};
use kapel_env::toolneed::{INSTALL_FAILED, install_note, nothing_to_install, tool_setting};
use kapel_gate::steps::Gate;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_word::{InboxItem, InboxKind};
use serde_json::{Value, json};

const TOOL_MISSING: &str = "tool_missing";
const GATE_MISSING: &str = "gate_tool_missing";
const MISSED_STEPS: &str = "tool_missing_steps";

/// Notes for `unit` each tool its gate missed, then tells the owner as [`record_missing_tools`] does.
/// `device` is the ssh device the gate ran on, `None` for this machine; both events keep it.
pub fn record_unit_missing_tools(core: &mut Core, project: &str, unit: &str, tools: &[String], device: Option<&str>) {
    for tool in tools {
        let data = with_device(json!({"tool": tool}), device);
        let mut event = program_event(project, "gate_tool_missing", data);
        event.unit = Some(unit.to_owned());
        crate::reviews::record(core, event);
    }
    tell_missing_tools(core, project, tools, device);
}

/// The device of the latest miss of `tool` in `project`; `None` for this machine or no miss.
pub fn missing_tool_device(events: &[Recorded], project: &str, tool: &str) -> Option<String> {
    let misses = events.iter().map(Recorded::event);
    let mut misses = misses.filter(|e| e.project == project && matches!(e.kind.as_str(), TOOL_MISSING | GATE_MISSING));
    let latest = misses.rfind(|e| e.data.as_ref().is_some_and(|data| data["tool"] == tool))?;
    latest.data.as_ref()?["device"].as_str().map(str::to_owned)
}

fn with_device(mut data: Value, device: Option<&str>) -> Value {
    if let Some(device) = device {
        data["device"] = json!(device);
    }
    data
}

/// Records each of `tools` the owner is to be told of for `project`: one event and one owner notification.
/// A tool told before is told again only after the owner has answered its latest item.
pub fn record_missing_tools(core: &mut Core, project: &str, tools: &[String]) {
    tell_missing_tools(core, project, tools, None);
}

fn tell_missing_tools(core: &mut Core, project: &str, tools: &[String], device: Option<&str>) {
    for tool in tools {
        if waits_for_answer(core.events_after(0), project, tool) {
            continue;
        }
        if let Err(error) = tell(core, project, tool, device) {
            eprintln!("kapel: the missing tool {tool:?} is not recorded: {error}");
        }
    }
}

/// Notes for each of `tools` the steps of `gate`, the run that missed it, that did not end green.
pub fn note_missed_steps(core: &mut Core, project: &str, tools: &[String], gate: &Gate) {
    let failed = gate.steps.iter().filter(|step| step.exit != Some(0));
    let steps: Vec<&str> = failed.map(|step| step.name.as_str()).collect();
    for tool in tools {
        let data = json!({"tool": tool, "steps": steps});
        crate::reviews::record(core, program_event(project, MISSED_STEPS, data));
    }
}

/// Withdraws each waiting tool item of `project` whose noted steps all ended with exit 0 in `gate`.
pub fn withdraw_found_tools(core: &mut Core, project: &str, gate: &Gate) {
    let green = |name: &Value| {
        let mut steps = gate.steps.iter();
        steps.any(|step| step.exit == Some(0) && *name == step.name.as_str())
    };
    let prefix = item_id(project, "");
    for item in waiting_from_events(core.events_after(0)) {
        let Some(tool) = item.id.strip_prefix(&prefix) else {
            continue;
        };
        let noted = noted_steps(core.events_after(0), project, tool);
        if noted.is_empty() || !noted.iter().all(green) {
            continue;
        }
        if let Err(error) = record_withdrawal(core, project, &item.id, "the check ran with the tool") {
            eprintln!("kapel: the item of the tool {tool:?} is not withdrawn: {error}");
        }
    }
}

/// The steps noted for the tool since its item was last closed.
fn noted_steps(events: &[Recorded], project: &str, tool: &str) -> Vec<Value> {
    let id = item_id(project, tool);
    let mut noted = Vec::new();
    for event in events.iter().map(Recorded::event) {
        let Some(data) = &event.data else { continue };
        if event.kind == MISSED_STEPS && event.project == project && data["tool"] == tool {
            noted.extend(data["steps"].as_array().into_iter().flatten().cloned());
        } else if closes(&event.kind, data, &id) {
            noted.clear();
        }
    }
    noted
}

/// Whether the event ends the wait of the item: the owner's answer or a withdrawal.
fn closes(kind: &str, data: &Value, id: &str) -> bool {
    matches!(kind, "inbox_item_answered" | "inbox_item_withdrawn") && data["item_id"] == id
}

fn item_id(project: &str, tool: &str) -> String {
    format!("tool/{project}/{tool}")
}

/// Whether the tool was told and its item is neither answered nor withdrawn since.
fn waits_for_answer(events: &[Recorded], project: &str, tool: &str) -> bool {
    let id = item_id(project, tool);
    let mut waits = false;
    for event in events.iter().map(Recorded::event) {
        let Some(data) = &event.data else { continue };
        if event.kind == TOOL_MISSING && event.project == project && data["tool"] == tool {
            waits = true;
        } else if closes(&event.kind, data, &id) {
            waits = false;
        }
    }
    waits
}

fn program_event(project: &str, kind: &str, data: Value) -> Event {
    Event {
        seq: 0,
        kind: kind.to_owned(),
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
        data: Some(data),
    }
}

/// The last non-empty output line of the latest install of the tool, when that install failed
/// and ended after the latest told miss of the tool.
fn failed_install_line(events: &[Recorded], project: &str, tool: &str) -> Option<String> {
    let of_tool = |e: &&Event| e.project == project && e.data.as_ref().is_some_and(|d| d["tool"] == tool);
    let events = events.iter().map(Recorded::event).filter(of_tool);
    let mut events = events.filter(|e| matches!(e.kind.as_str(), TOOL_MISSING | "tool_install_ended"));
    let last = events.next_back()?;
    if last.kind != "tool_install_ended" {
        return None;
    }
    let data = last.data.as_ref()?;
    if data["ok"] != false {
        return None;
    }
    let mut lines = data["output"].as_str()?.lines().map(str::trim);
    lines.rfind(|line| !line.is_empty()).map(str::to_owned)
}

/// The event and the item are written together, so a told tool always has its item.
fn tell(core: &mut Core, project: &str, tool: &String, device: Option<&str>) -> Result<(), CoreError> {
    let id = item_id(project, tool);
    let setting = tool_setting(tool);
    // These names are no tools: the check ran and could not judge, so nothing is to be installed.
    let blind = match tool.as_str() {
        name if nothing_to_install(name) => Some("there was nothing to analyse"),
        "advisory-list" => Some("there was no usable advisory list"),
        "registry-list" => Some("there was no usable registry list"),
        _ => None,
    };
    let note = install_note(std::slice::from_ref(tool)).filter(|_| blind.is_none());
    let note = note.unwrap_or_default();
    let failed = blind
        .is_none()
        .then(|| failed_install_line(core.events_after(0), project, tool));
    let failed = failed.flatten();
    let head = match (blind, &failed) {
        (Some(why), _) => format!("A check had no result: {why}."),
        (None, Some(line)) => format!("{INSTALL_FAILED}{line}."),
        (None, None) => format!("The gate could not install {tool}."),
    };
    let title = format!("{head} To go on, answer: {}", ways_out(tool, failed.is_some()));
    // The closed list of kinds (R-017) has the device as the nearest one for a missing tool.
    let item = InboxItem::new(&id, project, InboxKind::DeviceNeeded, &title, tool)
        .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
    let mut item = item;
    let answers = tool_answers(tool, failed.is_some()).into_iter();
    item.options = answers.map(|answer| answer.label(tool)).collect();
    let data = with_device(json!({"tool": tool, "note": note, "setting": setting}), device);
    let event = program_event(project, TOOL_MISSING, data);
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
    use kapel_wire::systemchecks::{SystemChecksError, system_checks_when};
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
    fn an_answered_tool_is_told_again_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "again")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let tools = ["zip".to_owned()];
        record_missing_tools(&mut core, "p", &tools);
        let answered = json!({"seq": 0, "kind": "inbox_item_answered", "project": "p", "who": {"role": "owner"},
            "data": {"item_id": "tool/p/zip"}});
        core.record(serde_json::from_value(answered)?)?;
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        record_missing_tools(&mut core, "p", &tools);
        record_missing_tools(&mut core, "p", &tools);
        let events = core.events_after(0).iter().map(Recorded::event);
        assert_eq!(events.filter(|e| e.kind == TOOL_MISSING).count(), 2);
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, "tool/p/zip");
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
            let checks = system_checks_when("p", "U-1", core.events_after(0), &|_| false)?;
            Ok::<_, SystemChecksError>(checks.iter().any(|check| check.id == "static-analysis-gate"))
        };
        assert!(analysed(&core)?);
        record_missing_tools(&mut core, "p", &["bandit".to_owned()]);
        let waiting = waiting_from_events(core.events_after(0));
        let title = &waiting.first().ok_or("no notification")?.title;
        for answer in [
            "I installed bandit myself",
            "set static_analysis to off",
            "reason",
            "Leave the unit red",
        ] {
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
    fn the_item_records_the_answers_that_its_title_names() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "options")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let tools = ["coverage".to_owned(), "zip".to_owned()];
        record_missing_tools(&mut core, "p", &tools);
        let events = core.events_after(0).iter().map(Recorded::event);
        let options: Vec<_> = events
            .filter(|e| e.kind == "inbox_item_added")
            .filter_map(|e| e.data.as_ref().map(|data| data["options"].clone()))
            .collect();
        let coverage = json!(["Install the tool", "Switch the check off", "Leave the unit red"]);
        let zip = json!(["I installed zip myself, check again", "Leave the unit red"]);
        assert_eq!(options, [coverage, zip]);
        Ok(())
    }

    #[test]
    fn a_missing_mutation_tool_is_named_with_the_mutants_setting() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "mutants")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_missing_tools(&mut core, "p", &["cargo-mutants".to_owned()]);
        let waiting = waiting_from_events(core.events_after(0));
        let item = waiting
            .iter()
            .find(|item| item.id == "tool/p/cargo-mutants")
            .ok_or("no item")?;
        assert!(item.title.contains("could not install cargo-mutants"), "{}", item.title);
        assert!(item.title.contains("set mutants to none"), "{}", item.title);
        Ok(())
    }

    #[test]
    fn a_missing_gate_runner_offers_install_or_leave_red_and_no_mutants() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "runner")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for tool in ["pytest", "ruff", "setuptools"] {
            record_missing_tools(&mut core, "p", &[tool.to_owned()]);
            let waiting = waiting_from_events(core.events_after(0));
            let item = waiting.iter().find(|item| item.id.ends_with(tool)).ok_or("no item")?;
            let answers = "Install the tool; Leave the unit red";
            assert!(item.title.contains(answers), "{}", item.title);
            assert!(!item.title.contains("mutants"), "{}", item.title);
        }
        Ok(())
    }

    #[test]
    fn a_check_with_nothing_to_analyse_offers_no_install() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "nothing")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_missing_tools(&mut core, "p", &["nothing-to-analyse-static".to_owned()]);
        let waiting = waiting_from_events(core.events_after(0));
        let title = &waiting.first().ok_or("no notification")?.title;
        assert!(title.contains("set static_analysis to off with your reason"), "{title}");
        assert!(
            !title.contains("Install the tool") && !title.contains("could not install"),
            "{title}"
        );
        Ok(())
    }

    #[test]
    fn a_check_without_a_result_says_why_and_offers_no_install() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "blind")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let cases = [
            (
                "nothing-to-analyse-static",
                "nothing to analyse",
                "set static_analysis to off",
            ),
            (
                "nothing-to-analyse-dependencies",
                "nothing to analyse",
                "set dependency_audit to off",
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
            assert!(
                !title.contains("Install the tool") && !title.contains("could not install"),
                "{title}"
            );
        }
        Ok(())
    }

    fn told_title(ended: Option<Value>) -> Result<String, Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "failed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        if let Some(data) = ended {
            let mut event = program_event("p", "tool_install_ended", data);
            event.data = Some(data_with_tool(event.data));
            core.record(event)?;
        }
        record_missing_tools(&mut core, "p", &["cargo-mutants".to_owned()]);
        let waiting = waiting_from_events(core.events_after(0));
        Ok(waiting.first().ok_or("no item")?.title.clone())
    }

    fn data_with_tool(data: Option<Value>) -> Value {
        let mut data = data.unwrap_or_default();
        data["tool"] = json!("cargo-mutants");
        data
    }

    #[test]
    fn a_failed_install_is_told_with_the_last_line_of_its_output() -> Result<(), Box<dyn std::error::Error>> {
        let output = "first\nsecond\n  error: no space left  \n\n";
        let title = told_title(Some(json!({"ok": false, "output": output})))?;
        assert!(title.starts_with(kapel_env::toolneed::INSTALL_FAILED), "{title}");
        assert!(kapel_env::toolneed::install_failed(&title), "{title}");
        assert!(
            title.contains("error: no space left. To go on, answer: Try the install again"),
            "{title}"
        );
        Ok(())
    }

    #[test]
    fn an_old_failed_install_does_not_stay_in_a_later_title() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "oldfail")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let tools = ["cargo-mutants".to_owned()];
        let data = data_with_tool(Some(json!({"ok": false, "output": "error: old"})));
        core.record(program_event("p", "tool_install_ended", data))?;
        record_missing_tools(&mut core, "p", &tools);
        let first = waiting_from_events(core.events_after(0))
            .first()
            .ok_or("no item")?
            .title
            .clone();
        assert!(first.contains("error: old"), "{first}");
        let item = "tool/p/cargo-mutants";
        let answered = json!({"item_id": item});
        core.record(program_event("p", "inbox_item_answered", answered))?;
        record_missing_tools(&mut core, "p", &tools);
        let title = waiting_from_events(core.events_after(0))
            .first()
            .ok_or("no item")?
            .title
            .clone();
        assert!(!title.contains("error: old"), "{title}");
        assert!(
            title.starts_with("The gate could not install cargo-mutants."),
            "{title}"
        );
        Ok(())
    }

    #[test]
    fn no_install_or_a_good_one_gives_the_old_title() -> Result<(), Box<dyn std::error::Error>> {
        for ended in [None, Some(json!({"ok": true}))] {
            let title = told_title(ended)?;
            assert!(
                title.starts_with("The gate could not install cargo-mutants."),
                "{title}"
            );
        }
        Ok(())
    }

    fn gate(exits: &[(&str, i32)]) -> Gate {
        let mut gate = Gate::planned(exits.iter().map(|(name, _)| *name));
        for (step, (_, exit)) in gate.steps.iter_mut().zip(exits) {
            step.exit = Some(*exit);
        }
        gate
    }

    #[test]
    fn an_item_is_withdrawn_once_its_noted_steps_run_green_and_the_tool_can_be_told_again()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "withdrawn")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let tools = ["zip".to_owned()];
        record_missing_tools(&mut core, "p", &tools);
        record_missing_tools(&mut core, "p", &["tar".to_owned()]);
        let missed = gate(&[("build", 0), ("pack", 69), ("sign", 1)]);
        note_missed_steps(&mut core, "p", &tools, &missed);
        let waiting = |core: &Core| waiting_from_events(core.events_after(0)).len();
        for later in [gate(&[("pack", 0), ("sign", 1)]), gate(&[("pack", 0)])] {
            withdraw_found_tools(&mut core, "p", &later);
            assert_eq!(waiting(&core), 2);
        }
        let green = gate(&[("pack", 0), ("sign", 0)]);
        withdraw_found_tools(&mut core, "other", &green);
        assert_eq!(waiting(&core), 2);
        withdraw_found_tools(&mut core, "p", &green);
        // The item of `tar` has no noted steps, so it stays.
        let left = waiting_from_events(core.events_after(0));
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "tool/p/tar");
        let last = core.events_after(0).last().ok_or("empty journal")?.event();
        let data = json!({"item_id": "tool/p/zip", "reason": "the check ran with the tool"});
        assert_eq!(last.data, Some(data));
        record_missing_tools(&mut core, "p", &tools);
        assert_eq!(waiting(&core), 2);
        withdraw_found_tools(&mut core, "p", &green);
        assert_eq!(waiting(&core), 2);
        Ok(())
    }

    #[test]
    fn the_device_of_the_latest_miss_of_a_tool_is_read_back() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "device")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let tools = ["zip".to_owned()];
        let read = |core: &Core| missing_tool_device(core.events_after(0), "p", "zip");
        record_unit_missing_tools(&mut core, "p", "U-1", &tools, None);
        assert_eq!(read(&core), None);
        record_unit_missing_tools(&mut core, "p", "U-1", &tools, Some("box"));
        assert_eq!(read(&core).as_deref(), Some("box"));
        assert_eq!(missing_tool_device(core.events_after(0), "p", "tar"), None);
        record_unit_missing_tools(&mut core, "p", "U-2", &tools, None);
        assert_eq!(read(&core), None);
        Ok(())
    }

    #[test]
    fn a_tool_miss_told_from_a_device_keeps_the_device() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "devicetold")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_unit_missing_tools(&mut core, "p", "U-1", &["zip".to_owned()], Some("box"));
        let events = core.events_after(0).iter().map(Recorded::event);
        let kinds: Vec<_> = events
            .filter(|e| e.data.as_ref().is_some_and(|d| d["device"] == "box"))
            .collect();
        assert_eq!(kinds.len(), 2);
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
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let noted = events.find(|e| e.kind == "gate_tool_missing").ok_or("not noted")?;
        assert_eq!(noted.unit.as_deref(), Some("U-1"));
        assert_eq!(noted.data, Some(json!({"tool": "bandit"})));
        Ok(())
    }
}
