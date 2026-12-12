//! Sorting of the old text rules of a registered existing project and the plan items for checks and guards (R-114).

use std::io::ErrorKind;
use std::path::Path;

use crate::corehold::overview_of;
use crate::projectfiles::load_project;
use kapel_core::core::Core;
use kapel_model::Role;
use kapel_project::retelling::Retelling;
use kapel_project::rulesort::{OldRule, Place, sort_within};
use kapel_project::steplog::rules_core;
use kapel_project::template::Step;
use kapel_wire::confirmgate::{added_existing, awaits_confirm, recheck_made_units};
use kapel_wire::plan::plan_change_event;
use kapel_wire::rulesortlog::record_sorting;
use kapel_wire::settingslog::settings_from_events;
use serde::Deserialize;
use serde_json::json;

const RULES: &str = ".kapel/old-rules.toml";
const RETELLING: &str = ".kapel/template/retelling.toml";

/// The fields of [`OldRule`] as the analysis session writes them.
#[derive(Deserialize)]
#[serde(remote = "OldRule", deny_unknown_fields)]
struct OldRuleFields {
    id: String,
    text: String,
    no_exceptions: bool,
    checkable_after_fact: bool,
    judgment: bool,
    outdated: bool,
    owner_view: bool,
}

#[derive(Deserialize)]
struct Row(#[serde(with = "OldRuleFields")] OldRule);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OldRules {
    rule: Vec<Row>,
}

/// The rules of the text of an old rules file.
pub(crate) fn parse_rules(text: &str) -> Result<Vec<OldRule>, toml::de::Error> {
    let rows: OldRules = toml::from_str(text)?;
    Ok(rows.rule.into_iter().map(|row| row.0).collect())
}

/// [`record_rules`] as the text told after a registration; the project stays registered when sorting fails.
pub(crate) fn tell_sorting(core: &mut Core, folder: &Path) -> String {
    record_rules(core, folder).unwrap_or_else(|e| format!("no rule sorting: {e}"))
}

/// After a passed `step` of the project: once its View confirmation passes, sorts the old rules of an existing project
/// the program added, one time, and prints the outcome.
pub(crate) fn sort_after_step(core: &mut Core, folder: &Path, project: &str, step: Step) {
    if step != Step::ViewConfirmation {
        return;
    }
    let events = core.events_after(0);
    if !added_existing(project, events) {
        return;
    }
    let unsorted = !events
        .iter()
        .any(|r| r.event().kind == "rule_sorted" && r.event().project == project);
    recheck_made_units_at_confirm(core, folder, project);
    if folder.join(RULES).exists() && unsorted {
        println!("kapel: {project}: {}", tell_sorting(core, folder));
    }
}

/// Tells the center the confirmed retelling of the project, once, for the units made before the confirm.
fn recheck_made_units_at_confirm(core: &mut Core, folder: &Path, project: &str) {
    let read = load_project(folder).and_then(|files| {
        let text = std::fs::read_to_string(files.repo.join(RETELLING)).map_err(|e| format!("{RETELLING}: {e}"))?;
        toml::from_str::<Retelling>(&text).map_err(|e| format!("{RETELLING}: {e}"))
    });
    match read.and_then(|told| recheck_made_units(core, project, &told.text).map_err(|e| e.to_string())) {
        Ok(parked) if !parked.is_empty() => println!("kapel: {project}: parked for the confirmed view: {parked:?}"),
        Ok(_) => {}
        Err(e) => println!("kapel: {project}: no recheck of the made units: {e}"),
    }
}

/// Sorts the old rules of the project of `folder`, records their places and drafts one plan item with parent
/// R-114 for each check and guard. Records nothing while the project awaits the owner's confirm of its view.
fn record_rules(core: &mut Core, folder: &Path) -> Result<String, String> {
    let files = load_project(folder)?;
    let text = match std::fs::read_to_string(files.repo.join(RULES)) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(format!("no rules sorted: no file {RULES}")),
        Err(e) => return Err(format!("{RULES}: {e}")),
    };
    let rules = parse_rules(&text).map_err(|e| format!("{RULES}: {e}"))?;
    let name = &files.file.name;
    if awaits_confirm(name, core.events_after(0)) {
        return Ok("no rules sorted: the sorting waits for the owner's confirm of the view".into());
    }
    let settings = settings_from_events(core.events_after(0), name).map_err(|e| e.to_string())?;
    let limit = settings.get("rules_core_limit").ok_or("no setting rules_core_limit")?;
    let limit = usize::try_from(limit).map_err(|e| e.to_string())?;
    let events = core.events_after(0);
    let added = added_existing(name, events);
    let held = rules_core(name, events).filter(|_| added);
    let room = limit.saturating_sub(held.map_or(0, |text| text.lines().count()));
    let overview = added.then(|| overview_of(events, name, &files.repo));
    let sorted = sort_within(&rules, room, |text| overview.as_ref().is_some_and(|found| found(text)));
    record_sorting(core, name, &sorted).map_err(|e| format!("{e:?}"))?;
    for ((rule, place), old) in sorted.iter().zip(&rules) {
        let made = match place {
            Place::Check => "check",
            Place::Guard => "guard",
            Place::Core | Place::Skill | Place::Outdated { .. } => continue,
        };
        let id = format!("old-rule-{}", core.next_seq().map_err(|e| format!("{e:?}"))?);
        let parent = ["kapel:R-114".to_owned()];
        let mut event = plan_change_event(name, "added", &id, &parent, Role::Program);
        if let Some(data) = &mut event.data {
            data["title"] = json!(format!(
                "Make a {made} of the rule {rule}: {}",
                old.text.chars().take(200).collect::<String>()
            ));
            data["wave"] = json!(files.plan.wave);
            data["view"] = json!(false);
        }
        core.record(event).map_err(|e| format!("{e:?}"))?;
    }
    Ok(format!("rules sorted: {}", sorted.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::stepkeeper::StepKeeper;
    use crate::wire_projectcli::register;
    use crate::wire_register::register_event;
    use crate::wire_steps::tests::Dir;
    use crate::wire_steps::waits_for_word;
    use kapel_journal::read_all;
    use kapel_project::card::ProjectKind;
    use kapel_project::steplog::progress;
    use kapel_runs::local::Limiter;
    use kapel_wire::word::record_word;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
    use serde_json::Value;
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// The told text of a registration, the data of its `rule_sorted` events and of its item drafts.
    struct Registered(String, Vec<Value>, Vec<Value>);

    fn registered(dir: &Dir) -> Result<Registered, Box<dyn std::error::Error>> {
        let (journal, socket) = (dir.0.join("j.jsonl"), dir.0.join("s.sock"));
        let told = register(&journal, &socket, &dir.0, ProjectKind::Existing)?;
        let events = read_all(&journal)?.events;
        let data = |kind: &str| {
            let of_kind = events.iter().map(|r| r.event()).filter(|e| e.kind == kind);
            of_kind.filter_map(|e| e.data.clone()).collect()
        };
        Ok(Registered(told, data("rule_sorted"), data("plan_change")))
    }

    #[test]
    fn three_checkable_of_ten_rules_give_three_item_drafts() -> Outcome {
        let dir = Dir::new("rule-sort-start")?;
        let rules: String = (0..10)
            .map(|n| {
                format!(
                    "[[rule]]\nid = \"r{n}\"\ntext = \"one line\"\nno_exceptions = false\n\
                     checkable_after_fact = {}\njudgment = {}\noutdated = false\nowner_view = false\n",
                    n < 3,
                    n >= 3
                )
            })
            .collect();
        std::fs::write(dir.0.join(RULES), rules)?;
        let Registered(told, sorted, drafts) = registered(&dir)?;
        assert!(told.ends_with("rules sorted: 10"), "{told}");
        assert_eq!(sorted.len(), 10);
        let rest = sorted.iter().skip(3);
        assert!(rest.map(|d| &d["place"]).all(|p| p == "Core" || p == "Skill"));
        assert_eq!(drafts.len(), 3);
        for (n, draft) in drafts.iter().enumerate() {
            assert_eq!(draft["parent"], json!(["kapel:R-114"]));
            assert_eq!(draft["title"], format!("Make a check of the rule r{n}: one line"));
        }
        Ok(())
    }

    #[test]
    fn a_long_rule_text_is_cut_to_200_chars_in_the_item_title() -> Outcome {
        let dir = Dir::new("rule-sort-long")?;
        let rule = format!(
            "[[rule]]\nid = \"OR-001\"\ntext = \"{}\"\nno_exceptions = false\n\
             checkable_after_fact = true\njudgment = false\noutdated = false\nowner_view = false\n",
            "x".repeat(300)
        );
        std::fs::write(dir.0.join(RULES), rule)?;
        let Registered(_, _, drafts) = registered(&dir)?;
        let expected = format!("Make a check of the rule OR-001: {}", "x".repeat(200));
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0]["title"], expected);
        Ok(())
    }

    #[test]
    fn an_old_rule_item_passes_the_plan_view_without_a_reject() -> Outcome {
        let dir = Dir::new("rule-sort-view")?;
        let rule = "[[rule]]\nid = \"r0\"\ntext = \"one line\"\nno_exceptions = false\n\
                    checkable_after_fact = true\njudgment = false\noutdated = false\nowner_view = false\n";
        std::fs::write(dir.0.join(RULES), rule)?;
        let (journal, socket) = (dir.0.join("j.jsonl"), dir.0.join("s.sock"));
        register(&journal, &socket, &dir.0, ProjectKind::Existing)?;
        let events = read_all(&journal)?.events;
        let project = events
            .iter()
            .find(|r| r.event().kind == "plan_change")
            .map(|r| r.event().project.to_string())
            .ok_or("no item")?;
        let base = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let requirements = ["R-001", "R-002", "R-003"].map(String::from);
        let seen = kapel_wire::planview::view(&base, &events, &project, &requirements);
        assert!(seen.rejects.is_empty(), "{:?}", seen.rejects);
        assert!(seen.plan.items.iter().any(|i| i.id.starts_with("old-rule-")));
        Ok(())
    }

    #[test]
    fn a_missing_file_records_nothing_and_says_so() -> Outcome {
        let dir = Dir::new("rule-sort-missing")?;
        let Registered(told, sorted, drafts) = registered(&dir)?;
        assert!(
            told.ends_with("no rules sorted: no file .kapel/old-rules.toml"),
            "{told}"
        );
        assert!(sorted.is_empty() && drafts.is_empty());
        Ok(())
    }

    #[test]
    fn the_sorting_waits_for_the_view_confirmation_of_an_added_project_and_runs_once() -> Outcome {
        let dir = Dir::new("rule-sort-step")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let rule = "[[rule]]\nid = \"r0\"\ntext = \"one line\"\nno_exceptions = false\n\
                    checkable_after_fact = true\njudgment = false\noutdated = false\nowner_view = false\n";
        std::fs::write(dir.0.join(RULES), rule)?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let who = serde_json::from_value(json!({"role": "program"}))?;
        let (_, registered) = register_event(&[], "demo", ProjectKind::Existing, who)?.ok_or("registered")?;
        core.record(registered)?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        keeper.turn_ended("creation-1");
        let end = Instant::now() + Duration::from_secs(90);
        while progress("demo", core.events_after(0)).next() != Some(Step::ViewConfirmation) && Instant::now() < end {
            keeper.advance(&mut core, "demo", &host)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        let sorted = |core: &Core| {
            let events = core.events_after(0).iter();
            events.filter(|r| r.event().kind == "rule_sorted").count()
        };
        let items = |core: &Core| {
            let all = core.events_after(0).iter().filter_map(|r| r.event().data.as_ref());
            let titles = all.filter_map(|data| data["title"].as_str());
            titles.filter(|title| title.starts_with("Make a ")).count()
        };
        assert_eq!(
            progress("demo", core.events_after(0)).next(),
            Some(Step::ViewConfirmation)
        );
        assert_eq!((sorted(&core), items(&core)), (0, 0));
        assert!(tell_sorting(&mut core, &dir.0).contains("waits for the owner's confirm"));
        assert_eq!((sorted(&core), items(&core)), (0, 0));
        let (target, _) =
            waits_for_word(&dir.0, core.events_after(0), Step::ViewConfirmation).ok_or("no item waits")?;
        let subject = Subject {
            project: "demo".into(),
            target,
        };
        let yes = OwnerWord::new(WordKind::View, "yes".into(), subject, 2, Some(Verdict::Yes), None, None);
        record_word(&mut core, &yes.map_err(|e| format!("{e:?}"))?)?;
        keeper.turn_ended("creation-1");
        let end = Instant::now() + Duration::from_secs(90);
        while progress("demo", core.events_after(0)).next() == Some(Step::ViewConfirmation) && Instant::now() < end {
            keeper.advance(&mut core, "demo", &host)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!((sorted(&core), items(&core)), (1, 1));
        sort_after_step(&mut core, &dir.0, "demo", Step::ViewConfirmation);
        assert_eq!((sorted(&core), items(&core)), (1, 1));
        Ok(())
    }

    #[test]
    fn units_made_before_the_confirm_are_rechecked_without_an_old_rules_file() -> Outcome {
        let dir = Dir::new("rule-sort-recheck")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let journal = dir.0.join("j.jsonl");
        register(&journal, &dir.0.join("s.sock"), &dir.0, ProjectKind::Existing)?;
        let mut core = Core::open(&journal)?;
        let mut project = core.events_after(0).iter().map(|r| r.event().project.to_string());
        let project = project.find(|p| !p.is_empty()).ok_or("no project")?;
        let created = json!({"seq": 0, "kind": "project_created", "project": project, "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        let status = kapel_model::UnitStatus::InList;
        kapel_wire::status::record_move_in(&mut core, &project, "U-1", status, Role::Program, &proof)
            .map_err(|e| format!("{e:?}"))?;
        std::fs::create_dir_all(dir.0.join(".kapel/template"))?;
        std::fs::write(dir.0.join(RETELLING), "number = 1\ntext = \"told\"\n")?;
        let redirected = |core: &Core| {
            let kinds = core.events_after(0).iter().map(|r| r.event().kind.clone());
            kinds.filter(|kind| kind == "view_redirected").count()
        };
        assert_eq!(redirected(&core), 0);
        sort_after_step(&mut core, &dir.0, &project, Step::ViewConfirmation);
        assert_eq!(redirected(&core), 1);
        Ok(())
    }
}
