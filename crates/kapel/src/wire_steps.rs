//! Template step evidence read from the project folder and checked for the journal (R-109, R-023).

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use crate::asvsgaps::{gaps, level_of, links};
use crate::basereviewrounds::{
    STRUCTURE_FAILED, at_limit, failed_rounds, rebaseline_failed_rounds, structure_failed_rounds,
};
use crate::checkretire::deleted_later_json;
use crate::corehold;
use crate::firstchange;
use crate::knownredstart::{STEP_RED, excuse_tests};
use crate::projectfiles::{known_requirements, load_project_or, read_local};
use crate::projecttraits::keep_traits;
use crate::retellask;
use crate::skeletonknown::excuse;
use crate::structureheld;
use crate::wire_basereview::{requirements_ask, review_journaled, structure_ask};
use crate::wire_rebaseline::view_waiting;
use crate::wire_skeleton::{run_skeleton, signed_languages};
use kapel_env::class::{Class, ElementKind};
use kapel_env::declared::Value;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::UnitStatus;
use kapel_model::outcome::RunOutcome;
use kapel_plan::{Condition, GiveOutFacts, PlanFile, PlanIssue, RefusalKind, Unit, give_out_check, validate_plan};
use kapel_project::card::ProjectKind;
use kapel_project::description::Description;
use kapel_project::projectsystem::current_system;
use kapel_project::registry::registry;
use kapel_project::retelling::Retelling;
use kapel_project::skeletongate::derive_gate;
use kapel_project::stack::StackRecord;
use kapel_project::stepcheck::Evidence;
use kapel_project::steplog;
use kapel_project::structure::Structure;
use kapel_project::template::Step;
use kapel_reqs::doc::{self, Heading};
use kapel_reqs::{form, recovered, tracegate};
use kapel_runs::local::Limiter;
use kapel_sessions::NewEvent;
use kapel_wire::checkcmd::startable_in;
use kapel_wire::confirmgate::added_existing;
use kapel_wire::declaredvalue::effective_settings;
use kapel_wire::planrebuild::from_journal;
use kapel_wire::reqtopics::uncovered_topics;
use kapel_wire::reqwording;
use kapel_wire::rulegate::applies;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::skeletonchecks::skeleton_checks;
use kapel_wire::systemword::systems_from_journal;
use kapel_wire::word::words_from_events;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
use sha2::{Digest, Sha256};
use toml_edit::{Array, DocumentMut, Item};

/// Reads and parses a file of .kapel/template/; the error names its path.
pub(crate) fn evidence_file<T>(
    repo: &Path,
    name: &str,
    parse: fn(&str) -> Result<T, toml::de::Error>,
) -> Result<T, String> {
    let path = repo.join(".kapel/template").join(name);
    let named = |error: String| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path).map_err(|error| named(error.to_string()))?;
    parse(&text).map_err(|error| named(error.to_string()))
}

/// The stack record of the file, told whether the project is an existing one the program added (R-111).
fn stack_record(repo: &Path, events: &[Recorded], project: &str) -> Result<StackRecord, String> {
    let mut record = evidence_file(repo, "stack.toml", toml::from_str::<StackRecord>)?;
    record.existing = added_existing(project, events);
    Ok(record)
}

/// The form check of the requirements with the lists of the project's system for the chosen stack and the project's languages; the
/// built-in check when the system gives no list (R-146).
pub(crate) fn form_report(
    events: &[Recorded],
    project: &str,
    repo: &Path,
    requirements: &str,
) -> Result<form::Report, String> {
    let record = stack_record(repo, events, project).ok();
    let words = words_from_events(events);
    let chosen = record.as_ref().and_then(|record| record.chosen(project, &words));
    let mut stacks = read_local(repo)?.1.languages;
    stacks.extend(chosen.map(|option| option.name.clone()));
    let found = reqwording::lists(events, project, requirements, &stacks).map_err(|error| error.to_string())?;
    Ok(match found {
        Some(lists) => {
            let vague: Vec<&str> = lists.vague.iter().map(String::as_str).collect();
            let how: Vec<&str> = lists.how.iter().map(String::as_str).collect();
            form::check_with_lists(requirements, &vague, &how)
        }
        None => form::check(requirements),
    })
}

/// The application security level in force for the project (R-158) and a line `gap: <rule id>` for each
/// security rule of its system that applies and that no requirement of the level is linked to; empty without a system.
pub(crate) fn security_level_note(project: &str, events: &[Recorded]) -> String {
    let Ok(settings) = effective_settings(events, project) else {
        return String::new();
    };
    let level = settings.iter().find(|e| e.setting.declaration.name == "asvs_level");
    let level = match level.map(|e| &e.setting.current) {
        Some(Value::Text(text)) => text.as_str(),
        _ => "none",
    };
    let mut note = format!("\napplication security level: {level}\n");
    let name = current_system(project, events).unwrap_or_default();
    let store = systems_from_journal(events).ok();
    let elements = store
        .as_ref()
        .and_then(|store| store.get(&name))
        .map(|e| &e.system().package.elements);
    let is_security = |e: &&kapel_env::class::Element| e.kind == ElementKind::Rule && e.class == Class::Security;
    let on = |name: &str| {
        let found = settings.iter().find(|s| s.setting.declaration.name == name);
        found.is_some_and(|s| s.setting.current == Value::Text("on".into()))
    };
    let rules: Vec<String> = elements
        .into_iter()
        .flatten()
        .filter(is_security)
        .filter(|e| applies(&e.id, on))
        .map(|e| e.id.clone())
        .collect();
    for rule in level_of(level)
        .map(|l| gaps(l, &rules, &links().unwrap_or_default()))
        .unwrap_or_default()
    {
        note.push_str(&format!("gap: {rule}\n"));
    }
    note
}

/// Writes the kinds of the description into the project file, where the code rules of the project read them.
fn keep_kinds(repo: &Path, kinds: &[String]) -> Result<(), String> {
    let path = repo.join(".kapel/project.toml");
    let named = |error: String| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path).map_err(|error| named(error.to_string()))?;
    let mut document = text.parse::<DocumentMut>().map_err(|error| named(error.to_string()))?;
    let kept = document.get("kinds").and_then(Item::as_array);
    let kept = kept.map(|array| array.iter().filter_map(|value| value.as_str()).collect::<Vec<_>>());
    if kept.unwrap_or_default() == kinds {
        return Ok(());
    }
    let mut array = kinds.iter().map(String::as_str).collect::<Array>();
    match document.get_mut("kinds") {
        Some(item) => {
            if let Some(old) = item.as_value() {
                *array.decor_mut() = old.decor().clone();
            }
            *item = toml_edit::value(array);
        }
        None => {
            document.insert("kinds", toml_edit::value(array));
        }
    }
    std::fs::write(&path, document.to_string()).map_err(|error| named(error.to_string()))
}

/// The start of the error of a Base version step refused only because the review did not pass.
pub const REVIEW_FAILED: &str = "the review did not pass: ";

/// What the steps run besides reading files.
pub struct StepEnv {
    /// The claude program of the project review.
    pub claude: String,
    /// Runs the parts of the Skeleton step.
    pub limiter: Limiter,
    /// The time limit of the project review.
    pub review_timeout: Duration,
}

/// Checks the step against the files of the project folder; returns the event for the caller to append.
/// Whether `unit` depends on the unit `target`, directly or through other units.
fn builds_on(units: &[Unit], unit: &Unit, target: &str) -> bool {
    let mut seen = BTreeSet::new();
    let mut open: Vec<&String> = unit.deps.iter().collect();
    while let Some(id) = open.pop() {
        if id == target {
            return true;
        }
        if seen.insert(id) {
            open.extend(
                units
                    .iter()
                    .filter(|other| &other.id == id)
                    .flat_map(|other| &other.deps),
            );
        }
    }
    false
}

/// One refusal for each two units that name overlapping files and would be built at the same time.
fn unordered_overlaps(units: &[Unit]) -> Vec<String> {
    let shared = |a: &Unit, b: &Unit| {
        a.files.iter().find_map(|x| {
            b.files.iter().find_map(|y| {
                if Path::new(x).starts_with(y) {
                    Some(x.clone())
                } else {
                    Path::new(y).starts_with(x).then(|| y.clone())
                }
            })
        })
    };
    let mut refused = Vec::new();
    for (index, a) in units.iter().enumerate() {
        for b in units.iter().skip(index + 1) {
            if builds_on(units, a, &b.id) || builds_on(units, b, &a.id) {
                continue;
            }
            if let Some(path) = shared(a, b) {
                refused.push(format!(
                    "units {} and {} both name {path} and neither depends on the other: add the one it builds on to deps",
                    a.id, b.id
                ));
            }
        }
    }
    refused
}

/// The requirements that recovered entries of a project of kind Existing name; none for another project, and
/// none when the file cannot be read, so each requirement then needs an item (R-111, R-113).
fn recovered_requirements(events: &[Recorded], project: &str, repo: &Path) -> Vec<String> {
    let existing = registry(events)
        .iter()
        .any(|found| found.card.name == project && found.card.kind == ProjectKind::Existing);
    if !existing {
        return Vec::new();
    }
    let text = std::fs::read_to_string(repo.join(".kapel/recovered.toml")).unwrap_or_default();
    let items = recovered::parse(&text).unwrap_or_default();
    items.into_iter().filter_map(|item| item.requirement).collect()
}

/// A line for each requirement checked by a test that is the parent of no plan item (R-023, R-149); the
/// `recovered` ones need none.
fn unplanned(requirements: &str, items: &[kapel_plan::Item], recovered: &[String]) -> Vec<String> {
    let planned = |id: &str| items.iter().any(|item| item.parent.iter().any(|parent| parent == id));
    let orphans: Vec<u32> = doc::parse(requirements)
        .iter()
        .filter_map(|block| match block.heading {
            Heading::Requirement { number, .. } => Some(u32::from(number)),
            Heading::Malformed(_) => None,
        })
        .filter(|number| {
            let id = format!("R-{number:03}");
            !planned(&id) && !recovered.contains(&id)
        })
        .collect();
    // With no added test text every requirement checked by a test is lacking.
    let tested = tracegate::lacking(requirements, &orphans, &[], "");
    tested
        .iter()
        .map(|number| format!("R-{number:03} has no plan item"))
        .collect()
}

/// A line for each test-checked parent of an item that no unit names, when a unit of the item lists requirements (R-149, R-035).
fn unnamed(requirements: &str, plan: &PlanFile) -> Vec<String> {
    let mut refused = Vec::new();
    for item in &plan.items {
        let units: Vec<&Unit> = plan.units.iter().filter(|unit| unit.item == item.id).collect();
        if units.iter().all(|unit| unit.requirements.is_empty()) {
            continue;
        }
        let parents: Vec<u32> = item
            .parent
            .iter()
            .filter(|parent| !units.iter().any(|unit| unit.requirements.contains(parent)))
            .filter_map(|parent| parent.strip_prefix("R-")?.parse().ok())
            .collect();
        for number in tracegate::lacking(requirements, &parents, &[], "") {
            refused.push(format!("R-{number:03} of {} is named by no unit", item.id));
        }
    }
    refused
}

/// A line for each give-out condition that refuses a unit now and would for ever (R-023, R-035).
fn never_given_out(plan: &PlanFile, events: &[Recorded], project: &str, requirements: &str) -> Vec<String> {
    let view = kapel_wire::planview::view(plan, events, project, &known_requirements(requirements));
    // What changes with time is taken as met: dependencies done, a base to start from, the environment checked.
    let facts = GiveOutFacts {
        statuses: plan
            .units
            .iter()
            .flat_map(|unit| &unit.deps)
            .map(|dep| (dep.clone(), UnitStatus::Done))
            .collect(),
        base_tip: Some(String::new()),
        env_version_checked: true,
        known_requirements: view.linked,
    };
    plan.units
        .iter()
        .filter_map(|unit| give_out_check(plan, &unit.id, &facts).err())
        .flatten()
        // An unclear item is cleared later.
        .filter(|refusal| refusal.kind != RefusalKind::Condition(Condition::Unclear))
        .map(|refusal| refusal.reason.trim_end_matches('.').to_owned())
        .collect()
}

/// The Base version and Structure steps start a review, and only when the step is the next one.
pub fn record_step(
    project_dir: &Path,
    events: &[Recorded],
    who: Who,
    step: Step,
    env: &StepEnv,
) -> Result<Event, String> {
    record_step_journaled(project_dir, events, who, step, env, (&mut Vec::new(), &mut Vec::new()))
}

/// Like `record_step`; the events of a review session the step ran are pushed onto `journal` for the caller to record,
/// and the tools its runs missed onto `missing`.
pub(crate) fn record_step_journaled(
    project_dir: &Path,
    events: &[Recorded],
    who: Who,
    step: Step,
    env: &StepEnv,
    (journal, missing): (&mut Vec<NewEvent>, &mut Vec<String>),
) -> Result<Event, String> {
    let files = load_project_or(project_dir, |name| from_journal(events, name))?;
    let project = files.file.name.as_str();
    let role = who.role;
    let record = |evidence: Evidence| {
        steplog::record(project, events, who, &evidence)
            .map_err(|refusal| format!("step {} refused: {refusal:?}", step.label()))
    };
    match step {
        Step::Description => {
            let description = evidence_file(&files.repo, "description.toml", toml::from_str::<Description>)?;
            let event = record(Evidence::Description(&description))?;
            keep_kinds(&files.repo, &description.kinds)?;
            journal.extend(keep_traits(&files.repo, events, project, role, &description.kinds)?);
            Ok(event)
        }
        Step::Principles => {
            let principles = corehold::principles(&files.repo)?;
            if let Some(reason) = corehold::overview_refusal(events, project, &files.repo, &principles) {
                return Err(format!("step {} refused: {reason}", step.label()));
            }
            let settings = settings_from_events(events, project).map_err(|error| error.to_string())?;
            record(Evidence::Principles {
                principles: &principles,
                code_rules: None,
                settings: &settings,
            })
        }
        Step::Requirements => {
            let report = form_report(events, project, &files.repo, &files.requirements)?;
            let form_check = if report.exit_code() == 0 {
                RunOutcome::Green
            } else {
                RunOutcome::Red
            };
            let uncovered = uncovered_topics(events, project, &files.requirements)
                .map_err(|error| format!("step {} refused: {error}", step.label()))?;
            record(Evidence::Requirements {
                form_check,
                uncovered_topics: &uncovered,
            })
            .map_err(|error| format!("{error} ({} requirements)\n{report}", report.requirements))
        }
        // The owner's words come from the journal only: the agent writes the project folder.
        Step::ViewConfirmation => {
            let retelling = evidence_file(&files.repo, "retelling.toml", toml::from_str::<Retelling>)?;
            let words = words_from_events(events);
            if let Some(message) = retellask::refusal(events, project, &files.requirements, &retelling) {
                return Err(format!("step {} refused: {message}", step.label()));
            }
            let target = retelling.target();
            if let Some(said) = retelling_refusal(project, &words, &target) {
                return Err(format!("step {} refused: {said}", step.label()));
            }
            record(Evidence::ViewConfirmation {
                project,
                retelling: &retelling,
                words: &words,
            })
        }
        Step::Stack => {
            let stack = stack_record(&files.repo, events, project)?;
            let words = words_from_events(events);
            // The record contradicts the owner's word: the session is told what to write (R-029).
            if let Some(sentence) = stack.disagreement(project, &words) {
                return Err(format!("step {} refused: {sentence}", step.label()));
            }
            record(Evidence::Stack {
                project,
                record: &stack,
                words: &words,
            })
        }
        Step::BaseVersion => {
            let refused = |error: String| format!("step {} refused: {error}", step.label());
            // Out of order, no reviewer is started.
            steplog::progress(project, events)
                .complete(step)
                .map_err(|error| refused(format!("{error:?}")))?;
            let report = form_report(events, project, &files.repo, &files.requirements).map_err(refused)?;
            if report.exit_code() != 0 {
                return Err(refused(format!("the form check is red\n{report}")));
            }
            crate::wire_basereview::recovered_view_word(events, project, &files.repo).map_err(refused)?;
            // No reviewer starts while a record of the owner's view waits for the owner (R-026).
            let (unasked, mut said_no) = view_waiting(events, project, &files.requirements);
            let unasked = unasked
                .iter()
                .map(|number| format!("R-{number:03}: waits for the owner's yes"));
            said_no.extend(unasked);
            if !said_no.is_empty() {
                return Err(refused(said_no.join("; ")));
            }
            let path = &files.file.requirements;
            let status = std::process::Command::new("git")
                .args(["status", "--porcelain", "--"])
                .arg(path)
                .current_dir(&files.repo)
                .output()
                .map_err(|error| refused(format!("git status: {error}")))?;
            if !status.stdout.is_empty() {
                return Err(refused(format!("the requirements file {path} has uncommitted changes")));
            }
            let role = &files.file.roles.reviewer;
            let requirements = &files.requirements;
            let digest = format!("{:x}", Sha256::digest(requirements));
            let target = format!("base-version/{digest}");
            let accepted = |w: &OwnerWord| w.subject.project == project && w.subject.target == target;
            let (review_passed, review) = if words_from_events(events)
                .iter()
                .any(|w| accepted(w) && w.verdict == Some(Verdict::Yes))
            {
                let failed = failed_rounds(events, project);
                (true, format!("accepted by the owner after {failed} failed rounds"))
            } else {
                review_journaled(
                    &env.claude,
                    &files.repo,
                    &crate::sessionnumbers::next_name("review", events),
                    project,
                    (&role.model, role.effort),
                    events,
                    &requirements_ask(requirements),
                    env.review_timeout,
                    journal,
                )?
            };
            // The template makes the first baseline.
            let evidence = Evidence::BaseVersion {
                number: 1,
                review_passed,
            };
            let mut event = record(evidence).map_err(|error| {
                let marker = if review_passed { "" } else { REVIEW_FAILED };
                format!("{marker}{error}: {review}")
            })?;
            set_baseline_tag(&files.repo, 1).map_err(refused)?;
            if let Some(data) = event.data.as_mut().and_then(serde_json::Value::as_object_mut) {
                data.insert("requirements_sha256".into(), digest.into());
                data.insert("review".into(), review.into());
            }
            Ok(event)
        }
        Step::Structure => {
            let structure = evidence_file(&files.repo, "structure.toml", toml::from_str::<Structure>)?;
            let baseline = steplog::baseline(project, events);
            let baseline = baseline.ok_or("step Structure refused: the journal has no baseline of the requirements")?;
            let mut event = record(Evidence::Structure {
                structure: &structure,
                baseline,
            })?;
            // The file is complete and the step is next: now a fresh reviewer judges the diagrams (R-027).
            let text = std::fs::read_to_string(files.repo.join(".kapel/template/structure.toml"))
                .map_err(|error| error.to_string())?;
            let role = &files.file.roles.reviewer;
            let (passed, review) = if structureheld::accepted(events, project) {
                let failed = structure_failed_rounds(events, project);
                (true, format!("accepted by the owner after {failed} failed rounds"))
            } else {
                review_journaled(
                    &env.claude,
                    &files.repo,
                    &crate::sessionnumbers::next_name("review", events),
                    project,
                    (&role.model, role.effort),
                    events,
                    &structure_ask(&files.requirements, &text),
                    env.review_timeout,
                    journal,
                )?
            };
            if !passed {
                return Err(format!("{REVIEW_FAILED}step {} refused: {review}", step.label()));
            }
            // The sensitive paths are optional; the notes show the recorded list.
            if let Some(data) = event.data.as_mut().and_then(serde_json::Value::as_object_mut) {
                data.insert("sensitive_paths".into(), files.file.sensitive_paths.clone().into());
                data.insert("review".into(), review.into());
            }
            Ok(event)
        }
        Step::Skeleton => {
            let refused = |error: String| format!("step {} refused: {error}", step.label());
            let checks = skeleton_checks(project, events).map_err(|error| refused(error.to_string()))?;
            let signed = signed_languages(project, events);
            let existing = registry(events)
                .iter()
                .any(|found| found.card.name == project && found.card.kind == ProjectKind::Existing);
            let (mut skeleton, mut failed, notes, outputs, tip, tested) =
                run_skeleton(&files, &env.limiter, &checks, &signed, existing, missing)?;
            // A refusal tells the problems as the runs gave them, with nothing excused.
            let ran = skeleton.clone();
            let known = excuse(&files, events, &mut skeleton, &mut failed, &outputs, &tip);
            let notes: String = notes.iter().map(|note| format!("\n{note}")).collect();
            if !failed.is_empty() {
                let parts_red = !skeleton.problems().is_empty();
                journal.extend(crate::depage::found(project, &outputs, &failed, parts_red));
                let (ids, problems) = (failed.join(", "), ran.problems());
                return Err(refused(format!(
                    "skeleton checks not green: {ids}; {problems:?}{notes}"
                )));
            }
            let red = excuse_tests(&files, events, &mut skeleton, (&tip, tested.as_deref()))?;
            let mut event = record(Evidence::Skeleton(&skeleton))
                .map_err(|error| format!("{error}: {:?}{notes}", ran.problems()))?;
            let text = std::fs::read_to_string(files.repo.join(".kapel/template/skeleton.toml"))
                .map_err(|error| error.to_string())?;
            let derived = derive_gate(&text).map_err(|error| refused(format!("{error:?}")))?;
            let gate_steps: Vec<_> = derived
                .iter()
                .map(|s| serde_json::json!({"name": s.name, "run": s.run, "heavy": s.heavy, "timeout": s.timeout}))
                .collect();
            if let Some(data) = event.data.as_mut().and_then(serde_json::Value::as_object_mut) {
                data.insert("gate_steps".into(), gate_steps.into());
                data.extend(red.map(|red| (STEP_RED.to_owned(), red)));
            }
            journal.extend(known);
            Ok(event)
        }
        Step::Plan => {
            // A prose check would run as a command at the gate and fail there (R-058).
            let mut refused: Vec<String> = files
                .plan
                .units
                .iter()
                .filter(|unit| !unit.check.is_empty())
                .filter_map(|unit| {
                    let why = startable_in(&unit.check, Some(&files.repo)).err()?;
                    Some(format!("unit {}: {why}", unit.id))
                })
                .collect();
            refused.extend(unordered_overlaps(&files.plan.units));
            // Units behind such an issue would wait for ever (R-034, R-037).
            let units = &files.plan.units;
            refused.extend(
                validate_plan(&files.plan, &[])
                    .into_iter()
                    .filter_map(|issue| match issue {
                        PlanIssue::UnknownDependency { unit, dep } => {
                            Some(format!("unit {unit}: dependency {dep} is not a unit of the plan"))
                        }
                        PlanIssue::DependencyCycle(id) => Some(format!("unit {id}: dependency cycle")),
                        PlanIssue::DuplicateId(id) => {
                            let unit = units.iter().any(|unit| unit.id == id);
                            let kind = if unit { "unit" } else { "item" };
                            Some(format!("{kind} {id}: duplicate id"))
                        }
                        _ => None,
                    }),
            );
            if !refused.is_empty() {
                return Err(format!("step {} refused: {}", step.label(), refused.join("; ")));
            }
            // After the step's own check: an empty plan or a step out of order is refused as such.
            let mut event = record(Evidence::Plan {
                items: files.plan.items.len(),
            })?;
            let recovered = recovered_requirements(events, project, &files.repo);
            let mut refused = unplanned(&files.requirements, &files.plan.items, &recovered);
            refused.extend(unnamed(&files.requirements, &files.plan));
            refused.extend(never_given_out(&files.plan, events, project, &files.requirements));
            refused.extend(firstchange::refusal(events, project, &files.repo, &files.plan));
            if !refused.is_empty() {
                return Err(format!("step {} refused: {}", step.label(), refused.join("; ")));
            }
            if let Some(data) = event.data.as_mut().and_then(serde_json::Value::as_object_mut) {
                data.insert("check_file_deleted_later".into(), deleted_later_json(&files.plan));
            }
            Ok(event)
        }
    }
}

pub(crate) fn structure_target(digest: &str) -> String {
    format!("structure/{digest}")
}

/// What to tell the session when the owner's latest View word on the retelling `target` is a no or a chosen option.
fn retelling_refusal(project: &str, words: &[OwnerWord], target: &str) -> Option<String> {
    let latest = words
        .iter()
        .rev()
        .find(|w| w.kind == WordKind::View && w.subject.project == project && w.subject.target == target)?;
    match latest.verdict {
        Some(Verdict::Yes) => None,
        Some(Verdict::No) => {
            let reason = latest.reason.as_ref().unwrap_or(&latest.text);
            Some(format!(
                "the owner said no to this retelling: {reason}. Ask the owner what is wrong, then write a changed .kapel/template/retelling.toml"
            ))
        }
        None => Some(format!(
            "the owner answered this retelling with a choice: {}. Write it into the requirements file, then write a new retelling version in .kapel/template/retelling.toml",
            latest.text
        )),
    }
}

/// The owner's yes on the re-baseline target of the requirements text with this sha.
pub fn rebaseline_accepted(events: &[Recorded], project: &str, sha: &str) -> bool {
    let target = format!("rebaseline/{sha}");
    words_from_events(events)
        .iter()
        .any(|w| w.subject.project == project && w.subject.target == target && w.verdict == Some(Verdict::Yes))
}

/// The target and title of the item for the owner once re-baseline refusals reach the rounds limit
/// and the owner has not accepted the text with this sha; the title holds the last refusal text.
pub fn rebaseline_item(events: &[Recorded], project: &str, sha: &str) -> Option<(String, String)> {
    let failed = rebaseline_failed_rounds(events, project);
    if !at_limit(events, project, failed) || rebaseline_accepted(events, project, sha) {
        return None;
    }
    let last = events.iter().map(Recorded::event).rev();
    let mut last = last.filter(|e| e.project == project && e.kind == "rebaseline_refused");
    let reasons = last.find_map(|e| e.data.as_ref()?["review"].as_str().map(str::to_string));
    let title = format!(
        "The re-baseline review was refused {failed} rounds: accept the text as it is or say what to change? {}",
        reasons.unwrap_or_default()
    );
    Some((format!("rebaseline/{sha}"), title))
}

/// The target and title of the item to raise when the step is refused now and the owner's yes on that
/// target alone would let it pass; the yes is only tried, never recorded. For the Base version it is also
/// given while view records are not answered yet; `raise_item` raises their own items.
pub fn waits_for_word(project_dir: &Path, events: &[Recorded], step: Step) -> Option<(String, String)> {
    let files = load_project_or(project_dir, |name| from_journal(events, name)).ok()?;
    let project = files.file.name.as_str();
    let said = words_from_events(events);
    let with_yes = |kind: WordKind, target: &str| {
        let subject = Subject {
            project: project.into(),
            target: target.into(),
        };
        let yes = OwnerWord::new(kind, "yes".into(), subject, 0, Some(Verdict::Yes), None, None).ok()?;
        let mut words = said.clone();
        words.push(yes);
        Some(words)
    };
    let passes = |evidence: Evidence| {
        let who = Who {
            role: kapel_model::Role::Program,
            session: None,
            env: None,
            model: None,
        };
        steplog::record(project, events, who, &evidence).is_ok()
    };
    match step {
        Step::ViewConfirmation => {
            let retelling = evidence_file(&files.repo, "retelling.toml", toml::from_str::<Retelling>).ok()?;
            let target = retelling.target();
            // The owner has already said no to this retelling: it is not asked again.
            retelling_refusal(project, &said, &target).is_none().then_some(())?;
            retellask::refusal(events, project, &files.requirements, &retelling)
                .is_none()
                .then_some(())?;
            let would = with_yes(WordKind::View, &target)?;
            let evidence = |words| Evidence::ViewConfirmation {
                project,
                retelling: &retelling,
                words,
            };
            let waits = !passes(evidence(&said)) && passes(evidence(&would));
            waits.then(|| (target, retelling.item_title()))
        }
        Step::Stack => {
            let stack = stack_record(&files.repo, events, project).ok()?;
            let target = StackRecord::target();
            let would = with_yes(WordKind::Stack, target)?;
            let evidence = |words| Evidence::Stack {
                project,
                record: &stack,
                words,
            };
            // On a disagreement the owner has already answered: nothing more is asked.
            let answered = stack.disagreement(project, &said).is_some();
            if answered || passes(evidence(&said)) || !passes(evidence(&would)) {
                return None;
            }
            if let [own] = stack.options.as_slice() {
                let (context, name, comparison) = (&stack.context, &own.name, &own.comparison);
                let title = format!("{context}\nIs {name} the stack of this repository? {comparison}");
                return Some((target.into(), title));
            }
            let mut title = stack.context.clone();
            for (index, option) in stack.options.iter().enumerate() {
                let mark = if index == stack.recommended {
                    " (recommended)"
                } else {
                    ""
                };
                title.push_str(&format!("\n{}: {}{mark}", option.name, option.comparison));
            }
            Some((target.into(), title))
        }
        Step::BaseVersion => {
            // A record the owner said no to is for the session to change, so then nothing is waited for.
            let (unasked, said_no) = view_waiting(events, project, &files.requirements);
            if !said_no.is_empty() {
                return None;
            }
            if let Some(number) = unasked.first() {
                return Some((format!("R-{number:03}"), "the owner's view".into()));
            }
            let failed = failed_rounds(events, project);
            if !at_limit(events, project, failed) {
                return None;
            }
            let target = format!("base-version/{:x}", Sha256::digest(&files.requirements));
            let accepted = |w: &&OwnerWord| w.subject.project == project && w.subject.target == target;
            if said.iter().filter(accepted).any(|w| w.verdict == Some(Verdict::Yes)) {
                return None;
            }
            let last = events.iter().map(Recorded::event).rev();
            let mut last = last.filter(|e| e.project == project && e.kind == "base_review_failed");
            let reasons = last.find_map(|e| e.data.as_ref()?["review"].as_str().map(str::to_string));
            let title = format!(
                "The Base version review failed {failed} rounds: accept the base version as it is? {}",
                reasons.unwrap_or_default()
            );
            Some((target, title))
        }
        Step::Structure => {
            let failed = structure_failed_rounds(events, project);
            if !at_limit(events, project, failed) {
                return None;
            }
            if structureheld::accepted(events, project) {
                return None;
            }
            let target = structure_target(structureheld::failed_digests(events, project).first()?);
            // After the owner's no the question waits until the file is rewritten; then the next round runs.
            if structureheld::refused(events, project, &target) {
                let text = std::fs::read(files.repo.join(".kapel/template/structure.toml")).ok()?;
                if structure_target(&format!("{:x}", Sha256::digest(text))) != target {
                    return None;
                }
            }
            let mut last = events.iter().map(Recorded::event).rev();
            let last = last.find(|e| e.project == project && e.kind == STRUCTURE_FAILED)?;
            let data = last.data.as_ref()?;
            let title = format!(
                "The Structure review failed {failed} rounds: accept the structure as it is? {}",
                data["review"].as_str().unwrap_or_default()
            );
            Some((target, title))
        }
        _ => None,
    }
}

/// Tags HEAD `requirements-v<number>`; a tag already on HEAD is fine, a tag elsewhere is an error (R-028).
pub(crate) fn set_baseline_tag(repo: &Path, number: usize) -> Result<(), String> {
    let tag = format!("requirements-v{number}");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).current_dir(repo).output();
        let out = out.map_err(|error| format!("git {}: {error}", args[0]))?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let fail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        out.status
            .success()
            .then_some(text)
            .ok_or(format!("git {}: {fail}", args[0]))
    };
    let head = git(&["rev-parse", "HEAD"])?;
    if git(&["tag", "--list", &tag])?.is_empty() {
        return git(&["tag", &tag, &head]).map(drop);
    }
    match git(&["rev-parse", &format!("{tag}^{{commit}}")])? == head {
        true => Ok(()),
        false => Err(format!("tag {tag} already points at another commit")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::projectfiles::read_local;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::{Journal, read_all};
    use kapel_plan::parse_plan;
    use kapel_project::card::ProjectKind;
    use kapel_project::steplog::{progress, rules_core, step_event};
    use kapel_wire::planjournal::record_plan_file;
    use kapel_wire::word::word_event;
    use std::path::PathBuf;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const FILES: [(&str, &str); 8] = [
        (
            ".kapel/project.toml",
            r#"name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }"#,
        ),
        (
            "plan.toml",
            "wave = 1\n[[item]]\nid = \"P-001\"\ntitle = \"list\"\nparent = [\"R-001\"]\nwave = 1",
        ),
        (
            "requirements.md",
            "### R-001 Add\n- What: a task is added\n- Check: test: add one\n- Source: notes\n- Origin: derived\n",
        ),
        (
            ".kapel/template/description.toml",
            r#"task = "a list"
goal = "track"
in_scope = ["add"]
out_of_scope = ["share"]
scenarios = [{ text = "add", check = "listed" }]
constraints = ["offline"]
unclear = []"#,
        ),
        (".kapel/template/principles.toml", r#"principles = ["tests first"]"#),
        (".kapel/template/retelling.toml", "number = 1\ntext = \"a list\""),
        (
            ".kapel/template/stack.toml",
            r#"context = "a tool"
options = [{ name = "Rust", comparison = "fast" }, { name = "Go", comparison = "simple" }]
recommended = 0
consequences = "longer builds"
decision = { owner = { option = 0 } }"#,
        ),
        (
            ".kapel/template/structure.toml",
            "[system_in_environment]\ntext = \"user\"\nbaseline = 1\n[major_parts]\ntext = \"core\"\nbaseline = 1",
        ),
    ];

    #[test]
    fn the_rebaseline_item_comes_at_the_limit_until_the_owner_says_yes() -> Outcome {
        let mut dir = Dir::new("rebaseline-item")?;
        let refused = |text: &str| Event {
            kind: "rebaseline_refused".into(),
            data: Some(serde_json::json!({"review": text})),
            ..step_event("demo", Step::Stack, who())
        };
        for round in 1..=4 {
            let events = dir.events()?;
            assert_eq!(rebaseline_item(&events, "demo", "abc"), None, "round {round}");
            dir.1.append(refused(&format!("vague {round}")))?;
        }
        let events = dir.events()?;
        let (target, title) = rebaseline_item(&events, "demo", "abc").ok_or("no item")?;
        assert_eq!(target, "rebaseline/abc");
        assert!(title.contains("4 rounds") && title.ends_with("vague 4"), "{title}");
        say(&mut dir, WordKind::Version, "rebaseline/other".into(), Verdict::Yes)?;
        assert!(!rebaseline_accepted(&dir.events()?, "demo", "abc"));
        say(&mut dir, WordKind::Version, "rebaseline/abc".into(), Verdict::Yes)?;
        assert!(rebaseline_accepted(&dir.events()?, "demo", "abc"));
        assert_eq!(rebaseline_item(&dir.events()?, "demo", "abc"), None);
        Ok(())
    }

    #[test]
    fn the_gaps_list_an_optional_rule_only_while_its_setting_is_on() -> Outcome {
        let dir = crate::testdir::TestDir::new("wire-steps", "gate")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let mut system = store.get("default").ok_or("no default system")?.system().clone();
        system.name = "sys".into();
        system.package.elements.push(kapel_env::class::Element {
            id: "llm-output".into(),
            kind: ElementKind::Rule,
            class: Class::Security,
            topic: kapel_env::class::Topic::Other,
            enabled: true,
            text: "made".into(),
        });
        let owner = Who {
            role: kapel_model::Role::Owner,
            ..who()
        };
        let actor = kapel_env::change::Actor::owner_word("J-1").ok_or("blank")?;
        let author = kapel_system::record::Author::new(Who {
            role: kapel_model::Role::Center,
            session: Some("s1".into()),
            ..who()
        })
        .map_err(|e| format!("{e:?}"))?;
        let asked = kapel_wire::systemword::Asked {
            project: "demo",
            actor: &kapel_env::change::Actor::Center,
            author: &author,
        };
        kapel_wire::systemword::create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let (_, event) =
            register_event(core.events_after(0), "demo", ProjectKind::New, owner.clone())?.ok_or("twice")?;
        core.record(event)?;
        kapel_wire::projectlife::switch_project_system(&mut core, "demo", owner, "sys")?;
        for (name, value, listed) in [("asvs_level", "1", false), ("llm_app", "on", true)] {
            let all = effective_settings(core.events_after(0), "demo")?;
            let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
            let value = Value::Text(value.into());
            kapel_wire::declaredlog::override_setting(&mut core, "demo", &settings, name, value, &actor, "test")?;
            let note = security_level_note("demo", core.events_after(0));
            assert_eq!(note.contains("gap: llm-output\n"), listed, "{note}");
        }
        Ok(())
    }

    pub(crate) fn who() -> Who {
        Who {
            role: kapel_model::Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    use kapel_model::testdir::TestDir;

    /// A temp project folder with a journal of its registration; removed when dropped.
    pub(crate) struct Dir(
        pub(crate) PathBuf,
        Journal,
        #[allow(dead_code, reason = "held only to remove the folder on drop")] TestDir,
    );

    impl Dir {
        pub(crate) fn new(tag: &str) -> Result<Self, Box<dyn std::error::Error>> {
            Self::of(tag, ProjectKind::New)
        }

        fn of(tag: &str, kind: ProjectKind) -> Result<Self, Box<dyn std::error::Error>> {
            let root = TestDir::new(&format!("wire-steps-{tag}"))?;
            std::fs::create_dir_all(root.join(".kapel/template"))?;
            for (name, text) in FILES {
                std::fs::write(root.join(name), text)?;
            }
            let mut journal = Journal::open(&root.join("journal.jsonl"))?;
            let (_, event) = register_event(&[], "demo", kind, who())?.ok_or("registered")?;
            journal.append(event)?;
            Ok(Self(root.to_path_buf(), journal, root))
        }

        pub(crate) fn events(&self) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
            Ok(read_all(&self.0.join("journal.jsonl"))?.events)
        }
    }

    /// Journals the steps before `upto`: the first three from their files, the others by `step_event`;
    /// the base version keeps the baseline 1.
    pub(crate) fn walk(dir: &mut Dir, upto: Step) -> Outcome {
        for step in Step::all().into_iter().take_while(|step| *step != upto) {
            let event = match step {
                Step::Description | Step::Principles | Step::Requirements => {
                    record_step(&dir.0, &dir.events()?, who(), step, &env("claude"))?
                }
                Step::BaseVersion => Event {
                    data: Some(serde_json::json!({ "step": step, "baseline": 1 })),
                    ..step_event("demo", step, who())
                },
                _ => step_event("demo", step, who()),
            };
            dir.1.append(event)?;
        }
        Ok(())
    }

    fn env(claude: &str) -> StepEnv {
        StepEnv {
            claude: claude.into(),
            limiter: Limiter::default(),
            review_timeout: Duration::from_secs(10),
        }
    }

    #[test]
    fn description_then_principles_are_recorded_in_order() -> Outcome {
        let mut dir = Dir::new("order")?;
        for step in [Step::Description, Step::Principles] {
            let event = record_step(&dir.0, &dir.events()?, who(), step, &env("claude"))?;
            dir.1.append(event)?;
        }
        assert_eq!(progress("demo", &dir.events()?).next(), Some(Step::Requirements));
        Ok(())
    }

    #[test]
    fn the_kinds_of_the_description_reach_the_project_file_and_the_rules_core() -> Outcome {
        let mut dir = Dir::new("kinds-ui")?;
        std::fs::write(dir.0.join(FILES[3].0), format!("{}\nkinds = ['ui']", FILES[3].1))?;
        for step in [Step::Description, Step::Principles] {
            let event = record_step(&dir.0, &dir.events()?, who(), step, &env("claude"))?;
            dir.1.append(event)?;
        }
        assert_eq!(read_local(&dir.0)?.1.kinds, ["ui"]);
        let core = rules_core("demo", &dir.events()?).unwrap_or_default();
        assert!(core.contains("### ui-states"), "{core}");
        Ok(())
    }

    #[test]
    fn the_description_step_keeps_the_comments_and_the_key_order_of_the_project_file() -> Outcome {
        let plain = format!("# the owner's note\n{}\n", FILES[0].1);
        let marked = plain.replace("env_version", "kinds = ['api'] # picked\nenv_version");
        let changed = marked.replace("['api']", "[\"ui\"]");
        let changed = format!("{changed}user_interface = true\n");
        let added = format!("{plain}kinds = [\"ui\"]\nuser_interface = true\n");
        let cases = [
            (&plain, "", &plain),
            (&plain, "kinds = ['ui']", &added),
            (&marked, "kinds = ['ui']", &changed),
            (&marked, "kinds = ['api']", &marked),
        ];
        for (index, (written, extra, expected)) in cases.into_iter().enumerate() {
            let dir = Dir::new(&format!("keep-{index}"))?;
            std::fs::write(dir.0.join(FILES[0].0), written)?;
            std::fs::write(dir.0.join(FILES[3].0), format!("{}\n{extra}", FILES[3].1))?;
            record_step(&dir.0, &dir.events()?, who(), Step::Description, &env("claude"))?;
            assert_eq!(&std::fs::read_to_string(dir.0.join(FILES[0].0))?, expected);
        }
        Ok(())
    }

    #[test]
    fn refused_steps_say_why() -> Outcome {
        // The file to replace (None removes it), the step, and what the error holds.
        let incomplete = "task='t'\ngoal=''\nin_scope=[]\nout_of_scope=[]\nscenarios=[]\nconstraints=[]\nunclear=[]";
        let cases = [
            (FILES[4].0, Some(FILES[4].1), Step::Principles, "Skipped"),
            (FILES[4].0, Some(FILES[4].1), Step::Skeleton, "skeleton.toml: "),
            (FILES[3].0, None, Step::Description, "description.toml: "),
            (
                FILES[3].0,
                Some(incomplete),
                Step::Description,
                "CheckFailed(Description)",
            ),
        ];
        for (index, (file, text, step, expected)) in cases.into_iter().enumerate() {
            let dir = Dir::new(&format!("refused-{index}"))?;
            match text {
                Some(text) => std::fs::write(dir.0.join(file), text)?,
                None => std::fs::remove_file(dir.0.join(file))?,
            }
            let error = record_step(&dir.0, &dir.events()?, who(), step, &env("claude")).err();
            assert!(error.as_ref().is_some_and(|e| e.contains(expected)), "{error:?}");
        }
        Ok(())
    }

    #[test]
    fn a_tested_requirement_without_a_plan_item_refuses_the_plan_step() -> Outcome {
        let mut dir = Dir::new("unplanned")?;
        walk(&mut dir, Step::Plan)?;
        let block = |id: &str, check: &str| format!("\n### {id} More\n- What: more\n- Check: {check}\n");
        let more = [
            block("R-002", "test: two"),
            block("R-003", "inspection: look"),
            block("R-004", "test: four"),
        ];
        std::fs::write(dir.0.join(FILES[2].0), format!("{}{}", FILES[2].1, more.concat()))?;
        let error = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")).err();
        assert_eq!(
            error.as_deref(),
            Some("step Plan refused: R-002 has no plan item; R-004 has no plan item")
        );
        let plan = FILES[1].1.replace("\"R-001\"", "\"R-001\", \"R-002\", \"R-004\"");
        std::fs::write(dir.0.join(FILES[1].0), plan)?;
        record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude"))?;
        Ok(())
    }

    #[test]
    fn a_test_checked_parent_named_by_no_unit_refuses_the_plan_step() -> Outcome {
        let more = format!("{}\n### R-002 More\n- What: more\n- Check: test: two\n", FILES[2].1);
        let plan = FILES[1].1.replace("\"R-001\"", "\"R-001\", \"R-002\"");
        let listed = |lists: &str| {
            format!(
                "{plan}\n[[unit]]\nid = \"U-001\"\nitem = \"P-001\"\ntitle = \"add\"\nfiles = [\"a\"]\nsize = 10\nwhat = \"add\"\ncheck = \"cargo test\"{lists}"
            )
        };
        let refusal = Some("step Plan refused: R-002 of P-001 is named by no unit".to_owned());
        let cases = [
            (listed("\nrequirements = [\"R-001\"]"), refusal),
            (listed("\nrequirements = [\"R-001\", \"R-002\"]"), None),
            (listed(""), None),
        ];
        for (index, (plan, expected)) in cases.into_iter().enumerate() {
            let mut dir = Dir::new(&format!("unnamed-{index}"))?;
            walk(&mut dir, Step::Plan)?;
            std::fs::write(dir.0.join(FILES[2].0), &more)?;
            std::fs::write(dir.0.join(FILES[1].0), plan)?;
            let error = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")).err();
            assert_eq!(error, expected);
        }
        Ok(())
    }

    #[test]
    fn plan_step_asks_no_item_for_a_recovered_requirement_of_an_existing_project() -> Outcome {
        let recovered = "[[req]]\nid = \"RC-001\"\ntext = \"t\"\nmark = \"confirmed\"\ncode = [\"a.rs\"]\nrequirement = \"R-001\"\n";
        let more = format!("{}\n### R-002 More\n- What: more\n- Check: test: two\n", FILES[2].1);
        let plan = FILES[1].1.replace("\"R-001\"", "\"R-002\"");
        let refused = |id: &str| Some(format!("step Plan refused: {id} has no plan item"));
        let cases = [
            (ProjectKind::Existing, &plan, None),
            (ProjectKind::New, &plan, refused("R-001")),
            (ProjectKind::Existing, &FILES[1].1.to_owned(), refused("R-002")),
            (ProjectKind::Existing, &plan, refused("R-001")),
        ];
        for (index, (kind, plan, expected)) in cases.into_iter().enumerate() {
            let mut dir = Dir::of(&format!("recovered-{index}"), kind)?;
            // The program added the project: only then the template runs for an existing one.
            let created = serde_json::json!({"seq": 0, "kind": "project_created", "project": "demo", "who": who()});
            dir.1.append(serde_json::from_value(created)?)?;
            for step in Step::all().into_iter().take_while(|step| *step != Step::Plan) {
                dir.1.append(step_event("demo", step, who()))?;
            }
            let link = if index < 3 { "requirement" } else { "other" };
            let recovered = recovered.replace("requirement", link);
            std::fs::write(dir.0.join(".kapel/recovered.toml"), recovered)?;
            std::fs::write(dir.0.join(FILES[2].0), &more)?;
            std::fs::write(dir.0.join(FILES[1].0), plan)?;
            let error = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")).err();
            assert_eq!(error, expected);
        }
        Ok(())
    }

    #[test]
    fn a_unit_check_in_prose_refuses_the_plan_step() -> Outcome {
        let mut dir = Dir::new("prose-check")?;
        walk(&mut dir, Step::Plan)?;
        let plan = |check: &str| {
            let unit = "[[unit]]\nid = \"U-001\"\nitem = \"P-001\"\ntitle = \"add\"\nfiles = [\"a\"]\nsize = 10\nwhat = \"add\"";
            std::fs::write(
                dir.0.join("plan.toml"),
                format!("{}\n{unit}\ncheck = \"{check}\"", FILES[1].1),
            )
        };
        plan("Make sure a task is listed")?;
        let error = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")).err();
        assert!(
            error
                .as_ref()
                .is_some_and(|e| e.starts_with("step Plan refused: unit U-001: ") && e.contains("`Make`")),
            "{error:?}"
        );
        plan("cargo test")?;
        record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude"))?;
        Ok(())
    }

    #[test]
    fn units_with_overlapping_files_need_a_dependency_to_pass_the_plan_step() -> Outcome {
        let mut dir = Dir::new("overlap")?;
        walk(&mut dir, Step::Plan)?;
        let unit = |id: &str, file: &str, deps: &str| {
            format!(
                "\n[[unit]]\nid = \"{id}\"\nitem = \"P-001\"\ntitle = \"add\"\nwhat = \"add\"\nsize = 10\n\
                 files = [\"{file}\"]\ndeps = [{deps}]\ncheck = \"cargo test\""
            )
        };
        let step =
            |dir: &Dir, third: &str, middle: &str| -> Result<Result<Event, String>, Box<dyn std::error::Error>> {
                let units = [
                    unit("U-001", "src/tasks.rs", ""),
                    unit("U-002", "docs", middle),
                    unit("U-003", "src", third),
                ];
                std::fs::write(dir.0.join("plan.toml"), format!("{}{}", FILES[1].1, units.concat()))?;
                Ok(record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")))
            };
        let error = step(&dir, "", "")?.err();
        assert!(
            error
                .as_ref()
                .is_some_and(|e| e.contains("units U-001 and U-003 both name src/tasks.rs") && e.contains("to deps")),
            "{error:?}"
        );
        step(&dir, "\"U-001\"", "")??;
        step(&dir, "\"U-002\"", "\"U-001\"")??;
        Ok(())
    }

    #[test]
    fn plan_step_refuses_a_unit_that_could_never_be_given_out() -> Outcome {
        let mut dir = Dir::new("never-given-out")?;
        walk(&mut dir, Step::Plan)?;
        let unit = |id: &str, item: &str, rest: &str| {
            format!("\n[[unit]]\nid = \"{id}\"\nitem = \"{item}\"\ntitle = \"add\"\nwhat = \"add\"\n{rest}")
        };
        let good = "size = 10\nfiles = [\"a\"]\ncheck = \"cargo test\"";
        let bad = [
            unit("U-001", "P-001", &good.replace("10", "5000")),
            unit("U-002", "P-001", "size = 10\nfiles = []"),
            unit("U-003", "P-009", &good.replace("\"a\"", "\"c\"")),
            unit(
                "U-004",
                "P-001",
                &format!("{}\ncut = \"horizontal\"", good.replace("\"a\"", "\"d\"")),
            ),
        ];
        std::fs::write(dir.0.join("plan.toml"), format!("{}{}", FILES[1].1, bad.concat()))?;
        let error = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")).err();
        let error = error.unwrap_or_default();
        for expected in [
            "Unit U-001 size 5000 is above the limit",
            "Unit U-002 has no list of files",
            "Unit U-002 has no way of checking",
            "Unit U-003 has no link to a known requirement",
            "Horizontal unit U-004 names no contract or stub",
        ] {
            assert!(error.contains(expected), "{expected}: {error}");
        }
        // A dependency not yet done and an unclear item pass with time.
        let plan = format!("{}\nunclear = true", FILES[1].1);
        let later = [
            unit("U-001", "P-001", good),
            unit("U-002", "P-001", &format!("{good}\ndeps = [\"U-001\"]")),
        ];
        std::fs::write(dir.0.join("plan.toml"), format!("{plan}{}", later.concat()))?;
        record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude"))?;
        Ok(())
    }

    #[test]
    fn plan_step_refuses_unknown_dependencies_cycles_and_duplicate_ids() -> Outcome {
        let mut dir = Dir::new("bad-deps")?;
        walk(&mut dir, Step::Plan)?;
        let unit = |id: &str, file: &str, deps: &str| {
            format!(
                "\n[[unit]]\nid = \"{id}\"\nitem = \"P-001\"\ntitle = \"add\"\nwhat = \"add\"\nsize = 10\n\
                 files = [\"{file}\"]\ndeps = [{deps}]\ncheck = \"cargo test\""
            )
        };
        let cases = [
            (
                unit("U-003", "a", "\"P-002\""),
                "unit U-003: dependency P-002 is not a unit of the plan",
            ),
            (
                unit("U-001", "a", "\"U-002\"") + &unit("U-002", "b", "\"U-001\""),
                "unit U-001: dependency cycle",
            ),
            (
                unit("U-001", "a", "") + &unit("U-001", "b", ""),
                "unit U-001: duplicate id",
            ),
        ];
        for (units, expected) in cases {
            std::fs::write(dir.0.join("plan.toml"), format!("{}{units}", FILES[1].1))?;
            let error = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")).err();
            let error = error.unwrap_or_default();
            assert!(error.starts_with("step Plan refused: "), "{error}");
            assert!(error.contains(expected), "{expected}: {error}");
        }
        let valid = unit("U-001", "a", "") + &unit("U-002", "b", "\"U-001\"");
        std::fs::write(dir.0.join("plan.toml"), format!("{}{valid}", FILES[1].1))?;
        record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude"))?;
        Ok(())
    }

    #[test]
    fn requirements_and_plan_are_recorded_around_the_steps_between() -> Outcome {
        let mut dir = Dir::new("walk")?;
        walk(&mut dir, Step::Plan)?;
        assert_eq!(progress("demo", &dir.events()?).next(), Some(Step::Plan));
        let event = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude"))?;
        dir.1.append(event)?;
        assert_eq!(progress("demo", &dir.events()?).next(), None);
        Ok(())
    }

    #[test]
    fn the_plan_event_holds_the_checks_whose_file_a_later_unit_deletes() -> Outcome {
        let mut dir = Dir::new("deleted-later")?;
        walk(&mut dir, Step::Plan)?;
        let unit = |id: &str, deps: &str, what: &str, check: &str| {
            format!(
                "[[unit]]\nid = \"{id}\"\nitem = \"P-001\"\ntitle = \"t\"\ndeps = {deps}\nfiles = [\"tests/a.py\"]\nsize = 1\nwhat = \"{what}\"\ncheck = \"{check}\"\n"
            )
        };
        let plan = format!(
            "{}\n{}{}",
            FILES[1].1,
            unit("U-1", "[]", "add", "cargo test tests/a.py"),
            unit("U-2", "[\"U-1\"]", "delete the placeholder", "cargo test")
        );
        std::fs::write(dir.0.join("plan.toml"), plan)?;
        let event = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude"))?;
        let want = serde_json::json!([{"unit": "U-1", "later": "U-2", "file": "tests/a.py"}]);
        assert_eq!(
            event.data.as_ref().map(|d| d["check_file_deleted_later"].clone()),
            Some(want)
        );
        Ok(())
    }

    #[test]
    fn without_the_plan_file_the_plan_step_takes_the_plan_of_the_journal() -> Outcome {
        let mut dir = Dir::new("rebuilt")?;
        walk(&mut dir, Step::Plan)?;
        std::fs::remove_file(dir.0.join("plan.toml"))?;
        let error = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")).err();
        assert!(error.as_ref().is_some_and(|e| e.contains("plan.toml: ")), "{error:?}");
        let mut core = Core::open(&dir.0.join("journal.jsonl")).map_err(|error| format!("{error:?}"))?;
        // The event keeps no item count: a journal plan without items is refused, the one with an item passes.
        let empty = parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?;
        record_plan_file(&mut core, "demo", &empty).map_err(|error| format!("{error:?}"))?;
        let error = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude")).err();
        assert!(
            error.as_ref().is_some_and(|e| e.contains("CheckFailed(Plan)")),
            "{error:?}"
        );
        let plan = parse_plan(FILES[1].1).map_err(|error| format!("{error:?}"))?;
        record_plan_file(&mut core, "demo", &plan).map_err(|error| format!("{error:?}"))?;
        // The registration of the temp journal has seq 0: the events are read from the file.
        let event = record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env("claude"))?;
        assert_eq!(event.project, "demo");
        assert_eq!(
            event.data,
            Some(serde_json::json!({ "step": Step::Plan, "check_file_deleted_later": [] }))
        );
        core.record(event).map_err(|error| format!("{error:?}"))?;
        assert_eq!(progress("demo", &dir.events()?).next(), None);
        Ok(())
    }

    #[test]
    fn a_requirements_finding_and_an_empty_plan_are_refused() -> Outcome {
        // The file to replace, its new text, the step, and what the error holds.
        let cases = [
            (
                FILES[2].0,
                "### R-001 Add\n- What: add",
                Step::Requirements,
                "R-001: the 'Check' line is missing",
            ),
            (FILES[1].0, "wave = 1", Step::Plan, "CheckFailed(Plan)"),
        ];
        for (index, (file, text, step, expected)) in cases.into_iter().enumerate() {
            let mut dir = Dir::new(&format!("defect-{index}"))?;
            walk(&mut dir, step)?;
            std::fs::write(dir.0.join(file), text)?;
            let error = record_step(&dir.0, &dir.events()?, who(), step, &env("claude")).err();
            assert!(error.as_ref().is_some_and(|e| e.contains(expected)), "{error:?}");
        }
        Ok(())
    }

    /// Journals the owner's word of the kind on the target of project "demo".
    fn say(dir: &mut Dir, kind: WordKind, target: String, verdict: Verdict) -> Outcome {
        let subject = Subject {
            project: "demo".into(),
            target,
        };
        let word = OwnerWord::new(kind, "so be it".into(), subject, 1, Some(verdict), None, None);
        dir.1.append(word_event(&word.map_err(|error| format!("{error:?}"))?))?;
        Ok(())
    }

    #[test]
    fn view_and_stack_need_the_owner_word_from_the_journal() -> Outcome {
        let retelling = toml::from_str::<Retelling>(FILES[5].1)?;
        let cases = [
            (Step::ViewConfirmation, WordKind::View, retelling.target()),
            (Step::Stack, WordKind::Stack, StackRecord::target().to_string()),
        ];
        for (index, (step, kind, target)) in cases.into_iter().enumerate() {
            let mut dir = Dir::new(&format!("word-{index}"))?;
            walk(&mut dir, step)?;
            // No word, then a no, are refused; the latest yes passes.
            for verdict in [None, Some(Verdict::No), Some(Verdict::Yes)] {
                if let Some(verdict) = verdict {
                    say(&mut dir, kind, target.clone(), verdict)?;
                }
                let error = record_step(&dir.0, &dir.events()?, who(), step, &env("claude")).err();
                assert_eq!(error.is_none(), verdict == Some(Verdict::Yes), "{verdict:?}: {error:?}");
                let told = if step == Step::ViewConfirmation && verdict == Some(Verdict::No) {
                    "the owner said no to this retelling: so be it. Ask the owner"
                } else {
                    "CheckFailed"
                };
                assert!(error.is_none_or(|error| error.contains(told)), "{verdict:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_no_on_the_retelling_is_told_and_not_asked_again_until_the_retelling_changes() -> Outcome {
        let mut dir = Dir::new("retelling-no")?;
        walk(&mut dir, Step::ViewConfirmation)?;
        let retelling = toml::from_str::<Retelling>(FILES[5].1)?;
        let events = dir.events()?;
        assert!(waits_for_word(&dir.0, &events, Step::ViewConfirmation).is_some());
        let subject = Subject {
            project: "demo".into(),
            target: retelling.target(),
        };
        let word = OwnerWord::new(
            WordKind::View,
            "no".into(),
            subject,
            1,
            Some(Verdict::No),
            Some("too vague".into()),
            None,
        );
        dir.1.append(word_event(&word.map_err(|error| format!("{error:?}"))?))?;
        let events = dir.events()?;
        assert!(waits_for_word(&dir.0, &events, Step::ViewConfirmation).is_none());
        let error = record_step(&dir.0, &events, who(), Step::ViewConfirmation, &env("claude")).err();
        let told = "step View confirmation refused: the owner said no to this retelling: too vague. Ask the owner what is wrong, then write a changed .kapel/template/retelling.toml";
        assert_eq!(error.as_deref(), Some(told));
        let file = dir.0.join(FILES[5].0);
        std::fs::write(&file, FILES[5].1.replace("a list", "a longer list"))?;
        let changed = waits_for_word(&dir.0, &dir.events()?, Step::ViewConfirmation);
        assert!(changed.is_some_and(|(target, _)| target != retelling.target()));
        Ok(())
    }

    #[test]
    fn the_stack_item_offers_the_options_and_a_disagreeing_record_asks_nothing() -> Outcome {
        let mut dir = Dir::new("stack-item")?;
        walk(&mut dir, Step::Stack)?;
        // A core of its own: its start comes first, so the registration is among the events after 0.
        let mut core = Core::open(&dir.0.join("core.jsonl"))?;
        for recorded in dir.events()? {
            core.record(recorded.event().clone())
                .map_err(|error| format!("{error:?}"))?;
        }
        crate::wire_projectcli::raise_item(&mut core, &dir.0, Step::Stack)?;
        let events = core.events_after(0);
        let added = events
            .iter()
            .map(Recorded::event)
            .find(|e| e.kind == "inbox_item_added");
        let data = added.and_then(|e| e.data.clone()).ok_or("no item")?;
        assert_eq!(data["kind"], "stack_choice");
        assert_eq!(data["options"], serde_json::json!(["Rust", "Go", "Pick it yourself"]));
        assert_eq!(data["recommended"], 0);
        assert_eq!(data["title"], "a tool\nRust: fast (recommended)\nGo: simple");
        let subject = Subject {
            project: "demo".into(),
            target: StackRecord::target().into(),
        };
        let word = OwnerWord::new(WordKind::Stack, "Go".into(), subject, 1, None, None, None);
        core.record(word_event(&word.map_err(|error| format!("{error:?}"))?))
            .map_err(|error| format!("{error:?}"))?;
        let before = core.events_after(0).len();
        let error = record_step(&dir.0, core.events_after(0), who(), Step::Stack, &env("claude")).err();
        let told = "step Stack refused: the owner chose Go: write decision = { owner = { option = 1 } }";
        assert_eq!(error.as_deref(), Some(told));
        assert!(waits_for_word(&dir.0, core.events_after(0), Step::Stack).is_none());
        crate::wire_projectcli::raise_item(&mut core, &dir.0, Step::Stack)?;
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn one_stack_option_is_a_yes_or_no_for_an_existing_project_and_refused_for_a_new_one() -> Outcome {
        for kind in [ProjectKind::Existing, ProjectKind::New] {
            let existing = kind == ProjectKind::Existing;
            let mut dir = Dir::of(&format!("one-stack-{existing}"), kind)?;
            let one = FILES[6].1.replace(", { name = \"Go\", comparison = \"simple\" }", "");
            std::fs::write(dir.0.join(FILES[6].0), one)?;
            let created = serde_json::json!({"seq": 0, "kind": "project_created", "project": "demo", "who": who()});
            dir.1.append(serde_json::from_value(created)?)?;
            for step in Step::all().into_iter().take_while(|step| *step != Step::Stack) {
                dir.1.append(step_event("demo", step, who()))?;
            }
            let mut core = Core::open(&dir.0.join("core.jsonl"))?;
            for recorded in dir.events()? {
                core.record(recorded.event().clone())
                    .map_err(|error| format!("{error:?}"))?;
            }
            crate::wire_projectcli::raise_item(&mut core, &dir.0, Step::Stack)?;
            let mut events = core.events_after(0).iter().map(Recorded::event);
            let item = events.find(|e| e.kind == "inbox_item_added");
            let item = item.and_then(|e| e.data.clone());
            assert_eq!(item.is_some(), existing);
            if let Some(data) = item {
                assert_eq!(data["kind"], "stack_choice");
                assert_eq!(data["options"], serde_json::json!(["Yes", "No"]));
                assert_eq!(data["title"], "a tool\nIs Rust the stack of this repository? fast");
            }
            say(&mut dir, WordKind::Stack, StackRecord::target().into(), Verdict::Yes)?;
            let error = record_step(&dir.0, &dir.events()?, who(), Step::Stack, &env("claude")).err();
            let told = (!existing).then(|| "step Stack refused: Step(CheckFailed(Stack))".to_owned());
            assert_eq!(error, told);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_structure_review_refuses_with_its_reasons_or_records_the_step_and_its_session() -> Outcome {
        for verdict in ["fail", "pass"] {
            let mut dir = Dir::new(&format!("structure-review-{verdict}"))?;
            walk(&mut dir, Step::Structure)?;
            let env = stand_in(&dir, verdict)?;
            let mut journal = Vec::new();
            let to = (&mut journal, &mut Vec::new());
            let result = record_step_journaled(&dir.0, &dir.events()?, who(), Step::Structure, &env, to);
            match result {
                Ok(event) => assert_eq!((verdict, event.kind.as_str()), ("pass", "project_step_done")),
                Err(error) => assert!(verdict == "fail" && error.ends_with("model-b high"), "{error}"),
            }
            let kinds: Vec<_> = journal.iter().map(|event| event.kind.as_str()).collect();
            assert_eq!(kinds, ["session_created", "session_init", "session_result"]);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn structure_needs_the_journal_baseline_in_both_diagrams() -> Outcome {
        // The new baseline line of structure.toml, whether the journal has a baseline, and what the error holds.
        let cases = [
            ("baseline = 1", true, ""),
            ("baseline = 2", true, "CheckFailed(Structure)"),
            ("", true, "CheckFailed(Structure)"),
            ("baseline = 1", false, "no baseline"),
        ];
        for (index, (line, based, expected)) in cases.into_iter().enumerate() {
            let mut dir = Dir::new(&format!("structure-{index}"))?;
            if based {
                walk(&mut dir, Step::Structure)?;
            }
            std::fs::write(dir.0.join(FILES[7].0), FILES[7].1.replace("baseline = 1", line))?;
            let env = stand_in(&dir, "pass")?;
            let error = record_step(&dir.0, &dir.events()?, who(), Step::Structure, &env).err();
            assert_eq!(error.is_none(), expected.is_empty(), "{error:?}");
            assert!(error.is_none_or(|error| error.contains(expected)));
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn structure_records_the_optional_sensitive_paths() -> Outcome {
        // The line added to the project file, and the list the event must carry.
        let cases = [("", "[]"), ("sensitive_paths = [\"src/auth/\"]", "[\"src/auth/\"]")];
        for (index, (line, expected)) in cases.into_iter().enumerate() {
            let mut dir = Dir::new(&format!("sensitive-{index}"))?;
            walk(&mut dir, Step::Structure)?;
            std::fs::write(dir.0.join(FILES[0].0), format!("{}\n{line}", FILES[0].1))?;
            let env = stand_in(&dir, "pass")?;
            let event = record_step(&dir.0, &dir.events()?, who(), Step::Structure, &env)?;
            let list = event.data.as_ref().and_then(|data| data.get("sensitive_paths"));
            assert_eq!(list.map(ToString::to_string).as_deref(), Some(expected), "{event:?}");
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_skeleton_step_is_recorded_when_green_and_lists_its_problems_when_not() -> Outcome {
        use crate::wire_skeleton::tests::commit_skeleton;
        // The linter command, and what the error holds.
        let cases = [("true", ""), ("exit 3", "Red(Linter)")];
        for (index, (linter, expected)) in cases.into_iter().enumerate() {
            let mut dir = Dir::new(&format!("step-skeleton-{index}"))?;
            walk(&mut dir, Step::Skeleton)?;
            commit_skeleton(&dir.0, ["true", linter, "true"])?;
            let result = record_step(&dir.0, &dir.events()?, who(), Step::Skeleton, &env("claude"));
            assert_eq!(result.is_ok(), expected.is_empty(), "{result:?}");
            match result {
                Ok(event) => {
                    let steps = event.data.as_ref().and_then(|data| data.get("gate_steps"));
                    let steps = steps.and_then(serde_json::Value::as_array).ok_or("no gate_steps")?;
                    let got: Vec<_> = steps.iter().map(|s| (s["name"].as_str(), s["run"].as_str())).collect();
                    let want = [("build", "true"), ("lint", linter), ("test", "true")];
                    assert_eq!(got, want.map(|(name, run)| (Some(name), Some(run))));
                    assert!(steps.iter().all(|s| s["heavy"] == true && s["timeout"] == 30));
                }
                Err(error) => assert!(error.contains(expected)),
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_refused_skeleton_step_holds_the_output_of_the_failing_part() -> Outcome {
        use crate::wire_skeleton::tests::commit_skeleton;
        let mut dir = Dir::new("step-skeleton-output")?;
        walk(&mut dir, Step::Skeleton)?;
        // The word is not in the command text, so only the output can hold it.
        commit_skeleton(&dir.0, ["printf '%s%s\\n' bro ken; exit 1", "true", "true"])?;
        let error = record_step(&dir.0, &dir.events()?, who(), Step::Skeleton, &env("claude")).err();
        let error = error.unwrap_or_default();
        assert!(error.contains("build: red\nbroken"), "{error}");
        Ok(())
    }

    /// A folder at the skeleton step with the committed skeleton and the project switched to a system of `elements`.
    #[cfg(target_os = "linux")]
    pub(crate) fn skeleton_dir(
        tag: &str,
        kind: ProjectKind,
        elements: Vec<kapel_env::class::Element>,
    ) -> Result<(Dir, Vec<Recorded>), String> {
        use crate::wire_skeleton::tests::commit_skeleton;
        use kapel_core::core::Core;
        use kapel_env::change::Actor;
        use kapel_env::package::{Package, Version};
        use kapel_system::record::Author;
        use kapel_system::system::System;
        use kapel_wire::projectlife::switch_project_system;
        use kapel_wire::systemword::{Asked, create_system};
        let e = |error: Box<dyn std::error::Error>| error.to_string();
        let mut dir = Dir::of(tag, kind).map_err(e)?;
        let created = serde_json::json!({"seq": 0, "kind": "project_created", "project": "demo", "who": who()});
        let created = serde_json::from_value(created).map_err(|e| e.to_string())?;
        let before = Step::all().into_iter().take_while(|step| *step != Step::Skeleton);
        for event in std::iter::once(created).chain(before.map(|step| step_event("demo", step, who()))) {
            dir.1.append(event).map_err(|e| e.to_string())?;
        }
        commit_skeleton(&dir.0, ["true", "true", "true"]).map_err(e)?;
        let mut core = Core::open(&dir.0.join("core.jsonl")).map_err(|e| format!("{e:?}"))?;
        for recorded in dir.events().map_err(e)? {
            core.record(recorded.event().clone()).map_err(|e| format!("{e:?}"))?;
        }
        let author = Who {
            role: kapel_model::Role::Center,
            session: Some("s1".into()),
            ..who()
        };
        let author = Author::new(author).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        let system = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements,
                docs: vec![],
            },
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let owner = Who {
            role: kapel_model::Role::Owner,
            ..who()
        };
        switch_project_system(&mut core, "demo", owner, "web").map_err(|e| format!("{e:?}"))?;
        Ok((dir, core.events_after(0).to_vec()))
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_red_skeleton_check_of_the_system_keeps_the_skeleton_step_unpassed() -> Outcome {
        use kapel_env::class::{Class, Element, ElementKind, Topic};
        // The command of the second check, and what the error holds.
        let cases = [("true", ""), ("exit 4", "skeleton checks not green: second;")];
        for (index, (command, expected)) in cases.into_iter().enumerate() {
            let check = |(id, command): (&str, &str)| Element {
                id: id.into(),
                kind: ElementKind::Check,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: format!("#kapel step: skeleton\n{command}"),
            };
            let elements = [("first", "test -f plan.toml"), ("second", command)].map(check).into();
            let (dir, events) = skeleton_dir(&format!("step-check-{index}"), ProjectKind::New, elements)?;
            let error = record_step(&dir.0, &events, who(), Step::Skeleton, &env("claude")).err();
            assert_eq!(error.is_none(), expected.is_empty(), "{error:?}");
            assert!(error.is_none_or(|error| error.contains(expected)));
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_declared_language_needs_an_enabled_signs_element_in_the_system_to_pass_the_skeleton_step() -> Outcome {
        use kapel_env::class::{Class, Element, ElementKind, Topic};
        let signs = |language: &str, enabled| Element {
            id: format!("signs-{language}"),
            kind: ElementKind::Signs,
            class: Class::Quality,
            topic: Topic::Other,
            enabled,
            text: format!("language = {language:?}\nextensions = [\"x\"]\ntest_start = [\"t\"]\nchecks = [\"c\"]"),
        };
        // The signs of the system, and whether the step passes.
        let cases = [
            (vec![signs("python", true)], false),
            (vec![signs("python", true), signs("go", false)], false),
            (vec![signs("python", true), signs("go", true)], true),
        ];
        for (index, (elements, passes)) in cases.into_iter().enumerate() {
            let (dir, events) = skeleton_dir(&format!("step-signs-{index}"), ProjectKind::New, elements)?;
            // A Python tip needs its manifest to pass the step.
            std::fs::write(dir.0.join("pyproject.toml"), "")?;
            crate::wire_skeleton::tests::commit_skeleton(&dir.0, ["true", "true", "true"])?;
            let file = dir.0.join(".kapel/project.toml");
            let text = std::fs::read_to_string(&file)?;
            std::fs::write(&file, format!("languages = [\"python\", \"go\"]\n{text}"))?;
            let error = record_step(&dir.0, &events, who(), Step::Skeleton, &env("claude")).err();
            assert_eq!(error.is_none(), passes, "{error:?}");
            let error = error.unwrap_or_default();
            assert_eq!(error.contains("signs:go"), !passes, "{error}");
            assert!(!error.contains("signs:python"), "{error}");
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_an_existing_project_passes_the_skeleton_step_without_a_python_manifest() -> Outcome {
        for (index, kind) in [ProjectKind::New, ProjectKind::Existing].into_iter().enumerate() {
            let (dir, events) = skeleton_dir(&format!("step-manifest-{index}"), kind, vec![])?;
            std::fs::write(dir.0.join("tool.py"), "")?;
            crate::wire_skeleton::tests::commit_skeleton(&dir.0, ["true", "true", "true"])?;
            let error = record_step(&dir.0, &events, who(), Step::Skeleton, &env("claude")).err();
            let error = error.unwrap_or_default();
            assert_eq!(error.contains("manifest:python"), kind == ProjectKind::New, "{error}");
        }
        Ok(())
    }

    #[test]
    fn a_topic_of_the_system_must_be_named_or_marked_not_relevant_in_the_requirements() -> Outcome {
        use kapel_core::core::Core;
        use kapel_env::change::Actor;
        use kapel_env::class::{Class, Element, ElementKind, Topic};
        use kapel_env::package::{Package, Version};
        use kapel_system::record::Author;
        use kapel_system::system::System;
        use kapel_wire::projectlife::switch_project_system;
        use kapel_wire::systemword::{Asked, create_system};
        let mut dir = Dir::new("topics")?;
        walk(&mut dir, Step::Requirements)?;
        let mut core = Core::open(&dir.0.join("core.jsonl"))?;
        for recorded in dir.events()? {
            core.record(recorded.event().clone())?;
        }
        let center = Who {
            role: kapel_model::Role::Center,
            session: Some("s1".into()),
            ..who()
        };
        let author = Author::new(center).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        let setting = "name = 'req_characteristics'\ngroup = 'requirements'\ndomain = { values = ['off', 'on'] }\n\
                       default = 'on'\nreason = 'test'";
        let topics = "kind = 'topics'\n[[topic]]\nname = 'zebra'\naliases = []";
        let element = |id: &str, kind, text: &str| Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.into(),
        };
        let system = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![
                    element("req_characteristics", ElementKind::Setting, setting),
                    element("topics", ElementKind::Data, topics),
                ],
                docs: vec![],
            },
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let owner = Who {
            role: kapel_model::Role::Owner,
            ..who()
        };
        switch_project_system(&mut core, "demo", owner, "web")?;
        let error = record_step(&dir.0, core.events_after(0), who(), Step::Requirements, &env("claude")).err();
        assert!(error.is_some_and(|error| error.contains("zebra")));
        let path = dir.0.join(FILES[2].0);
        let text = std::fs::read_to_string(&path)?;
        std::fs::write(&path, format!("Not relevant: zebra: no animals\n\n{text}"))?;
        record_step(&dir.0, core.events_after(0), who(), Step::Requirements, &env("claude"))?;
        Ok(())
    }

    #[test]
    fn a_vague_word_of_the_system_list_is_a_finding_and_a_project_without_a_list_is_unchanged() -> Outcome {
        use kapel_core::core::Core;
        use kapel_env::change::Actor;
        use kapel_env::class::{Class, Element, ElementKind, Topic};
        use kapel_env::package::{Package, Version};
        use kapel_system::record::Author;
        use kapel_system::system::System;
        use kapel_wire::projectlife::switch_project_system;
        use kapel_wire::systemword::{Asked, create_system};
        let mut dir = Dir::new("vague")?;
        walk(&mut dir, Step::Requirements)?;
        let path = dir.0.join(FILES[2].0);
        let text = std::fs::read_to_string(&path)?;
        std::fs::write(&path, text.replace("a task is added", "a snappy task is added"))?;
        record_step(&dir.0, &dir.events()?, who(), Step::Requirements, &env("claude"))?;
        let mut core = Core::open(&dir.0.join("core.jsonl"))?;
        for recorded in dir.events()? {
            core.record(recorded.event().clone())?;
        }
        let center = Who {
            role: kapel_model::Role::Center,
            session: Some("s1".into()),
            ..who()
        };
        let author = Author::new(center).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        let language = "name = 'req_wording_language'\ngroup = 'requirements'\ndomain = 'words'\n\
                        default = ['English']\nreason = 'test'";
        let wording = "kind = 'wording'\nlanguage = 'english'\nvague = ['snappy']\nhow = []";
        let element = |id: &str, kind, text: &str| Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.into(),
        };
        let system = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![
                    element("req_wording_language", ElementKind::Setting, language),
                    element("en", ElementKind::Data, wording),
                    element(
                        "en-rust",
                        ElementKind::Data,
                        "kind = 'wording'\nlanguage = 'english'\nstack = 'rust'\nvague = ['task']\nhow = []",
                    ),
                ],
                docs: vec![],
            },
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let owner = Who {
            role: kapel_model::Role::Owner,
            ..who()
        };
        switch_project_system(&mut core, "demo", owner, "web")?;
        let error = record_step(&dir.0, core.events_after(0), who(), Step::Requirements, &env("claude")).err();
        assert!(error.is_some_and(|error| error.contains("snappy") && !error.contains("\"task\"")));
        let file = dir.0.join(".kapel/project.toml");
        let text = std::fs::read_to_string(&file)?;
        std::fs::write(&file, format!("languages = [\"rust\"]\n{text}"))?;
        let error = record_step(&dir.0, core.events_after(0), who(), Step::Requirements, &env("claude")).err();
        assert!(error.is_some_and(|error| error.contains("task")));
        Ok(())
    }

    /// A stand-in claude that marks its start in the project folder and answers `verdict` and the model and effort it got.
    #[cfg(target_os = "linux")]
    fn stand_in(dir: &Dir, verdict: &str) -> Result<StepEnv, Box<dyn std::error::Error>> {
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"],
        ] {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(&dir.0)
                .status()?;
            assert!(status.success(), "git {args:?}");
        }
        let script = format!(
            r#"#!/bin/sh
touch started
prev=x
for a in "$@"; do [ "$prev" = --model ] && model=$a; [ "$prev" = --effort ] && effort=$a; prev=$a; done
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s","model":"m","capabilities":[]}}'
    printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"VERDICT: {verdict}\n'"$model $effort"'"}}'
done
"#
        );
        let path = dir.0.join("claude.sh");
        crate::testdir::write_exec(&path, &script)?;
        Ok(env(&path.to_string_lossy()))
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_base_version_is_recorded_when_the_review_passes_and_nothing_when_it_fails() -> Outcome {
        // The verdict, and what the error holds when the step is refused.
        let cases = [("pass", ""), ("fail", "CheckFailed(BaseVersion)): model-b high")];
        for (verdict, expected) in cases {
            let mut dir = Dir::new(&format!("base-{verdict}"))?;
            walk(&mut dir, Step::BaseVersion)?;
            let env = stand_in(&dir, verdict)?;
            let result = record_step(&dir.0, &dir.events()?, who(), Step::BaseVersion, &env);
            assert_eq!(result.is_ok(), expected.is_empty(), "{result:?}");
            let baseline = match result {
                Ok(event) => {
                    let data = event.data.clone().ok_or("no data")?;
                    assert_eq!(data["review"], "model-b high");
                    let digest = "fd39e1151c2df2ba608a2627664f185c769d37fd436fd44c38f91b1be607b1c7";
                    assert_eq!(data["requirements_sha256"], digest);
                    dir.1.append(event)?;
                    Some(1)
                }
                Err(error) => {
                    assert!(error.contains(expected), "{error}");
                    None
                }
            };
            let events = dir.events()?;
            assert_eq!(steplog::baseline("demo", &events), baseline);
            assert_eq!(
                progress("demo", &events).next() == Some(Step::Stack),
                baseline.is_some()
            );
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_reviewer_is_started_out_of_order_or_on_a_red_form_check() -> Outcome {
        // Whether the steps before are walked, the requirements text, and what the error holds.
        let cases = [
            (false, FILES[2].1, "Skipped"),
            (true, "### R-001 Add\n- What: add", "form check is red"),
        ];
        for (index, (walked, requirements, expected)) in cases.into_iter().enumerate() {
            let mut dir = Dir::new(&format!("base-early-{index}"))?;
            if walked {
                walk(&mut dir, Step::BaseVersion)?;
            }
            std::fs::write(dir.0.join(FILES[2].0), requirements)?;
            let env = stand_in(&dir, "pass")?;
            let error = record_step(&dir.0, &dir.events()?, who(), Step::BaseVersion, &env).err();
            assert!(error.as_ref().is_some_and(|e| e.contains(expected)), "{error:?}");
            assert!(!dir.0.join("started").exists());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_owner_yes_on_the_current_requirements_accepts_the_base_version_without_a_review() -> Outcome {
        let digest = "fd39e1151c2df2ba608a2627664f185c769d37fd436fd44c38f91b1be607b1c7";
        // The target of the yes, the requirements text, and whether the step is recorded.
        let cases = [
            (format!("base-version/{digest}"), FILES[2].1, true),
            (
                format!("base-version/{digest}"),
                "### R-001 Add\n- What: a task is added twice\n- Check: test: add\n- Source: notes\n- Origin: derived\n",
                false,
            ),
            ("base-version/other".to_string(), FILES[2].1, false),
        ];
        for (index, (target, requirements, accepted)) in cases.into_iter().enumerate() {
            let mut dir = Dir::new(&format!("base-yes-{index}"))?;
            walk(&mut dir, Step::BaseVersion)?;
            say(&mut dir, WordKind::Version, target, Verdict::Yes)?;
            std::fs::write(dir.0.join(FILES[2].0), requirements)?;
            // A reviewer that fails when run: only the owner's word can pass the step.
            let env = stand_in(&dir, "fail")?;
            let result = record_step(&dir.0, &dir.events()?, who(), Step::BaseVersion, &env);
            assert_eq!(dir.0.join("started").exists(), !accepted);
            assert_eq!(result.is_ok(), accepted, "{result:?}");
            if let Ok(event) = result {
                let data = event.data.ok_or("no data")?;
                assert_eq!(data["review"], "accepted by the owner after 0 failed rounds");
                assert_eq!(data["requirements_sha256"], digest);
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_base_version_step_tags_the_commit_holding_the_requirements() -> Outcome {
        let mut dir = Dir::new("base-tag")?;
        walk(&mut dir, Step::BaseVersion)?;
        let env = stand_in(&dir, "pass")?;
        record_step(&dir.0, &dir.events()?, who(), Step::BaseVersion, &env)?;
        let git = |args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&dir.0)
                .output()?;
            Ok(String::from_utf8(out.stdout)?.trim().to_string())
        };
        assert_eq!(git(&["tag", "--list"])?, "requirements-v1");
        assert_eq!(
            git(&["rev-list", "-n1", "requirements-v1"])?,
            git(&["rev-parse", "HEAD"])?
        );
        assert!(git(&["ls-tree", "--name-only", "requirements-v1"])?.contains(FILES[2].0));
        assert!(set_baseline_tag(&dir.0, 1).is_ok());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_base_version_step_refuses_uncommitted_requirements() -> Outcome {
        let mut dir = Dir::new("base-tag-dirty")?;
        walk(&mut dir, Step::BaseVersion)?;
        let env = stand_in(&dir, "pass")?;
        std::fs::write(dir.0.join(FILES[2].0), format!("{}\n", FILES[2].1))?;
        let error = record_step(&dir.0, &dir.events()?, who(), Step::BaseVersion, &env).err();
        assert!(error.is_some_and(|e| e.to_string().contains("uncommitted changes")));
        let tags = std::process::Command::new("git")
            .args(["tag", "--list"])
            .current_dir(&dir.0)
            .output()?;
        assert!(tags.stdout.is_empty());
        Ok(())
    }
}
