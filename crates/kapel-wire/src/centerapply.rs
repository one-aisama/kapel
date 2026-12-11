//! The center's decision on a case, or its give-up, written to the journal (R-119, R-091, R-099).

use crate::base::draft_in;
use crate::buildloop::Signal;
use crate::centeranswer::{Accepted, Part, check_cut};
use crate::centercase::{Case, CaseKind};
use crate::centercutapply::{breach_lineage, cuts_in_a_row};
use crate::inbox::waiting_from_events;
use crate::owneritems::{OwnerItem, OwnerItemError, record_owner_item};
use crate::plan::record_plan_change;
use crate::status::record_move_in;
use crate::unitcounter::{counter_settings, unit_counter};
use kapel_core::core::{Core, CoreError};
use kapel_core::failures::stuck_analysis;
use kapel_gate::counter::CounterAction;
use kapel_journal::{Recorded, State};
use kapel_merge::version::Version;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use kapel_project::projectfolders::project_folders;
use kapel_reqs::remark::Parent;
use serde_json::{Value, json};
use std::fmt;
use std::path::PathBuf;

/// What an executor is told when the center gave up on its question (R-006).
pub(crate) const NO_ANSWER: &str = "the center gave no answer; decide within your unit or end the turn";

/// Why a decision of the center was not applied.
#[derive(Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The rules do not allow the decision and nothing was recorded.
    Refused(String),
    /// A journal or move error.
    Failed(String),
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(why) | Self::Failed(why) => f.write_str(why),
        }
    }
}

impl From<CoreError> for ApplyError {
    fn from(e: CoreError) -> Self {
        Self::Failed(e.to_string())
    }
}

/// The note of the unit's latest decision of the center, if that decision is a rework (R-043, R-091).
pub fn rework_note(events: &[Recorded], project: &str, unit: &str) -> Option<String> {
    let mut latest = events.iter().rev().map(Recorded::event);
    let decision =
        latest.find(|e| e.kind == "center_decision" && e.project == project && e.unit.as_deref() == Some(unit))?;
    let data = decision.data.as_ref().filter(|data| data["outcome"] == "rework")?;
    data["note"].as_str().map(str::to_string)
}

/// The breaches the owner accepted for the unit and for every unit it was cut or composed from: rule, files, word.
pub(crate) fn accepted_breaches(events: &[Recorded], project: &str, unit: &str) -> Vec<(String, Vec<String>, u64)> {
    let lineage = breach_lineage(events, project, unit);
    let kept = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "breach_accepted" && e.project == project);
    let mine = kept.filter(|e| e.unit.as_deref().is_some_and(|u| lineage.contains(&u)));
    let read = |d: &Value| {
        Some((
            d["rule"].as_str()?.to_string(),
            serde_json::from_value(d["files"].clone()).ok()?,
            d["word"].as_u64()?,
        ))
    };
    mine.filter_map(|e| read(e.data.as_ref()?)).collect()
}

/// Whether the note says the owner is asked or the owner's answer is pending.
pub(crate) fn claims_owner_asked(note: &str) -> bool {
    let note = note.to_lowercase();
    let words = [
        "asked",
        "pending",
        "awaiting",
        "waiting for the owner",
        "has not arrived",
        "not arrived",
    ];
    note.contains("owner") && words.iter().any(|w| note.contains(w))
}

/// Whether an owner item for the unit was raised after the case opened or is still open.
fn owner_item_raised(events: &[Recorded], project: &str, case: &Case) -> bool {
    let unit = Some(case.unit.as_str());
    let since = events.iter().filter(|r| r.event().seq > case.seq).map(Recorded::event);
    let added = since
        .into_iter()
        .any(|e| e.kind == "inbox_item_added" && e.project == project && e.unit.as_deref() == unit);
    added
        || waiting_from_events(events)
            .iter()
            .any(|i| i.project == project && i.waits_unit.as_deref() == unit)
}

/// The commit of the unit's last two gate results when both gave no result on it, with the reasons.
pub fn unchanged_no_result(events: &[Recorded], project: &str, unit: &str) -> Option<(String, Vec<String>)> {
    let results = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "gate_result" && e.project == project && e.unit.as_deref() == Some(unit));
    let mut last = results.rev().filter_map(|e| e.data.as_ref()).take(2);
    let (second, first) = (last.next()?, last.next()?);
    let commit = first["fingerprint"].as_str().filter(|c| second["fingerprint"] == *c)?;
    let mut reasons = Vec::new();
    for data in [first, second] {
        if data["outcome"] != "no_result" {
            return None;
        }
        let steps = data["failed_steps"].as_array().into_iter().flatten();
        let mut lines: Vec<String> = steps.filter_map(|s| s.as_str().map(str::to_string)).collect();
        for s in data["no_result_steps"].as_array().into_iter().flatten() {
            lines.push(format!("{}: {}", s["step"].as_str()?, s["reason"].as_str()?));
        }
        for line in lines {
            if !reasons.contains(&line) {
                reasons.push(line);
            }
        }
    }
    Some((commit.to_string(), reasons))
}

/// Records the center's rework of the case's unit and carries it out, in one batch (R-043, R-048).
pub fn apply_rework(
    core: &mut Core,
    project: &str,
    session: &str,
    case: &Case,
    note: &str,
    accepted: &[Accepted],
) -> Result<Vec<Signal>, ApplyError> {
    if !accepted.is_empty() && case.kind != CaseKind::Answered {
        let reason = "only a rework on an answered case may carry accepted breaches";
        return Err(ApplyError::Refused(reason.to_string()));
    }
    if case.kind != CaseKind::Answered
        && claims_owner_asked(note)
        && !owner_item_raised(core.events_after(0), project, case)
    {
        let reason = "the note says the owner is asked, but no owner item was raised; \
                      raise one with DECISION: ask, or leave the owner out of the note";
        return Err(ApplyError::Refused(reason.to_string()));
    }
    if case.kind == CaseKind::RunFailed
        && let Some((commit, reasons)) = unchanged_no_result(core.events_after(0), project, &case.unit)
    {
        let reason = format!(
            "commit {commit} gave no result twice with no change: {}; a rework without a code change \
             cannot help; cut, wait, withdraw, or ask when the cause is outside the code",
            reasons.join(", ")
        );
        return Err(ApplyError::Refused(reason));
    }
    core.batch(|core| {
        let unit = case.unit.as_str();
        let events = core.events_after(0);
        let failed = |e| ApplyError::Failed(format!("{e:?}"));
        let limits = counter_settings(events, project).map_err(failed)?;
        let found = unit_counter(events, project, unit).map_err(failed)?;
        let due = match found.action {
            CounterAction::Continue => None,
            // The counter starts afresh when a cut falls due, so the failures are the threshold.
            CounterAction::CutFiner => Some(("due for a finer cut", limits.threshold)),
            CounterAction::Stuck { .. } => Some(("stuck", found.counter.failures)),
        };
        if let Some((state, failures)) = due {
            let (threshold, limit) = (limits.threshold, limits.cuts_before_stuck);
            let cuts = cuts_in_a_row(events, project, unit);
            let reason = format!(
                "unit {unit} is {state}: {failures} failures (threshold {threshold}), \
                 {cuts} cuts in a row (limit {limit}): cut it finer, withdraw it or ask; \
                 a rework keeps the unit's check and files, to change them cut the unit, \
                 because each part carries its own check"
            );
            return Err(ApplyError::Refused(reason));
        }
        let status = State::from_events(events).status_in(project, unit);
        let data = json!({"outcome": "rework", "note": note});
        record_decision(core, project, session, case, data)?;
        for one in accepted {
            let data = json!({"rule": one.rule, "files": one.files, "word": case.seq});
            core.record(draft_in(project, "breach_accepted", Role::Center, Some(unit), data))?;
        }
        let (to, run_again) = match status {
            Some(UnitStatus::Stuck | UnitStatus::RolledBack) => (Some(UnitStatus::InList), false),
            Some(UnitStatus::AtGate | UnitStatus::InMergeQueue | UnitStatus::WaitsAnswer) => {
                (Some(UnitStatus::Running), true)
            }
            Some(UnitStatus::Running) => (None, true),
            // A redirected or start-refused unit that has not started has no run to stop: the note reaches it at give-out.
            None | Some(UnitStatus::InList | UnitStatus::WaitsSlot)
                if matches!(case.kind, CaseKind::Redirected | CaseKind::StartRefused) =>
            {
                (None, false)
            }
            _ => {
                let reason = format!("unit {unit} cannot be reworked from the status {status:?}");
                return Err(ApplyError::Refused(reason));
            }
        };
        if let Some(to) = to {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            let moved = record_move_in(core, project, unit, to, Role::Program, &proof);
            moved.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        }
        let signal = || Signal::Rework { unit: unit.to_string() };
        Ok(run_again.then(signal).into_iter().collect())
    })
}

/// Records the center's answer to the question of `case`, with the decision, in one batch (R-006).
pub(crate) fn apply_answer(
    core: &mut Core,
    project: &str,
    session: &str,
    case: &Case,
    answer: &str,
) -> Result<(), ApplyError> {
    core.batch(|core| {
        record_answered(core, project, case, answer)?;
        record_decision(core, project, session, case, json!({"outcome": "answer"}))
    })
}

/// Records the center's answer with its text as the decision that closes `case`:
/// a refused or due counter signal, or a declined version (R-090, R-081).
pub(crate) fn apply_text_answer(
    core: &mut Core,
    project: &str,
    session: &str,
    case: &Case,
    text: &str,
) -> Result<(), ApplyError> {
    record_decision(core, project, session, case, json!({"outcome": "answer", "text": text}))
}

/// The project's primary folder on this device, where a relative check word is looked up; None without one.
pub(crate) fn check_folder(core: &Core, project: &str) -> Option<PathBuf> {
    let primary = project_folders(project, core.events_after(0))?.primary;
    (primary.device == "local").then(|| PathBuf::from(primary.folder))
}

/// Records the plan item that corrects the declined version of `case` and its composed units, in one batch (R-081).
pub(crate) fn apply_correction(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    units: &[Part],
) -> Result<(), ApplyError> {
    check_cut(units, plan.settings.cut_target_lines).map_err(ApplyError::Refused)?;
    let folder = check_folder(core, project);
    for (n, unit) in units.iter().enumerate() {
        crate::checkcmd::startable_in(&unit.check, folder.as_deref())
            .map_err(|why| ApplyError::Refused(format!("part {n}: {why}")))?;
    }
    let number = case.unit.strip_prefix("version:").unwrap_or(&case.unit);
    let version: Version = number.parse().map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
    core.batch(|core| {
        let (base, title) = (format!("fix-{number}"), format!("Correct version {number}"));
        let new = OwnerItem {
            base: &base,
            title: &title,
            view: true,
            parent: Parent::Version(version),
            remarks: &[],
        };
        let added = record_owner_item(core, plan, project, new, Role::Center);
        let item = added.map_err(|e| match e {
            OwnerItemError::Core(e) => ApplyError::from(e),
            other => ApplyError::Refused(format!("the correction item is refused: {other:?}")),
        })?;
        let data = json!({"outcome": "compose", "item": item.id});
        record_composed(core, project, session, plan, case, &item.id, units, data)
    })
}

/// Gives the composed units of `item` free ids and records them in the decision `data` and as plan changes.
#[allow(clippy::too_many_arguments, reason = "the parts of one composition")]
pub(crate) fn record_composed(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    item: &str,
    units: &[Part],
    mut data: Value,
) -> Result<(), ApplyError> {
    let state = State::from_events(core.events_after(0));
    let free = |id: &String| !plan.units.iter().any(|u| u.id == *id) && state.status_in(project, id).is_none();
    let numbered = (1..).map(|n: u32| format!("{item}-{n}"));
    let ids: Vec<String> = numbered.filter(free).take(units.len()).collect();
    data["ids"] = json!(ids);
    data["parts"] = json!(units);
    record_decision(core, project, session, case, data)?;
    let parent = [item.to_string()];
    let why = format!("compose the units of item {item}");
    for id in &ids {
        let changed = record_plan_change(core, project, "added", id, &parent, Role::Center, &why, &parent);
        changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
    }
    Ok(())
}

/// Records the answer for the session that asked the question of `case`.
fn record_answered(core: &mut Core, project: &str, case: &Case, answer: &str) -> Result<(), CoreError> {
    let mut events = core.events_after(0).iter().map(Recorded::event);
    let asked = events.find(|e| e.seq == case.seq);
    let number = asked.and_then(|e| e.data.as_ref()?.get("session")).cloned();
    let data = json!({"session": number, "answer": answer});
    let kind = "executor_question_answered";
    let mut event = draft_in(project, kind, Role::Program, Some(&case.unit), data);
    event.cause = Some(case.seq);
    core.record(event).map(|_| ())
}

/// Records the decision on `case`; a stuck unit also gets the analysis, in the same batch (R-119).
pub(crate) fn record_decision(
    core: &mut Core,
    project: &str,
    session: &str,
    case: &Case,
    mut data: Value,
) -> Result<(), ApplyError> {
    let Some(fields) = data.as_object_mut() else {
        return Err(ApplyError::Refused("the decision data is not an object".to_string()));
    };
    fields.insert("case".to_string(), json!(case.kind.name()));
    let mut texts = ["note", "reason", "question"].iter().filter_map(|key| fields.get(*key));
    let text = texts.find_map(Value::as_str).unwrap_or_default().to_string();
    let stuck = State::from_events(core.events_after(0)).status_in(project, &case.unit) == Some(UnitStatus::Stuck);
    let mut decision = draft_in(project, "center_decision", Role::Center, Some(&case.unit), data);
    decision.who.session = Some(session.to_string());
    decision.cause = Some(case.seq);
    let written = core.batch(|core| {
        core.record(decision)?;
        if stuck {
            core.record(stuck_analysis(project, &case.unit, &text, Some(case.seq)))?;
        }
        Ok::<_, CoreError>(())
    });
    written.map_err(|e| ApplyError::Failed(e.to_string()))
}

/// Records that the center gave up on `case`; the case is then no longer open.
pub fn give_up(core: &mut Core, project: &str, session: &str, case: &Case, reason: &str) -> Result<(), CoreError> {
    let data = json!({"reason": reason});
    let mut event = draft_in(project, "center_gave_up", Role::Program, Some(&case.unit), data);
    event.who.session = Some(session.to_string());
    event.cause = Some(case.seq);
    core.batch(|core| {
        core.record(event)?;
        if case.kind == CaseKind::Question {
            record_answered(core, project, case, NO_ANSWER)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::open_cases;
    use crate::centerplan::with_cuts;
    use crate::centerreply::{Reply, handle_answer};
    use crate::settingslog::change_setting;
    use crate::status;
    use crate::testdir::TestDir;
    use crate::versions::publish_version;
    use UnitStatus::{AtGate, InList, InMergeQueue, Merged, RolledBack, Running, Stuck, WaitsAnswer, WaitsSlot};
    use kapel_journal::Event;
    use kapel_metrics::settings::Settings;
    use kapel_plan::parse_plan;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    fn moves(core: &mut Core, path: &[UnitStatus]) -> R {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in path {
            record_move_in(core, "web", "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        Ok(())
    }

    /// A journal where U-1 went along `path`, with the one open case that this made.
    fn with_case(name: &str, path: &[UnitStatus]) -> R<(TestDir, Core, Case)> {
        let dir = TestDir::new("centerapply", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        moves(&mut core, path)?;
        let mut open = open_cases(
            core.events_after(0),
            "web",
            &parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
        );
        let case = open.pop().ok_or("no open case")?;
        Ok((dir, core, case))
    }

    /// The events after the first `before`, after a check that no case stays open.
    fn added(core: &Core, before: usize) -> R<Vec<Event>> {
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        let new = core.events_after(0).iter().skip(before);
        Ok(new.map(Recorded::event).cloned().collect())
    }

    /// What the tests compare of an event: kind, project, role, session, unit, cause, data.
    type Seen<'a> = (&'a str, &'a str, Role, Opt<'a>, Opt<'a>, Option<u64>, Option<Value>);
    type Opt<'a> = Option<&'a str>;

    fn seen(e: &Event) -> Seen<'_> {
        let (session, unit) = (e.who.session.as_deref(), e.unit.as_deref());
        (&e.kind, &e.project, e.who.role, session, unit, e.cause, e.data.clone())
    }

    #[test]
    fn a_decision_is_recorded_and_a_stuck_unit_gets_the_analysis() -> R {
        // The moves after the case was made, the decision and, for a stuck unit, the analysis text.
        let rows: [(&[UnitStatus], _, _); 4] = [
            (&[], json!({"note": "n", "reason": "r"}), Some("n")),
            (&[], json!({"note": 1, "reason": "r", "question": "q"}), Some("r")),
            (&[], json!({"question": "q"}), Some("q")),
            (&[InList, Running], json!({"note": "n"}), None),
        ];
        for (row, (then, data, analysis)) in rows.into_iter().enumerate() {
            let (_dir, mut core, case) = with_case(&row.to_string(), &[InList, Running, Stuck])?;
            moves(&mut core, then)?;
            let before = core.events_after(0).len();
            record_decision(&mut core, "web", "s-1", &case, data.clone()).map_err(|e| format!("{e:?}"))?;
            let events = added(&core, before)?;
            let (unit, cause) = (Some("U-1"), Some(case.seq));
            let mut full = data;
            full["case"] = json!("stuck");
            let decision = (
                "center_decision",
                "web",
                Role::Center,
                Some("s-1"),
                unit,
                cause,
                Some(full),
            );
            let mut want = vec![decision];
            if let Some(text) = analysis {
                let text = Some(json!({"analysis": text}));
                want.push(("stuck_analysis", "web", Role::Center, None, unit, cause, text));
            }
            assert_eq!(events.iter().map(seen).collect::<Vec<_>>(), want, "row {row}");
        }
        Ok(())
    }

    #[test]
    fn a_decision_reads_the_status_of_its_own_project() -> R {
        let (_dir, mut core, case) = with_case("two-projects", &[InList, Running, Stuck])?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let first = status::status_event_in("app", "U-1", None, InList, Role::Program, &proof);
        core.record(first.map_err(|e| format!("{e:?}"))?)?;
        let before = core.events_after(0).len();
        record_decision(&mut core, "web", "s-1", &case, json!({"note": "n"})).map_err(|e| format!("{e:?}"))?;
        let kinds: Vec<_> = core
            .events_after(0)
            .iter()
            .skip(before)
            .map(|e| e.event().kind.as_str())
            .collect();
        assert_eq!(kinds, ["center_decision", "stuck_analysis"]);
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("app", "U-1"), Some(InList));
        assert_eq!(state.status_in("web", "U-1"), Some(Stuck));
        Ok(())
    }

    #[test]
    fn a_give_up_is_recorded_and_closes_the_case() -> R {
        let (_dir, mut core, case) = with_case("gave-up", &[InList, Running, Stuck])?;
        let before = core.events_after(0).len();
        give_up(&mut core, "web", "s-1", &case, "no answer")?;
        let events = added(&core, before)?;
        let data = Some(json!({"reason": "no answer"}));
        let (unit, cause) = (Some("U-1"), Some(case.seq));
        let want = ("center_gave_up", "web", Role::Program, Some("s-1"), unit, cause, data);
        assert_eq!(events.iter().map(seen).collect::<Vec<_>>(), [want]);
        Ok(())
    }

    #[test]
    fn the_rework_note_is_that_of_the_latest_decision_of_the_unit() -> R {
        let dir = TestDir::new("centerapply", "note")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(rework_note(core.events_after(0), "web", "U-1"), None);
        let rows = [
            ("web", "U-1", "rework", "first", Some("first")),
            ("web", "U-1", "rework", "second", Some("second")),
            ("app", "U-1", "rework", "other project", Some("second")),
            ("web", "U-2", "cut", "other unit", Some("second")),
            ("web", "U-1", "cut", "cut finer", None),
        ];
        for (project, unit, outcome, note, want) in rows {
            let data = json!({"outcome": outcome, "note": note});
            core.record(draft_in(project, "center_decision", Role::Center, Some(unit), data))?;
            let got = rework_note(core.events_after(0), "web", "U-1");
            assert_eq!(got.as_deref(), want, "after {note}");
        }
        Ok(())
    }

    /// The moves from Stuck to the source status; the status after and a signal, or None for a refusal.
    type ReworkRow<'a> = (&'a [UnitStatus], Option<(UnitStatus, bool)>);

    #[test]
    fn an_accepted_breach_is_recorded_with_the_word_and_found_for_a_part_of_a_cut() -> R {
        let (_dir, mut core, mut case) = with_case("accepted", &[InList, Running, Stuck])?;
        moves(&mut core, &[InList, Running])?;
        let word = core
            .record(draft_in("web", "inbox_item_answered", Role::Owner, None, json!({})))?
            .event()
            .seq;
        (case.kind, case.seq) = (CaseKind::Answered, word);
        let one = Accepted {
            rule: "no-unwrap".to_string(),
            files: vec!["a.rs".to_string(), "b.rs".to_string()],
        };
        let wrong = Case {
            kind: CaseKind::Stuck,
            ..case.clone()
        };
        let before = core.events_after(0).len();
        let refused = apply_rework(&mut core, "web", "s-1", &wrong, "n", std::slice::from_ref(&one));
        assert!(matches!(refused, Err(ApplyError::Refused(_))));
        assert_eq!(core.events_after(0).len(), before);
        apply_rework(&mut core, "web", "s-1", &case, "n", std::slice::from_ref(&one)).map_err(|e| format!("{e:?}"))?;
        let want = ("no-unwrap".to_string(), one.files.clone(), word);
        assert_eq!(
            accepted_breaches(core.events_after(0), "web", "U-1"),
            std::slice::from_ref(&want)
        );
        let cut = json!({"outcome": "cut", "ids": ["U-1-1"]});
        core.record(draft_in("web", "center_decision", Role::Center, Some("U-1"), cut))?;
        assert_eq!(accepted_breaches(core.events_after(0), "web", "U-1-1"), [want]);
        assert_eq!(accepted_breaches(core.events_after(0), "web", "U-2"), []);
        Ok(())
    }

    #[test]
    fn units_composed_from_a_case_inherit_the_accepted_breaches() -> R {
        let (_dir, mut core, _case) = with_case("composed", &[InList, Running, Stuck])?;
        let data = json!({"rule": "no-unwrap", "files": ["a.rs"], "word": 7});
        core.record(draft_in("web", "breach_accepted", Role::Center, Some("U-1"), data))?;
        let compose = json!({"outcome": "compose", "ids": ["P-1-1"]});
        core.record(draft_in("web", "center_decision", Role::Center, Some("U-1"), compose))?;
        let cut = json!({"outcome": "cut", "ids": ["P-1-1-1"]});
        core.record(draft_in("web", "center_decision", Role::Center, Some("P-1-1"), cut))?;
        let want = [("no-unwrap".to_string(), vec!["a.rs".to_string()], 7)];
        let events = core.events_after(0);
        assert_eq!(accepted_breaches(events, "web", "P-1-1"), want);
        assert_eq!(accepted_breaches(events, "web", "P-1-1-1"), want);
        assert_eq!(accepted_breaches(events, "web", "U-2"), []);
        assert_eq!(cuts_in_a_row(events, "web", "P-1-1"), 0);
        Ok(())
    }

    #[test]
    fn a_rework_acts_by_the_status_of_the_unit() -> R {
        let rows: [ReworkRow; 8] = [
            (&[], Some((InList, false))),
            (
                &[InList, Running, AtGate, InMergeQueue, Merged, RolledBack],
                Some((InList, false)),
            ),
            (&[InList, Running, AtGate], Some((Running, true))),
            (&[InList, Running, AtGate, InMergeQueue], Some((Running, true))),
            (&[InList, Running, WaitsAnswer], Some((Running, true))),
            (&[InList, Running], Some((Running, true))),
            (&[InList], None),
            (&[InList, Running, AtGate, InMergeQueue, Merged], None),
        ];
        for (row, (path, want)) in rows.into_iter().enumerate() {
            let (_dir, mut core, case) = with_case(&format!("rework-{row}"), &[InList, Running, Stuck])?;
            moves(&mut core, path)?;
            let before = core.events_after(0).len();
            let applied = apply_rework(&mut core, "web", "s-1", &case, "n", &[]);
            let new = core.events_after(0).iter().skip(before).map(Recorded::event);
            let new: Vec<_> = new.collect();
            let Some((status, signal)) = want else {
                assert!(matches!(applied, Err(ApplyError::Refused(_))), "row {row}");
                assert!(new.is_empty(), "row {row}");
                continue;
            };
            let rework = Signal::Rework {
                unit: "U-1".to_string(),
            };
            let signals = if signal { vec![rework] } else { vec![] };
            assert_eq!(applied, Ok(signals), "row {row}");
            let data = json!({"outcome": "rework", "note": "n", "case": "stuck"});
            assert_eq!(new.first().and_then(|e| e.data.clone()), Some(data), "row {row}");
            let state = State::from_events(core.events_after(0));
            assert_eq!(state.status_in("web", "U-1"), Some(status), "row {row}");
        }
        Ok(())
    }

    #[test]
    fn a_rework_on_a_redirected_case_of_a_unit_not_started_only_records_the_note() -> R {
        for (row, path) in [&[InList][..], &[InList, WaitsSlot], &[]].into_iter().enumerate() {
            let dir = TestDir::new("centerapply", &format!("redirected-{row}"))?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            moves(&mut core, path)?;
            core.record(draft_in(
                "web",
                "view_redirected",
                Role::Program,
                Some("U-1"),
                json!({"id": "v"}),
            ))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let case = open_cases(core.events_after(0), "web", &plan)
                .pop()
                .ok_or("no open case")?;
            assert_eq!(case.kind, CaseKind::Redirected, "row {row}");
            let before = State::from_events(core.events_after(0)).status_in("web", "U-1");
            let applied = apply_rework(&mut core, "web", "s-1", &case, "new view", &[]);
            assert_eq!(applied, Ok(vec![]), "row {row}");
            let data = Some(json!({"outcome": "rework", "note": "new view", "case": "redirected"}));
            let last = core.events_after(0).last().map(Recorded::event);
            assert_eq!(last.and_then(|e| e.data.clone()), data, "row {row}");
            assert_eq!(State::from_events(core.events_after(0)).status_in("web", "U-1"), before);
            assert_eq!(open_cases(core.events_after(0), "web", &plan), [], "row {row}");
            assert_eq!(
                rework_note(core.events_after(0), "web", "U-1").as_deref(),
                Some("new view")
            );
        }
        Ok(())
    }

    #[test]
    fn a_rework_that_says_the_owner_is_asked_needs_an_owner_item() -> R {
        let live = [
            "The owner has been asked whether to accept this unit on the hand-check or keep it blocked, and that answer is pending.",
            "The owner's answer to the pending question about the unit has not arrived.",
        ];
        for (row, note) in live.into_iter().enumerate() {
            assert!(claims_owner_asked(note), "row {row}");
            let (_dir, mut core, case) = with_case(&format!("asked-{row}"), &[InList, Running, Stuck])?;
            let before = core.events_after(0).len();
            let refused = apply_rework(&mut core, "web", "s-1", &case, note, &[]);
            let why = "the note says the owner is asked, but no owner item was raised; \
                       raise one with DECISION: ask, or leave the owner out of the note";
            assert_eq!(refused, Err(ApplyError::Refused(why.to_string())), "row {row}");
            assert_eq!(core.events_after(0).len(), before, "row {row}");
            let item = draft_in(
                "web",
                "inbox_item_added",
                Role::Program,
                Some("U-1"),
                json!({"id": "i-1"}),
            );
            core.record(item)?;
            let applied = apply_rework(&mut core, "web", "s-1", &case, note, &[]);
            assert!(applied.is_ok(), "row {row}: {applied:?}");
        }
        assert!(!claims_owner_asked("The power supply was asked for."));
        let (_dir, mut core, case) = with_case("plain", &[InList, Running, Stuck])?;
        let applied = apply_rework(&mut core, "web", "s-1", &case, "Fix the test and run again.", &[]);
        assert!(applied.is_ok());
        Ok(())
    }

    #[test]
    fn an_answered_case_may_speak_of_the_owner_but_a_run_failed_case_may_not() -> R {
        let note = "The owner's values are still pending.";
        let (_dir, mut core, mut case) = with_case("answered-note", &[InList, Running, Stuck])?;
        case.kind = CaseKind::RunFailed;
        let refused = apply_rework(&mut core, "web", "s-1", &case, note, &[]);
        assert!(matches!(refused, Err(ApplyError::Refused(_))), "{refused:?}");
        case.kind = CaseKind::Answered;
        let applied = apply_rework(&mut core, "web", "s-1", &case, note, &[]);
        assert!(applied.is_ok(), "{applied:?}");
        Ok(())
    }

    #[test]
    fn the_counter_with_the_journaled_threshold_refuses_a_rework() -> R {
        let (_dir, mut core, case) = with_case("limit", &[InList, Running, Stuck])?;
        moves(&mut core, &[InList, Running])?;
        for _ in 0..2 {
            let red = json!({"outcome": "red", "failed_steps": ["test"]});
            core.record(draft_in("web", "run_finished", Role::Program, Some("U-1"), json!({})))?;
            core.record(draft_in("web", "gate_result", Role::Program, Some("U-1"), red))?;
        }
        // Two failures are below the default threshold, however many reworks came before.
        for _ in 0..4 {
            apply_rework(&mut core, "web", "s-1", &case, "n", &[]).map_err(|e| format!("{e:?}"))?;
        }
        let mut settings = Settings::default();
        change_setting(
            &mut core,
            &mut settings,
            "web",
            "stuck_red_attempts",
            2,
            "owner",
            "w",
            1,
        )?;
        let before = core.events_after(0).len();
        let refused = apply_rework(&mut core, "web", "s-1", &case, "n", &[]);
        let numbers = "2 failures (threshold 2), 0 cuts in a row (limit 2)";
        assert!(matches!(&refused, Err(ApplyError::Refused(reason)) if reason.contains(numbers)));
        let way = "to change them cut the unit, because each part carries its own check";
        assert!(matches!(refused, Err(ApplyError::Refused(reason)) if reason.contains(way)));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn the_answer_to_a_refused_counter_closes_its_case_and_other_decisions_are_refused() -> R {
        let dir = TestDir::new("centerapply", "counter")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"counter": "c1", "result": "refused: no rule"});
        core.record(draft_in("web", "counter_reached", Role::Program, None, data))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        assert_eq!(case.kind, CaseKind::CounterRefused);
        let rework = "DECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, rework);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("accepts only answer")));
        let answer = "DECISION: answer\n{\"text\": \"keep it\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, answer);
        assert_eq!(got, Reply::Done(Vec::new()));
        let events = core.events_after(0).iter().map(Recorded::event);
        let decision = events
            .rev()
            .find(|e| e.kind == "center_decision")
            .ok_or("no decision")?;
        let want = json!({"outcome": "answer", "text": "keep it", "case": "counter_refused"});
        assert_eq!((decision.unit.as_deref(), decision.cause), (Some("c1"), Some(case.seq)));
        assert_eq!(decision.data, Some(want));
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_due_counter_is_a_case_with_its_action_until_the_center_answers() -> R {
        let dir = TestDir::new("centerapply", "due")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"counter": "c1", "count": 3, "threshold": 2, "action": "cut finer", "result": "due"});
        core.record(draft_in("web", "counter_reached", Role::Program, None, data))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        assert_eq!(case.kind, CaseKind::CounterDue);
        let text = crate::centerfacts::case_prompt(core.events_after(0), "web", &plan, &case, &[], "/code");
        let said =
            "Counter c1 reached its threshold: count 3, threshold 2.\nCarry out its recorded action: cut finer\n";
        assert!(text.contains(said), "{text}");
        let rework = "DECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, rework);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("a counter_due case accepts only answer")));
        let answer = "DECISION: answer\n{\"text\": \"cut it\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, answer);
        assert_eq!(got, Reply::Done(Vec::new()));
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_declined_version_is_corrected_by_a_composed_item() -> R {
        let dir = TestDir::new("centerapply", "correction")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let number = publish_version(&mut core, "web", "aaa", &[])?.to_string();
        let data = json!({"version": number, "reason": "too slow"});
        core.record(draft_in("web", "version_declined", Role::Program, None, data))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        let compose = |check: &str| {
            let unit = json!({"title": "t", "what": "w", "files": ["a.rs"], "size": 5, "check": check});
            format!("DECISION: compose\n{}", json!({"units": [unit]}))
        };
        let before = core.events_after(0).len();
        let prose = compose("Make sure it works");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, &prose);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("part 0: ")), "{got:?}");
        // Only the refusal itself is recorded.
        assert_eq!(core.events_after(0).len(), before + 1);
        let good = compose("cargo test");
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, &good);
        assert_eq!(got, Reply::Done(Vec::new()));
        let view = with_cuts(&plan, core.events_after(0), "web");
        let id = format!("fix-{number}");
        let item = view.items.iter().find(|i| i.id == id).ok_or("no item")?;
        assert_eq!(item.title, format!("Correct version {number}"));
        assert_eq!((&item.parent, item.view), (&vec![format!("version:{number}")], true));
        let units = view.units.iter().filter(|u| u.item == id);
        assert_eq!(units.map(|u| u.id.clone()).collect::<Vec<_>>(), [format!("{id}-1")]);
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        Ok(())
    }

    #[test]
    fn a_correction_unit_of_a_dotted_version_has_a_name_a_run_can_start() -> R {
        let dir = TestDir::new("centerapply", "dotted")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let number = publish_version(&mut core, "web", "aaa", &[])?.to_string();
        let data = json!({"version": number, "reason": "too slow"});
        core.record(draft_in("web", "version_declined", Role::Program, None, data))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        let unit = json!({"title": "t", "what": "w", "files": ["a.rs"], "size": 5, "check": "cargo test"});
        let answer = format!("DECISION: compose\n{}", json!({"units": [unit]}));
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, &answer);
        assert_eq!(got, Reply::Done(Vec::new()));
        let view = with_cuts(&plan, core.events_after(0), "web");
        let id = format!("fix-{number}-1");
        assert!(view.units.iter().any(|u| u.id == id), "{id}");
        let repo = crate::unitdiff::tests::repository("dotted-clone")?;
        std::fs::write(repo.join("a.rs"), "x\n")?;
        let base = crate::unitdiff::tests::commit(&repo)?;
        let folder = dir.join("clone");
        crate::unitclone::create_unit_folder(&repo, &folder, &id, &base)?;
        let head = std::process::Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["symbolic-ref", "--short", "HEAD"])
            .output()?;
        assert_eq!(String::from_utf8(head.stdout)?.trim(), format!("unit/{id}"));
        Ok(())
    }

    #[test]
    fn a_relative_check_in_a_composed_unit_is_looked_up_in_the_project_folder() -> R {
        use kapel_env::class::{Class, Element, ElementKind, Topic};
        use kapel_env::package::{Package, Version};
        use kapel_journal::Who;
        use kapel_project::card::ProjectKind;
        use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};
        use kapel_project::registry::{register_next, registration_event};
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let unit = Part {
            title: "t".into(),
            what: "w".into(),
            files: vec!["a.rs".into()],
            size: 5,
            check: "./run_tests.sh".into(),
            needs: None,
            kind: None,
            change: None,
            change_group: None,
            requirements: None,
        };
        for (name, exists) in [("absent", false), ("present", true)] {
            let dir = TestDir::new("centerapply", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let number = publish_version(&mut core, "web", "aaa", &[])?.to_string();
            let data = json!({"version": number, "reason": "too slow"});
            core.record(draft_in("web", "version_declined", Role::Program, None, data))?;
            let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
            let folder = dir.join("project");
            std::fs::create_dir_all(&folder)?;
            if exists {
                let script = folder.join("run_tests.sh");
                std::fs::write(&script, "#!/bin/sh\n")?;
                #[cfg(unix)]
                std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            }
            let who = Who {
                role: Role::Owner,
                session: None,
                env: None,
                model: None,
            };
            let element = Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            };
            let package = Package {
                version: Version(1),
                elements: vec![element],
                docs: vec![],
            };
            let reg = register_next(&[], "web", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
            core.record(registration_event(&reg, who.clone())?)?;
            let primary = DeviceFolder {
                device: "local".into(),
                folder: folder.to_string_lossy().into_owned(),
            };
            let folders = ProjectFolders {
                primary,
                others: vec![],
            };
            core.record(folders_event("web", who, &folders).map_err(|e| format!("{e:?}"))?)?;
            let got = apply_correction(&mut core, "web", "s-1", &plan, &case, std::slice::from_ref(&unit));
            if exists {
                assert_eq!(got, Ok(()));
            } else {
                assert!(
                    matches!(&got, Err(ApplyError::Refused(r)) if r.contains("no such file in the project")),
                    "{got:?}"
                );
            }
        }
        Ok(())
    }

    fn gate(core: &mut Core, outcome: &str, commit: &str) -> R {
        let steps = json!([{"step": "mutants", "reason": "did not run"}]);
        let data = json!({"outcome": outcome, "failed_steps": [], "fingerprint": commit, "no_result_steps": steps});
        core.record(draft_in("web", "run_finished", Role::Program, Some("U-1"), json!({})))?;
        core.record(draft_in("web", "gate_result", Role::Program, Some("U-1"), data))?;
        Ok(())
    }

    #[test]
    fn two_no_results_on_one_commit_refuse_a_rework_and_other_runs_allow_it() -> R {
        for (name, runs, refused) in [
            ("same", &[("no_result", "c1"), ("no_result", "c1")][..], true),
            ("moved", &[("no_result", "c1"), ("no_result", "c2")][..], false),
            ("red", &[("no_result", "c1"), ("red", "c1")][..], false),
            (
                "between",
                &[("no_result", "c1"), ("red", "c1"), ("no_result", "c1")][..],
                false,
            ),
        ] {
            let (_dir, mut core, _) = with_case(name, &[InList, Running, Stuck])?;
            moves(&mut core, &[InList, Running])?;
            for (outcome, commit) in runs {
                gate(&mut core, outcome, commit)?;
            }
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
            assert_eq!(case.kind, CaseKind::RunFailed);
            let before = core.events_after(0).len();
            let got = apply_rework(&mut core, "web", "s-1", &case, "n", &[]);
            if refused {
                let why = "commit c1 gave no result twice with no change: mutants: did not run;";
                assert!(
                    matches!(&got, Err(ApplyError::Refused(r)) if r.contains(why)),
                    "{got:?}"
                );
                assert_eq!(core.events_after(0).len(), before);
            } else {
                got.map_err(|e| format!("{e:?}"))?;
            }
        }
        Ok(())
    }
}
