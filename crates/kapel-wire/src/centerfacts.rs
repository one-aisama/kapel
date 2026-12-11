//! The task text of a center session: the preamble, the case, its unit, what the journal says and the answer format (R-091).

use crate::centeranswer::ANSWER_FORMAT;
use crate::centerapply::unchanged_no_result;
use crate::centercase::{Case, CaseKind, dead_deps, fixed_conditions, latest_refusal};
use crate::centerplan::with_cuts;
use crate::checkcmd::device_programs;
use crate::declaredvalue::effective_settings;
use crate::fixplan::with_fixes;
use crate::outcomeview::with_outcomes;
use crate::outlinecheck;
use crate::safetynet::SAFETY_NET;
use crate::settingslog::settings_from_events;
use crate::sizegate::SIZE_STEP;
use crate::subcentercase::escalation;
use crate::unitcounter::counter_settings;
use crate::viewchange::view_record;
use kapel_env::class::Class;
use kapel_env::declared::{Domain, Value as Declared};
use kapel_gate::fork::SmallEditLimits;
use kapel_gate::reviewtask::ParentText;
use kapel_journal::{Event, Recorded, State};
use kapel_model::UnitStatus;
use kapel_plan::PlanFile;
use serde_json::Value;
use std::collections::BTreeSet;

/// Said by every prompt of a center session.
pub const NO_SHELL: &str = "You have no shell: do not call Bash or PowerShell. \
List files with mcp__kapel__code_map and search with mcp__kapel__code_search; their paths are relative to the project's main checkout.";

const PREAMBLE: &str = "You are the center of this project's build; one unit waits for you. \
You only read and decide, the program carries the decision out.
Decide one of:
- rework: the executor works again with your note; a rework keeps the unit's check and files, \
to change them cut the unit, because each part carries its own check.
- cut: split the unit into 2 or more smaller parts; the old unit is dropped. \
The dropped unit's commits are not kept; each part starts from the tip of main after the parts before it, \
so the what of each part states everything it builds, never a change to the dropped unit's code; \
an executor always starts from its own base, never another unit's branch.
- wait: the unit waits for other units of the plan, where a rework is accepted.
- withdraw: the unit is not needed; for an item that carries the owner's view only after the owner's word.
- duplicate: the item of this unit duplicates another item of the plan; the unit is dropped.
- ask: the owner, only about how the product is built, money, risk to data or security, or release of a version; \
set withdraw_item true to ask to withdraw the item of this unit; \
also ask when a gate cannot run for a cause outside the code (a missing tool, a full machine).
An owner answer can only: release the unit to you with a note (rework), wait, defer, withdraw the item, \
or change a setting; an option that nothing in the program carries out has no effect.
";

/// The kinds of events about a unit that the center reads.
const KINDS: [&str; 24] = [
    "executor_question",
    "executor_question_answered",
    "gate_result",
    "system_gate_result",
    "review_verdict",
    "merge_failed",
    "unit_counter",
    "merge_blocked",
    "review_failed",
    "executor_gave_up",
    "executor_unclear",
    "session_start_rejected",
    "session_dropped",
    "result_refused",
    "center_decision",
    "inbox_item_answered",
    "cut_finer_due",
    "unit_stuck",
    "stuck_facts",
    "view_redirected",
    "gate_step_output",
    "unit_held",
    "start_failed",
    "findings_noted",
];
/// The kinds journaled under a fixed project name: the project of such an event is not compared.
const FIXED_PROJECT: [&str; 4] = [
    "gate_result",
    "system_gate_result",
    "review_verdict",
    "inbox_item_answered",
];
const LAST_EVENTS: usize = 20;
const LINE_CHARS: usize = 2000;

/// The line of one event, at most LINE_CHARS long; a step output loses its front, so that its end stays.
fn event_line(e: &Event) -> String {
    let mut data = e.data.clone().unwrap_or_default();
    loop {
        let line = format!("{} {data}", e.kind);
        let over = line.chars().count().saturating_sub(LINE_CHARS);
        let output = data["output"].as_str().unwrap_or_default();
        if over == 0 || e.kind != "gate_step_output" || output.is_empty() {
            return line.chars().take(LINE_CHARS).chain(['\n']).collect();
        }
        // JSON writes a character as at most 6, so this drops at most a few characters more than needed.
        let kept: String = output.chars().skip(over.div_ceil(6)).collect();
        data["output"] = Value::String(kept);
    }
}

/// One line for each of the last events about the unit, in journal order.
fn journal_lines(events: &[Recorded], project: &str, unit: &str) -> String {
    let about = |e: &&Event| {
        let kind = e.kind.as_str();
        let names = |key: &str| {
            let value = e.data.as_ref().and_then(|d| d.get(key));
            value.and_then(Value::as_str) == Some(unit)
        };
        let named = if kind == "inbox_item_answered" {
            names("unit_to_release")
        } else {
            e.unit.as_deref() == Some(unit) || names("unit")
        };
        named && KINDS.contains(&kind) && (e.project == project || FIXED_PROJECT.contains(&kind))
    };
    let back = events.iter().rev().map(Recorded::event);
    let mut lines: Vec<String> = back.filter(about).take(LAST_EVENTS).map(event_line).collect();
    lines.reverse();
    lines.concat()
}

/// The questions of the event that made a question case, and how to answer them (R-006).
fn question_part(events: &[Recorded], case: &Case) -> String {
    if case.kind != CaseKind::Question {
        return String::new();
    }
    let asked = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let questions = asked.and_then(|e| e.data.as_ref()?.get("questions"));
    let questions = questions.unwrap_or(&Value::Null);
    format!("The executor asks: {questions}\nAnswer it with DECISION: answer, then {{\"text\":\"your answer\"}}.\n")
}

/// The tool of the request that made a no-rule case, and what to answer (R-006).
fn no_rule_part(events: &[Recorded], case: &Case) -> String {
    if case.kind != CaseKind::NoRule {
        return String::new();
    }
    let asked = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let tool = asked.and_then(|e| e.data.as_ref()?.get("tool")).unwrap_or(&Value::Null);
    format!(
        "No rule covers the tool {tool}: the request got no.\n\
         This case accepts only DECISION: answer, then {{\"text\":\"the rule you propose: allow or deny, and why\"}}.\n"
    )
}

/// The finding of an edit case, its origin unit and the line limit of a small edit, and what to answer (R-051).
fn edit_part(events: &[Recorded], project: &str, plan: &PlanFile, case: &Case) -> String {
    if case.kind != CaseKind::Edit {
        return String::new();
    }
    let proposal = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let finding = proposal.and_then(|e| e.data.as_ref()).unwrap_or(&Value::Null);
    let origin = finding["origin_unit"].as_str().unwrap_or_default();
    let view = with_fixes(plan, events, project);
    let unit = view.units.iter().find(|u| u.id == origin);
    let title = unit.map_or("", |u| u.title.as_str());
    let settings = settings_from_events(events, project).ok();
    let limit = settings.and_then(|s| s.get("small_edit_lines"));
    let limit = limit.unwrap_or_else(|| u64::from(SmallEditLimits::default().max_lines));
    format!(
        "The finding: {finding}\nOrigin unit {origin}: {title}\nSetting small_edit_lines: {limit}\n\
         This case accepts only DECISION: edit.\n"
    )
}

/// The refusal of a refused counter signal, or the action that is due for the center to carry out (R-090).
fn signal_part(events: &[Recorded], case: &Case) -> String {
    if !matches!(case.kind, CaseKind::CounterRefused | CaseKind::CounterDue) {
        return String::new();
    }
    let signal = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let data = signal.and_then(|e| e.data.as_ref()).unwrap_or(&Value::Null);
    let said = if case.kind == CaseKind::CounterDue {
        format!(
            "Counter {} reached its threshold: count {}, threshold {}.\n\
             Carry out its recorded action: {}\nThen answer with what you did.",
            case.unit,
            data["count"],
            data["threshold"],
            data["action"].as_str().unwrap_or_default()
        )
    } else {
        format!(
            "Counter {} reached its threshold and its action was refused: {}",
            case.unit,
            data["result"].as_str().unwrap_or_default()
        )
    };
    said + "\nThis case accepts only DECISION: answer.\n"
}

/// The file of a safety-net case, the unit it held and what to answer (R-111).
fn safety_net_part(events: &[Recorded], case: &Case) -> String {
    if case.kind != CaseKind::SafetyNet {
        return String::new();
    }
    let held = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let unit = held.and_then(|e| e.unit.as_deref()).unwrap_or_default();
    let file = &case.unit;
    format!(
        "The file {file} has no safety net: unit {unit} is held.\n\
         Answer DECISION: compose with the units that add tests at this file; \
         each test must fail if the file's present behaviour changes.\n\
         The program adds the plan item '{SAFETY_NET} {file}'. Only compose is accepted.\n"
    )
}

/// Said in the cases that cut or compose work, where a check is written.
/// Said where an item changes what users see: the unit that users see carries a change line (R-151).
const CHANGE_LINE: &str = "The item changes what users see, so a change line is due on the unit that users see (field change, with optional change_group).\n";

const OWN_RUNNER: &str = "A check you write runs through the project's own test runner (the test step of its gate); never name a tool the project does not have. A gate step that ends without an exit gives no result, and the reason is in the journal; when only the owner can fix it (a missing tool), an owner item is raised, and the owner is asked only through an owner item.";

/// The runner sentence for a safety net, an uncomposed item and a stuck or failed unit.
fn runner_part(case: &Case) -> String {
    match case.kind {
        CaseKind::SafetyNet | CaseKind::Uncomposed | CaseKind::Stuck | CaseKind::RunFailed => format!("{OWN_RUNNER}\n"),
        _ => String::new(),
    }
}

/// The commit that gave no result twice with no change, and why, in a run-failed case.
fn unchanged_part(events: &[Recorded], project: &str, case: &Case) -> String {
    match unchanged_no_result(events, project, &case.unit).filter(|_| case.kind == CaseKind::RunFailed) {
        Some((commit, reasons)) => format!(
            "Commit {commit} gave no result twice with no change: {}\n",
            reasons.join(", ")
        ),
        None => String::new(),
    }
}

/// The version of a declined-version case, the owner's reason and what to answer (R-081).
fn declined_part(events: &[Recorded], case: &Case) -> String {
    if case.kind != CaseKind::DeclinedVersion {
        return String::new();
    }
    let declined = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let data = declined.and_then(|e| e.data.as_ref()).unwrap_or(&Value::Null);
    format!(
        "Version {}\nThe owner's reason: {}\n\
         The owner said no to this version; decide whether something is to be corrected.\n\
         To correct it, DECISION: compose the units of the correction (a 'Correct version' unit with the version as parent);\n\
         if nothing is to be changed, DECISION: answer, then {{\"text\":\"why nothing is changed\"}}.\n{CHANGE_LINE}",
        data["version"].as_str().unwrap_or_default(),
        data["reason"].as_str().unwrap_or_default()
    )
}

/// The retelling of a changed view, its requirements and the merged units it affects (R-046).
fn view_finished_part(events: &[Recorded], project: &str, plan: &PlanFile, case: &Case) -> String {
    if case.kind != CaseKind::ViewFinished {
        return String::new();
    }
    let impact = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let data = impact.and_then(|e| e.data.as_ref()).unwrap_or(&Value::Null);
    let id = data["id"].as_str().unwrap_or_default();
    let retelling = view_record(events, project, id).map(|r| r.retelling().to_string());
    let numbers = data["requirements"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64);
    let numbers: Vec<String> = numbers.map(|n| format!("R-{n:03}")).collect();
    let mut text = format!("The owner changed a view: {}\n", retelling.unwrap_or_default());
    text += &format!("Requirements of the impact: {}\n", numbers.join(", "));
    text += "Merged units the view affects:\n";
    for unit in data["finished_code"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let title = plan.units.iter().find(|u| u.id == unit).map(|u| u.title.as_str());
        text += &format!("{unit}: {}\n", title.unwrap_or_default());
    }
    text += CHANGE_LINE;
    text + "Decide what of this code is to change: DECISION: compose the units, or DECISION: answer with {\"text\":\"why nothing is changed\"}.\n"
}

/// The confirmed view that touches a unit, and what the center may decide about it (R-046).
fn redirected_part(events: &[Recorded], case: &Case) -> String {
    if case.kind != CaseKind::Redirected {
        return String::new();
    }
    let told = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let data = told.and_then(|e| e.data.as_ref()).unwrap_or(&Value::Null);
    format!(
        "The owner's confirmed view touches this unit: {}\n\
         Decide what this unit builds now: DECISION: rework with a note lets it go on (a unit that has not \
         started starts later with the note); cut, wait or withdraw when the view changes what it builds.\n",
        data["retelling"].as_str().unwrap_or_default()
    )
}

/// The review text of a refused re-baseline and what to decide (R-028).
fn rebaseline_part(events: &[Recorded], case: &Case) -> String {
    if case.kind != CaseKind::RebaselineRefused {
        return String::new();
    }
    let refused = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let data = refused.and_then(|e| e.data.as_ref()).unwrap_or(&Value::Null);
    format!(
        "The review refused to make a new baseline of the requirements:\n{}\n\
         The review text was also told to the project's creation session, which fixes the requirements \
         and is reviewed again; answer by text only, do not edit.\n\
         The creation session fixes the requirements; DECISION: answer, then \
         {{\"text\":\"why nothing is changed\"}}.\n",
        data["review"].as_str().unwrap_or_default()
    )
}

/// The unit and its plan item, why its session start was refused and how often, and what to decide about the unit.
fn start_refused_part(events: &[Recorded], project: &str, plan: &PlanFile, case: &Case) -> String {
    if case.kind != CaseKind::StartRefused {
        return String::new();
    }
    let all = || events.iter().map(Recorded::event);
    let second = all().find(|e| e.seq == case.seq);
    let reason = second
        .and_then(|e| e.data.as_ref()?["reason"].as_str())
        .unwrap_or_default();
    let began = all()
        .filter(|e| e.kind == "core_started")
        .map(|e| e.seq)
        .max()
        .unwrap_or(0);
    let times = all()
        .filter(|e| e.kind == "session_start_rejected" && e.project == project && e.seq > began && e.seq <= case.seq)
        .filter(|e| e.data.as_ref().is_some_and(|d| d["reason"] == reason))
        .filter(|e| e.data.as_ref().and_then(|d| d["unit"].as_str()).or(e.unit.as_deref()) == Some(&case.unit))
        .count();
    let view = with_cuts(plan, events, project);
    let unit = view.units.iter().find(|u| u.id == case.unit);
    let item = unit.and_then(|u| view.items.iter().find(|i| i.id == u.item));
    let mut text = format!(
        "The session start of unit {} was refused {times} times: {reason}\n",
        case.unit
    );
    if let Some(item) = item {
        text += &format!("Plan item {}: {}\n", item.id, item.title);
        text += &format!("Parent requirements: {}\n", item.parent.join(", "));
    }
    text + "Decide about the unit: DECISION: rework with a note (the unit starts again), cut, withdraw, wait, \
        or DECISION: answer with {\"text\":\"why\"}.\n"
}

/// Each file that keeps the checkout of main unclean in a blocked merge, with its likely cause.
fn blocked_part(events: &[Recorded], case: &Case) -> String {
    if case.kind != CaseKind::MergeBlocked {
        return String::new();
    }
    let blocked = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let files = blocked.and_then(|e| e.data.as_ref()?["files"].as_array());
    let mut text = String::new();
    for file in files.into_iter().flatten().filter_map(Value::as_str) {
        let cause = match file.ends_with("requirements.md") {
            true => "a requirements edit that waits for the re-baseline review",
            false => "other: an edit that is not committed",
        };
        text += &format!("The checkout of main is not clean: file {file}, likely cause: {cause}.\n");
    }
    text
}

/// The owner's answer of an answered case, and how to carry an accepted breach (R-048).
fn answered_part(events: &[Recorded], case: &Case) -> String {
    if case.kind != CaseKind::Answered {
        return String::new();
    }
    let answer = events.iter().map(Recorded::event).find(|e| e.seq == case.seq);
    let data = answer.and_then(|e| e.data.as_ref()).unwrap_or(&Value::Null);
    format!(
        "The owner's answer: {data}\n\
         When the option the owner chose keeps a breach of a code rule, answer DECISION: rework and carry \
         accepted [{{rule, files}}] with the rule and the files the owner allowed; \
         without it review demands the rule again.\n\
         An answer can cause only: release of the unit with a note (rework), wait, defer, \
         withdrawal of the item, a setting change; an option that nothing in the program carries out \
         has no effect, and the unit comes back to you unchanged.\n"
    )
}

/// A repeated ask: the owner already answered an earlier ask of this unit with the same options.
fn repeated_ask_part(events: &[Recorded], project: &str, case: &Case) -> String {
    let asks: Vec<&Event> = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "center_decision" && e.project == project && e.unit.as_deref() == Some(&case.unit))
        .filter(|e| e.data.as_ref().is_some_and(|d| d["outcome"] == "ask"))
        .collect();
    let Some((last, earlier)) = asks.split_last() else {
        return String::new();
    };
    let options = |e: &Event| e.data.as_ref().map(|d| d["options"].clone());
    for ask in earlier.iter().filter(|a| options(a) == options(last)) {
        let item = ask.data.as_ref().map(|d| d["item_id"].clone()).unwrap_or_default();
        let answer = events.iter().map(Recorded::event).find(|e| {
            let d = e.data.as_ref().unwrap_or(&Value::Null);
            e.kind == "inbox_item_answered" && d["item_id"] == item && d["unit_to_release"] == case.unit.as_str()
        });
        let Some(answer) = answer else { continue };
        let choice = answer.data.as_ref().map(|d| d["choice"].as_u64()).unwrap_or_default();
        let chosen = choice.and_then(|i| options(ask)?.get(usize::try_from(i).ok()?).cloned());
        return format!(
            "The owner already chose {} on {}; it did not take effect because the unit came back to you \
             unchanged; do not ask again: decide (rework, cut, withdraw) or withdraw the item.\n",
            chosen.unwrap_or(Value::Null),
            item.as_str().unwrap_or_default()
        );
    }
    String::new()
}

/// The dead dependency behind a unit, and what to decide (R-031).
fn dependency_part(events: &[Recorded], project: &str, plan: &PlanFile, case: &Case) -> String {
    if case.kind != CaseKind::DependencyDropped {
        return String::new();
    }
    let view = with_outcomes(&with_cuts(plan, events, project), events, project);
    let state = State::from_events(events);
    let dead = dead_deps(&state, events, project, &view, &case.unit).into_iter();
    let (gone, broken): (Vec<_>, Vec<_>) = dead
        .filter(|(_, seq, _)| *seq == case.seq)
        .partition(|(_, _, fact)| *fact == "dropped or deferred");
    let mut text = String::new();
    if !gone.is_empty() {
        let names: Vec<String> = gone.into_iter().map(|(dep, _, _)| dep).collect();
        text += &format!(
            "Unit {} waits for {}, which is dropped or deferred: it would stay blocked for ever.\n",
            case.unit,
            names.join(", ")
        );
    }
    for (dep, _, fact) in broken {
        text += &format!(
            "Unit {} waits for {dep}: {fact}; it would stay blocked for ever.\n",
            case.unit
        );
    }
    text + "Decide: undepend first, to remove the dead dependency; withdraw or ask.\n\
        A cut keeps the unit's dependencies, so its first part would wait for the dead unit too.\n"
}

/// The fixed conditions that the give-out check refused a unit for, and what to decide (R-035).
fn refused_part(events: &[Recorded], project: &str, case: &Case) -> String {
    if case.kind != CaseKind::GiveOutRefused {
        return String::new();
    }
    let refused = latest_refusal(events, project, &case.unit);
    let named = refused.map(fixed_conditions).unwrap_or_default().into_iter();
    let lines: String = named.map(|(condition, why)| format!("{condition}: {why}\n")).collect();
    format!(
        "Unit {} is not given out, and waiting cannot change this:\n{lines}Decide: cut, withdraw or ask.\n",
        case.unit
    )
}

/// The counter signals of the project since its last call of a center, one line each (R-090).
fn counter_part(events: &[Recorded], project: &str) -> String {
    let mine = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    let last_call = mine().filter(|e| e.kind == "center_called").map(|e| e.seq).max();
    let unseen = mine().filter(|e| e.kind == "counter_reached" && Some(e.seq) > last_call);
    let lines: String = unseen
        .map(|e| {
            let data = e.data.as_ref().unwrap_or(&Value::Null);
            let field = |key: &str| data[key].as_str().map_or_else(|| data[key].to_string(), str::to_string);
            let result = data.get("result").map(|_| format!(", result {}", field("result")));
            format!(
                "counter {}: {} of {}, action {}{}\n",
                field("counter"),
                field("count"),
                field("threshold"),
                field("action"),
                result.unwrap_or_default()
            )
        })
        .collect();
    if lines.is_empty() {
        return lines;
    }
    format!("Counter signals since your last call:\n{lines}")
}

/// One line when the unit's size gate is red, from its latest size excess: the limit is never raised (R-035).
fn size_part(events: &[Recorded], project: &str, case: &Case) -> String {
    let own = events.iter().map(Recorded::event);
    let own = || {
        own.clone()
            .filter(|e| e.project == project && e.unit.as_deref() == Some(case.unit.as_str()))
    };
    let Some(excess) = own().rfind(|e| e.kind == "size_excess") else {
        return String::new();
    };
    let green = |e: &Event| {
        let data = e.data.as_ref().unwrap_or(&Value::Null);
        e.kind == "code_check" && data["step"] == SIZE_STEP && data["exit"] == 0 && e.seq > excess.seq
    };
    if own().any(|e| green(&e)) {
        return String::new();
    }
    let cuts = counter_settings(events, project).map_or(2, |s| s.cuts_before_stuck);
    let data = excess.data.as_ref().unwrap_or(&Value::Null);
    format!(
        "The unit size gate is red: {} added lines against the limit {}. A unit never gets its own raised limit \
(R-035) and the owner cannot raise it: narrow what it builds, cut it (after the owner's answer when it comes \
from {cuts} cuts in a row), or withdraw it. Do not offer the owner to exceed the limit.\n",
        data["lines"], data["limit"]
    )
}

/// The quality settings the center may change and the checks it may mark; empty when there are none (R-144, R-089).
fn quality_part(events: &[Recorded], project: &str) -> String {
    let mut text = String::new();
    // Settings that cannot be told are not offered for a change.
    let all = effective_settings(events, project).unwrap_or_default();
    let quality = all.into_iter().map(|e| e.setting).filter(|s| s.class == Class::Quality);
    let lines: String = quality
        .map(|s| {
            let value = match s.current {
                Declared::Number(number) => number.to_string(),
                Declared::Text(word) => word,
                Declared::Words(words) => words.join(" "),
            };
            let allowed = match s.declaration.domain {
                Domain::Values(list) => list.join(", "),
                Domain::Number => "a number".to_string(),
                Domain::Words => "a list of words".to_string(),
            };
            format!("{}: {value} (allowed: {allowed})\n", s.declaration.name)
        })
        .collect();
    if !lines.is_empty() {
        text += &format!("Quality settings you may change:\n{lines}");
    }
    let own = events.iter().filter(|r| r.event().project == project);
    let own: Vec<Recorded> = own.cloned().collect();
    let checks: BTreeSet<String> = kapel_metrics::check_counts(&own).triggers.into_iter().collect();
    if !checks.is_empty() {
        let ids: Vec<String> = checks.into_iter().collect();
        text += &format!("Checks you may mark as did not help: {}\n", ids.join(", "));
    }
    text
}

/// What a session is told about the programs a check may start with; empty when the list is.
pub fn programs_note(programs: &str) -> String {
    if programs.is_empty() {
        return String::new();
    }
    format!("\nA check or gate command starts with a program of this device; programs on this device: {programs}\n")
}

/// The whole task of a fresh center session about one case.
pub fn case_prompt(
    events: &[Recorded],
    project: &str,
    plan: &PlanFile,
    case: &Case,
    parents: &[ParentText],
    folder: &str,
) -> String {
    let programs = programs_note(&device_programs());
    let mut text = format!("{PREAMBLE}{NO_SHELL}\n{programs}\nCase: {}\n", case.kind.name());
    if let Some(unit) = plan.units.iter().find(|u| u.id == case.unit) {
        text += &format!("Unit {}: {}\nWhat: {}\n", unit.id, unit.title, unit.what);
        text += &format!("Files: {}\nSize: {}\n", unit.files.join(", "), unit.size);
        text += &format!("Check: {}\n", unit.check);
        let state = State::from_events(events);
        for dep in &unit.deps {
            let status = state.status_in(project, dep).map_or("no status", UnitStatus::label);
            text += &format!("Depends on {dep}: {status}\n");
        }
        text += &format!("Cut target: {}\n", plan.settings.cut_target_lines);
        text += &outlinecheck::lines(events, project, &unit.item);
        if let Some(item) = plan.items.iter().find(|i| i.id == unit.item) {
            let view = if item.view { "yes" } else { "no" };
            text += &format!("Plan item {}: {}\nOwner's view: {view}\n", item.id, item.title);
            text += "Other plan items:\n";
            for other in plan.items.iter().filter(|i| i.id != item.id) {
                text += &format!("{}: {}\n", other.id, other.title);
            }
        }
    }
    // A gap or script item is only in the journal, so the item is looked up in the view.
    let view = (case.kind == CaseKind::Uncomposed).then(|| with_cuts(plan, events, project));
    let items = view.iter().flat_map(|v| &v.items);
    for item in items.filter(|i| i.id == case.unit) {
        text += &format!("Plan item {}: {}\n", item.id, item.title);
        text += &format!("Parent requirements: {}\n", item.parent.join(", "));
        text += &format!("Cut target: {}\n", plan.settings.cut_target_lines);
        text += "This item has no units: you must compose its units (DECISION: compose); only ask is also accepted.\n";
        text += CHANGE_LINE;
    }
    for parent in parents {
        text += &format!("Parent {}: {}\n", parent.id, parent.text);
    }
    text += &question_part(events, case);
    text += &no_rule_part(events, case);
    text += &edit_part(events, project, plan, case);
    text += &signal_part(events, case);
    text += &safety_net_part(events, case);
    text += &runner_part(case);
    text += &unchanged_part(events, project, case);
    text += &declined_part(events, case);
    text += &answered_part(events, case);
    text += &repeated_ask_part(events, project, case);
    text += &rebaseline_part(events, case);
    text += &start_refused_part(events, project, plan, case);
    text += &view_finished_part(events, project, plan, case);
    text += &redirected_part(events, case);
    text += &dependency_part(events, project, plan, case);
    text += &refused_part(events, project, case);
    text += &blocked_part(events, case);
    text += &counter_part(events, project);
    text += &size_part(events, project, case);
    text += &quality_part(events, project);
    if let Some(said) = escalation(events, project, case) {
        text += &format!("A sub-center could not decide this case and escalated it:\n{said}\n");
    }
    let journal = journal_lines(events, project, &case.unit);
    text + &format!("Code: {folder}\n\n## What the journal says\n{journal}\n## Answer\n{ANSWER_FORMAT}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::helpwire::record_trigger;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::status::record_move_in;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use crate::viewchange::record_retelling;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::class::{Element, ElementKind};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_model::UnitStatus::{AtGate, Done, InList, InMergeQueue, Merged, Running};
    use kapel_plan::MoveProof;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use serde_json::json;

    const PLAN: &str = "wave=1
settings={cut_target_lines=77}
item=[{id='P-1',title='the item',wave=1,view=true},{id='P-2',title='the other',wave=1}]
unit=[{id='U-1',item='P-1',title='the title',what='the what',files=['a.rs','b.rs'],size=55,check='the check'}]";

    #[test]
    fn the_case_prompt_names_the_programs_of_the_device_unless_there_are_none() -> Result<(), String> {
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(&[], "mine", &plan, &case, &[], "/code");
        let want = format!(
            "A check or gate command starts with a program of this device; programs on this device: {}\n",
            device_programs()
        );
        assert!(text.contains(&want), "{text}");
        assert!(text.contains(NO_SHELL), "{text}");
        assert!(
            text.contains("List files with mcp__kapel__code_map and search with mcp__kapel__code_search"),
            "{text}"
        );
        assert!(!text.contains("Glob"), "{text}");
        assert_eq!(programs_note(""), "");
        Ok(())
    }

    #[test]
    fn a_findings_noted_fact_is_read_for_its_unit_and_project() -> Result<(), Box<dyn std::error::Error>> {
        let mut core = Core::open(&TestDir::new("centerfacts", "noted")?.join("j.jsonl"))?;
        let data = json!({"id": "edit-notes-mine-U-1"});
        for (project, unit) in [("mine", "U-1"), ("mine", "U-2"), ("other", "U-1")] {
            let event = draft_in(project, "findings_noted", Role::Program, Some(unit), data.clone());
            core.record(event)?;
        }
        let got = journal_lines(core.events_after(0), "mine", "U-1");
        assert_eq!(got, "findings_noted {\"id\":\"edit-notes-mine-U-1\"}\n");
        Ok(())
    }

    #[test]
    fn the_preamble_says_a_rework_keeps_the_check_and_a_cut_changes_it() -> Result<(), String> {
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(&[], "mine", &plan, &case, &[], "/code");
        let want = "a rework keeps the unit's check and files, to change them cut the unit, \
because each part carries its own check";
        assert!(text.contains(want), "{text}");
        Ok(())
    }

    #[test]
    fn the_cut_line_says_the_parts_start_from_main_without_the_dropped_commits() -> Result<(), String> {
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(&[], "mine", &plan, &case, &[], "/code");
        assert!(
            text.contains("The dropped unit's commits are not kept; each part starts from the tip of main"),
            "{text}"
        );
        assert!(text.contains("never another unit's branch"), "{text}");
        Ok(())
    }

    #[test]
    fn a_refused_rebaseline_case_shows_the_review_text_and_what_to_decide() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "rebaseline")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"requirements_sha256": "abc", "review": "R-9 is vague"});
        core.record(draft_in("web", "rebaseline_refused", Role::Program, None, data))?;
        let case = Case {
            unit: "rebaseline:abc".to_string(),
            kind: CaseKind::RebaselineRefused,
            seq: core.events_after(0).last().ok_or("no event")?.event().seq,
        };
        let text = rebaseline_part(core.events_after(0), &case);
        for part in [
            "R-9 is vague",
            "The creation session fixes the requirements",
            "DECISION: answer",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        Ok(())
    }

    #[test]
    fn a_start_refused_case_names_the_unit_its_item_the_reason_and_the_options()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "start_refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = PLAN.replace("title='the item'", "title='the item',parent=['R-1','R-2']");
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let part = |id: &str| json!({"title": id, "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let cut = json!({"outcome": "cut", "ids": ["U-1-1", "U-1-2"], "parts": [part("one"), part("two")]});
        core.record(draft_in("web", "center_decision", Role::Center, Some("U-1"), cut))?;
        for _ in 0..2 {
            let data = json!({"reason": "parent texts differ", "unit": "U-1-1"});
            let rejected = draft_in("web", "session_start_rejected", Role::Program, Some("U-1-1"), data);
            core.record(rejected)?;
        }
        let seq = core.events_after(0).last().ok_or("no event")?.event().seq;
        let case = Case {
            unit: "U-1-1".to_string(),
            kind: CaseKind::StartRefused,
            seq,
        };
        let text = start_refused_part(core.events_after(0), "web", &plan, &case);
        for part in [
            "unit U-1-1 was refused 2 times: parent texts differ",
            "Plan item P-1: the item",
            "Parent requirements: R-1, R-2",
            "DECISION: rework with a note",
            "cut, withdraw, wait",
            "DECISION: answer",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        let other = Case {
            kind: CaseKind::Stuck,
            ..case
        };
        assert!(start_refused_part(core.events_after(0), "web", &plan, &other).is_empty());
        Ok(())
    }

    #[test]
    fn a_merge_blocked_by_an_unclean_checkout_names_each_file_and_its_cause() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("centerfacts", "unclean")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: true,
        };
        for to in [InList, Running, AtGate, InMergeQueue] {
            record_move_in(&mut core, "web", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let data = json!({"reason": "not clean", "files": ["docs/requirements.md", "src/a.rs"]});
        core.record(draft_in("web", "merge_blocked", Role::Program, Some("U-1"), data))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let seq = core.events_after(0).last().ok_or("no event")?.event().seq;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::MergeBlocked,
            seq,
        };
        let text = case_prompt(core.events_after(0), "web", &plan, &case, &[], "/code");
        let wait = "file docs/requirements.md, likely cause: a requirements edit that waits for the re-baseline review";
        assert!(text.contains(wait), "{text}");
        assert!(text.contains("file src/a.rs, likely cause: other:"), "{text}");
        let other = Case {
            kind: CaseKind::Stuck,
            ..case.clone()
        };
        assert!(blocked_part(core.events_after(0), &other).is_empty());
        Ok(())
    }

    #[test]
    fn a_refused_rebaseline_case_says_the_creation_session_was_told_too() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "rebaseline_told")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"requirements_sha256": "abc", "review": "R-9 is vague"});
        core.record(draft_in("web", "rebaseline_refused", Role::Program, None, data))?;
        let case = Case {
            unit: "rebaseline:abc".to_string(),
            kind: CaseKind::RebaselineRefused,
            seq: core.events_after(0).last().ok_or("no event")?.event().seq,
        };
        let text = rebaseline_part(core.events_after(0), &case);
        let told = "also told to the project's creation session, which fixes the requirements and is reviewed again";
        assert!(text.contains(told), "{text}");
        assert!(text.contains("answer by text only"), "{text}");
        assert!(!text.contains("or center that changed them"), "{text}");
        Ok(())
    }

    #[test]
    fn a_declined_version_case_offers_compose_of_the_correction_or_answer() {
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::DeclinedVersion,
            seq: 1,
        };
        let text = declined_part(&[], &case);
        assert!(text.contains("DECISION: compose"), "{text}");
        assert!(text.contains("DECISION: answer"), "{text}");
        assert!(!text.contains("accepts only"), "{text}");
        assert!(text.contains(CHANGE_LINE), "{text}");
    }

    #[test]
    fn a_view_finished_case_tells_the_retelling_the_requirements_and_the_merged_units()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "view_finished")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        core.record(draft_in(
            "web",
            "view_change_requested",
            Role::Owner,
            None,
            json!({"id": "view-1", "text": "t"}),
        ))?;
        record_retelling(&mut core, "web", "view-1", "a calmer start", &[46]).map_err(|e| format!("{e:?}"))?;
        let data = json!({"id": "view-1", "requirements": [46], "finished_code": ["U-1"]});
        let seq = core
            .record(draft_in("web", "view_impact", Role::Program, None, data))?
            .event()
            .seq;
        let case = Case {
            unit: "view:view-1".to_string(),
            kind: CaseKind::ViewFinished,
            seq,
        };
        let text = case_prompt(core.events_after(0), "web", &plan, &case, &[], "/code");
        for part in ["a calmer start", "R-046", "U-1: the title"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(text.contains(CHANGE_LINE), "{text}");
        Ok(())
    }

    #[test]
    fn a_redirected_case_tells_the_view_and_what_the_center_may_decide() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "redirected")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let data = json!({"id": "view-1", "retelling": "a calmer start"});
        let seq = core
            .record(draft_in("web", "view_redirected", Role::Program, Some("U-1"), data))?
            .event()
            .seq;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Redirected,
            seq,
        };
        let text = case_prompt(core.events_after(0), "web", &plan, &case, &[], "/code");
        for part in [
            "confirmed view touches this unit: a calmer start",
            "rework",
            "starts later with the note",
            "cut, wait or withdraw",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        let other = Case {
            kind: CaseKind::Stuck,
            ..case
        };
        assert!(!redirected_part(core.events_after(0), &other).contains("confirmed view"));
        Ok(())
    }

    #[test]
    fn the_parts_are_present_in_order() -> Result<(), Box<dyn std::error::Error>> {
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::RolledBack,
            seq: 1,
        };
        let parents = [("R-1", "first"), ("R-2", "second")].map(|(id, text)| ParentText {
            id: id.to_string(),
            text: text.to_string(),
        });
        let text = case_prompt(&[], "mine", &plan, &case, &parents, "/code");
        let mut rest = text.as_str();
        let parts = "You are the center|waits for you|only read and decide|rework:|cut:|wait:|withdraw:|owner's word|duplicate:|\
            ask:|set withdraw_item true|Case: rolled_back|Unit U-1: the title|What: the what|Files: a.rs, b.rs|\
            Size: 55|Check: the check|Cut target: 77|Plan item P-1: the item|Owner's view: yes|Other plan items:\nP-2: the other\n|\
            Parent R-1: first|Parent R-2: second|Code: /code|## Answer";
        for part in parts.split('|') {
            let (_, after) = rest.split_once(part).ok_or(part)?;
            rest = after;
        }
        assert_eq!(rest, format!("\n{ANSWER_FORMAT}"));
        Ok(())
    }

    #[test]
    fn an_uncomposed_case_gives_the_item_its_parents_and_the_order_to_compose() -> Result<(), Box<dyn std::error::Error>>
    {
        let text =
            "wave=1\nsettings={cut_target_lines=77}\nitem=[{id='P-2',title='empty',wave=1,parent=['R-1','R-2']}]";
        let plan = kapel_plan::parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "P-2".to_string(),
            kind: CaseKind::Uncomposed,
            seq: 0,
        };
        let dir = TestDir::new("centerfacts", "uncomposed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"id": "G", "title": "gap", "parent": ["R-3"]});
        core.record(draft_in("mine", "plan_item_added", Role::Center, None, data))?;
        for (id, title, parents) in [("P-2", "empty", "R-1, R-2"), ("G", "gap", "R-3")] {
            let case = Case {
                unit: id.to_string(),
                ..case.clone()
            };
            let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
            let want = format!(
                "Case: uncomposed\nPlan item {id}: {title}\nParent requirements: {parents}\nCut target: 77\n\
                This item has no units: you must compose its units (DECISION: compose)"
            );
            assert!(text.contains(&want), "{text}");
            assert!(text.contains(CHANGE_LINE), "{text}");
        }
        Ok(())
    }

    #[test]
    fn a_question_case_shows_its_questions_and_asks_for_an_answer() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "question")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"session": "1", "questions": [{"question": "which?"}]});
        let asked = core.record(draft_in("mine", "executor_question", Role::Executor, Some("U-1"), data))?;
        let seq = asked.event().seq;
        let answered = json!({"answer": "that"});
        core.record(draft_in(
            "mine",
            "executor_question_answered",
            Role::Program,
            Some("U-1"),
            answered,
        ))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Question,
            seq,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        for part in [
            "Case: question\n",
            "The executor asks: [{\"question\":\"which?\"}]\n",
            "DECISION: answer",
            "\nexecutor_question {",
            "\nexecutor_question_answered {\"answer\":\"that\"}\n",
        ] {
            assert!(text.contains(part), "{part}");
        }
        Ok(())
    }

    #[test]
    fn a_no_rule_case_names_the_tool_and_asks_for_a_rule() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "norule")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"tool": "WebFetch"});
        let asked = core.record(draft_in(
            "mine",
            "permission_no_rule",
            Role::Executor,
            Some("U-1"),
            data,
        ))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::NoRule,
            seq: asked.event().seq,
        };
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        for part in [
            "Case: no_rule\n",
            "No rule covers the tool \"WebFetch\"",
            "DECISION: answer",
            "allow or deny, and why",
        ] {
            assert!(text.contains(part), "{part}");
        }
        Ok(())
    }

    #[test]
    fn a_safety_net_case_names_the_file_and_the_held_unit_and_asks_to_compose() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("centerfacts", "safetynet")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"spot": "src/a.rs"});
        let held = core.record(draft_in("mine", "safety_net_held", Role::Program, Some("U-1"), data))?;
        let case = Case {
            unit: "src/a.rs".to_string(),
            kind: CaseKind::SafetyNet,
            seq: held.event().seq,
        };
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        for part in [
            "Case: safety_net\n",
            "The file src/a.rs",
            "unit U-1 is held",
            "DECISION: compose with the units that add tests at this file",
            "each test must fail if the file's present behaviour changes",
            "The program adds the plan item 'Safety net: src/a.rs'",
            "Only compose is accepted",
        ] {
            assert!(text.contains(part), "{part}");
        }
        Ok(())
    }

    #[test]
    fn a_run_failed_case_names_the_unchanged_no_result_commit_and_its_reasons() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("centerfacts", "unchanged")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let steps = json!([{"step": "mutants", "reason": "did not run"}]);
        let data = json!({"outcome": "no_result", "failed_steps": [], "fingerprint": "c1", "no_result_steps": steps});
        for _ in 0..2 {
            core.record(draft_in(
                "mine",
                "gate_result",
                Role::Program,
                Some("U-1"),
                data.clone(),
            ))?;
        }
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = |kind| Case {
            unit: "U-1".to_string(),
            kind,
            seq: 0,
        };
        let said = "Commit c1 gave no result twice with no change: mutants: did not run";
        let text = case_prompt(
            core.events_after(0),
            "mine",
            &plan,
            &case(CaseKind::RunFailed),
            &[],
            "/code",
        );
        assert!(text.contains(said), "{text}");
        let text = case_prompt(
            core.events_after(0),
            "mine",
            &plan,
            &case(CaseKind::Stuck),
            &[],
            "/code",
        );
        assert!(!text.contains(said));
        Ok(())
    }

    #[test]
    fn each_dependency_of_the_unit_is_a_line_with_its_status() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "deps")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        let path = [InList, Running, AtGate, InMergeQueue, Merged, Done];
        for to in path {
            record_move_in(&mut core, "mine", "U-0", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let plan = kapel_plan::parse_plan(&PLAN.replace(
            "unit=[",
            "unit=[{id='U-2',item='P-1',deps=['U-0','U-9'],title='t',what='w',files=[],size=1,check='c'},",
        ))
        .map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-2".to_string(),
            kind: CaseKind::Stuck,
            seq: 0,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(text.contains("Depends on U-0: done\n"), "{text}");
        assert!(text.contains("Depends on U-9: no status\n"), "{text}");
        Ok(())
    }

    #[test]
    fn the_preamble_lets_ask_name_a_gate_that_cannot_run_for_a_cause_outside_the_code() {
        assert!(PREAMBLE.contains("also ask when a gate cannot run for a cause outside the code"));
    }

    #[test]
    fn the_runner_sentence_is_in_safety_net_compose_and_cut_cases_only() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "runner")?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let kinds = [
            (CaseKind::SafetyNet, true),
            (CaseKind::Uncomposed, true),
            (CaseKind::Stuck, true),
            (CaseKind::RunFailed, true),
            (CaseKind::Answered, false),
        ];
        for (kind, said) in kinds {
            let case = Case {
                unit: "U-1".to_string(),
                kind,
                seq: 0,
            };
            let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
            assert_eq!(text.contains(OWN_RUNNER), said, "{}", kind.name());
        }
        Ok(())
    }

    #[test]
    fn an_answered_case_tells_to_carry_accepted_and_a_stuck_case_does_not() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "answered")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"unit_to_release": "U-1", "text": "keep it"});
        let answer = core.record(draft_in(
            "mine",
            "inbox_item_answered",
            Role::Program,
            Some("U-1"),
            data,
        ))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let mut case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Answered,
            seq: answer.event().seq,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(text.contains("DECISION: rework and carry accepted [{rule, files}]"));
        assert!(text.contains("keep it"));
        case.kind = CaseKind::Stuck;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(!text.contains("accepted [{rule, files}]"));
        Ok(())
    }

    #[test]
    fn a_repeated_ask_with_equal_options_says_do_not_ask_again_and_a_first_ask_does_not()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "repeated")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let ask = |id: &str| json!({"outcome": "ask", "options": ["write a parent", "wait"], "item_id": id});
        core.record(draft_in(
            "mine",
            "center_decision",
            Role::Center,
            Some("U-1"),
            ask("I-1"),
        ))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(!text.contains("do not ask again"));
        let data = json!({"item_id": "I-1", "choice": 0, "unit_to_release": "U-1"});
        core.record(draft_in("w", "inbox_item_answered", Role::Owner, None, data))?;
        core.record(draft_in(
            "mine",
            "center_decision",
            Role::Center,
            Some("U-1"),
            ask("I-2"),
        ))?;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(text.contains("The owner already chose \"write a parent\" on I-1"));
        assert!(text.contains("do not ask again"));
        Ok(())
    }

    #[test]
    fn the_answered_prompt_lists_what_an_answer_can_cause() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "effects")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"unit_to_release": "U-1"});
        let answer = core.record(draft_in(
            "mine",
            "inbox_item_answered",
            Role::Program,
            Some("U-1"),
            data,
        ))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Answered,
            seq: answer.event().seq,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(text.contains("release of the unit with a note (rework), wait, defer"));
        assert!(text.contains("nothing in the program carries out has no effect"));
        Ok(())
    }

    #[test]
    fn the_journal_part_has_the_last_events_of_this_unit_and_project() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "journal")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut note = |project: &str, kind: &str, unit: Option<&str>, data: Value| {
            core.record(draft_in(project, kind, Role::Program, unit, data))
                .map(drop)
        };
        for n in 0..19 {
            note("mine", "merge_failed", Some("U-1"), json!({"n": n}))?;
        }
        note("mine", "merge_failed", Some("U-2"), json!({"unit": "U-2"}))?;
        note("other", "merge_failed", Some("U-1"), json!({}))?;
        note("mine", "note", Some("U-1"), json!({}))?;
        note(
            "kapel",
            "inbox_item_answered",
            Some("U-1"),
            json!({"unit_to_release": "U-2"}),
        )?;
        note("kapel", "inbox_item_answered", None, json!({"unit_to_release": "U-1"}))?;
        for kind in ["gate_result", "system_gate_result", "review_verdict"] {
            note("kapel", kind, Some("U-1"), json!({}))?;
        }
        note("mine", "result_refused", None, json!({"unit": "U-1"}))?;
        // Three bytes for each character, so a cut by bytes would split one or keep too few.
        note("mine", "session_dropped", Some("U-1"), json!("\u{20ac}".repeat(3000)))?;

        let got = journal_lines(core.events_after(0), "mine", "U-1");
        let mut want: Vec<String> = (5..19).map(|n| format!("merge_failed {{\"n\":{n}}}")).collect();
        want.extend(
            [
                r#"inbox_item_answered {"unit_to_release":"U-1"}"#,
                "gate_result {}",
                "system_gate_result {}",
                "review_verdict {}",
                r#"result_refused {"unit":"U-1"}"#,
            ]
            .map(String::from),
        );
        let start = "session_dropped \"";
        want.push(format!("{start}{}", "\u{20ac}".repeat(2000 - start.len())));
        assert_eq!(got.lines().collect::<Vec<_>>(), want);

        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        let section = format!("Code: /code\n\n## What the journal says\n{got}\n## Answer\n");
        assert!(text.contains(&section));
        Ok(())
    }

    #[test]
    fn a_failed_gate_step_shows_its_step_and_the_end_of_its_output() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "stepoutput")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let output = format!("{}the last words", "noise\n".repeat(1000));
        let data = json!({"step": "clippy", "exit": 101, "output": output});
        core.record(draft_in("mine", "gate_step_output", Role::Program, Some("U-1"), data))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        let line = text
            .lines()
            .find(|l| l.starts_with("gate_step_output "))
            .ok_or("no line")?;
        assert!(line.ends_with(r#"the last words","step":"clippy"}"#), "{line}");
        assert!((1900..=LINE_CHARS).contains(&line.chars().count()), "{line}");
        Ok(())
    }

    #[test]
    fn a_failed_start_of_the_unit_shows_its_reason_in_a_stuck_case() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "start-failed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"reason": "no free slot"});
        core.record(draft_in("mine", "start_failed", Role::Program, Some("U-1"), data))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        let (_, journal) = text.split_once("## What the journal says\n").ok_or("no section")?;
        assert!(
            journal.contains("start_failed {\"reason\":\"no free slot\"}\n"),
            "{text}"
        );
        Ok(())
    }

    #[test]
    fn the_hold_of_a_unit_is_among_the_facts() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "held")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"failures": 3});
        core.record(draft_in("mine", "unit_held", Role::Program, Some("U-1"), data))?;
        let got = journal_lines(core.events_after(0), "mine", "U-1");
        assert_eq!(got, "unit_held {\"failures\":3}\n");
        Ok(())
    }

    #[test]
    fn counter_signals_ride_on_the_next_call_of_the_project() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "counters")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let note = |core: &mut Core, project: &str, kind: &str, data: Value| {
            core.record(draft_in(project, kind, Role::Program, None, data))
                .map(drop)
        };
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let reached = json!({"counter": "c1", "count": 3, "threshold": 2, "action": "cut", "result": "done"});
        note(&mut core, "mine", "counter_reached", reached)?;
        note(
            &mut core,
            "other",
            "counter_reached",
            json!({"counter": "c2", "count": 5, "threshold": 5, "action": "x"}),
        )?;
        let heading = "Counter signals since your last call:\n";
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(text.contains(&format!("{heading}counter c1: 3 of 2, action cut, result done\n")));
        assert!(!text.contains("c2"));
        note(&mut core, "mine", "center_called", json!({"case": "stuck"}))?;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(!text.contains("Counter signals") && !text.contains("counter c1"));
        note(
            &mut core,
            "mine",
            "counter_reached",
            json!({"counter": "c3", "count": 1, "threshold": 1, "action": "a"}),
        )?;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(text.contains(&format!("{heading}counter c3: 1 of 1, action a\n")));
        Ok(())
    }

    #[test]
    fn a_red_size_gate_says_the_limit_is_never_raised() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "size")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(!text.contains("The unit size gate is red"), "{text}");
        let data = json!({"lines": 301, "limit": 100, "excess": 201});
        core.record(draft_in("mine", "size_excess", Role::Program, Some("U-1"), data))?;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(text.contains("The unit size gate is red: 301 added lines against the limit 100. A unit never gets"));
        assert!(text.contains("Do not offer the owner to exceed the limit.\n"), "{text}");
        let other = Case {
            unit: "U-2".to_string(),
            ..case
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &other, &[], "/code");
        assert!(!text.contains("The unit size gate is red"), "{text}");
        let mut settings = kapel_metrics::settings::Settings::default();
        crate::settingslog::change_setting(
            &mut core,
            &mut settings,
            "mine",
            "cuts_before_stuck",
            3,
            "owner",
            "w",
            1,
        )?;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(text.contains("from 3 cuts in a row"), "{text}");
        let green = json!({"step": "unit size", "exit": 0, "findings": []});
        core.record(draft_in("mine", "code_check", Role::Program, Some("U-1"), green))?;
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        assert!(!text.contains("The unit size gate is red"), "{text}");
        Ok(())
    }

    #[test]
    fn only_quality_settings_and_triggered_checks_are_listed() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerfacts", "quality")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "mine",
            actor: &Actor::Center,
            author: &author,
        };
        let mut web = system();
        for (name, class) in [("tls", Class::Security), ("log", Class::Quality)] {
            let text = format!(
                "name = '{name}'\ngroup = 'net'\ndomain = {{ values = ['off', 'on'] }}\ndefault = 'off'\nreason = 'r'"
            );
            web.package.elements.push(Element {
                id: name.into(),
                kind: ElementKind::Setting,
                class,
                text,
                ..package().elements.remove(0)
            });
        }
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "mine", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        assert_eq!(quality_part(core.events_after(0), "mine"), "");
        switch_project_system(&mut core, "mine", who(Role::Owner), "web")?;
        for (project, check) in [("mine", "style"), ("mine", "style"), ("other", "leaks")] {
            record_trigger(&mut core, project, check)?;
        }
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let text = case_prompt(core.events_after(0), "mine", &plan, &case, &[], "/code");
        let want = "Quality settings you may change:\nlog: off (allowed: off, on)\n\
            Checks you may mark as did not help: style\nCode: /code\n";
        assert!(text.contains(want), "{text}");
        Ok(())
    }
}
