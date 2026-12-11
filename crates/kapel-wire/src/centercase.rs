//! The units that wait for the center, read from the journal (R-014, R-091, R-119).

use crate::caseorder::call_order;
use crate::centerplan::with_cuts;
use crate::confirmgate::awaits_confirm;
use crate::linestart::{open_run, queued_runs};
use crate::outcomeview::with_outcomes;
use crate::safetyheld::SAFETY_NET_HELD;
use crate::safetynet::SAFETY_NET;
use kapel_journal::{Event, Recorded, State, state::STATUS_KIND};
use kapel_metrics::kind::{PLAN_CHANGE, RUN_FINISHED, RUN_QUEUED};
use kapel_model::UnitStatus;
use kapel_plan::{GiveOutFacts, ItemOutcome, PlanFile, RefusalKind, give_out_check};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

/// The event kinds after which a session asks nothing any more.
const SESSION_ENDS: [&str; 3] = ["session_result", "session_dropped", "session_start_rejected"];

/// The give-out conditions that only a change of the plan lifts.
const FIXED_CONDITIONS: [&str; 6] = [
    "size",
    "own_size_limit",
    "file_list",
    "check",
    "requirement_link",
    "contract_or_stub",
];

/// Why a unit waits for the center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseKind {
    /// An executor's question that waits for the center's answer (R-006).
    Question,
    Stuck,
    RunFailed,
    RolledBack,
    MergeBlocked,
    Answered,
    Unclear,
    /// A plan item without units: the case's unit field holds the item id (R-014).
    Uncomposed,
    /// A tool that was asked for under no rule: the center proposes one (R-006).
    NoRule,
    /// A unit that a changed view of the owner affects: the center decides on it (R-046).
    Redirected,
    /// A proposed edit that waits for the center's mark: the case's unit field holds the proposal id (R-051).
    Edit,
    /// A counter signal whose action was refused: the case's unit field holds the counter id (R-090).
    CounterRefused,
    /// A reached counter whose action is due: the case's unit field holds the counter id (R-090).
    CounterDue,
    /// A hot spot that held a unit for want of a safety net: the case's unit field holds the spot path (R-111).
    SafetyNet,
    /// A version the owner said no to: the case's unit field holds `version:<number>` (R-081).
    DeclinedVersion,
    /// A unit in the list behind a dependency that was dropped or deferred: it would wait for ever (R-031).
    DependencyDropped,
    /// A unit in the list that the give-out check refuses for a condition that waiting cannot change (R-035).
    GiveOutRefused,
    /// A re-baseline review that refused the changed requirements: the case's unit field holds `rebaseline:<sha256>` (R-028).
    RebaselineRefused,
    /// Finished code that a changed view affects: the case's unit field holds `view:<id>` (R-046).
    ViewFinished,
    /// A unit whose session start was refused twice for one reason: the case's unit field holds the unit, its seq is the second rejection.
    StartRefused,
}

impl CaseKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::Stuck => "stuck",
            Self::RunFailed => "run_failed",
            Self::RolledBack => "rolled_back",
            Self::MergeBlocked => "merge_blocked",
            Self::Answered => "answered",
            Self::Unclear => "unclear",
            Self::Uncomposed => "uncomposed",
            Self::NoRule => "no_rule",
            Self::Redirected => "redirected",
            Self::Edit => "edit",
            Self::CounterRefused => "counter_refused",
            Self::CounterDue => "counter_due",
            Self::SafetyNet => "safety_net",
            Self::DeclinedVersion => "declined_version",
            Self::DependencyDropped => "dependency_dropped",
            Self::GiveOutRefused => "give_out_refused",
            Self::RebaselineRefused => "rebaseline_refused",
            Self::ViewFinished => "view_finished",
            Self::StartRefused => "start_refused",
        }
    }

    /// Every kind, for reading a kind back from its name.
    const ALL: [CaseKind; 20] = [
        CaseKind::Question,
        CaseKind::Stuck,
        CaseKind::RunFailed,
        CaseKind::RolledBack,
        CaseKind::MergeBlocked,
        CaseKind::Answered,
        CaseKind::Unclear,
        CaseKind::Uncomposed,
        CaseKind::NoRule,
        CaseKind::Redirected,
        CaseKind::Edit,
        CaseKind::CounterRefused,
        CaseKind::CounterDue,
        CaseKind::SafetyNet,
        CaseKind::DeclinedVersion,
        CaseKind::DependencyDropped,
        CaseKind::GiveOutRefused,
        CaseKind::RebaselineRefused,
        CaseKind::ViewFinished,
        CaseKind::StartRefused,
    ];

    /// The kind that `name` gives; none for an unknown name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// A unit that waits for the center; `seq` is the journal seq of the event that made the case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub unit: String,
    pub kind: CaseKind,
    pub seq: u64,
}

/// The open cases of the project: at most one per plan unit, in plan order,
/// then one per item of the current wave that has no unit, in item order,
/// then one per proposed edit and one per refused or due counter signal, in journal order,
/// then one per held spot that the plan has no safety-net item for,
/// then one per declined version, one per refused re-baseline and one per view impact with finished code,
/// each in journal order;
/// handed on in the call order of `call_order`: a case passed over by 3 center calls goes first,
/// and a safety-net case goes before the run-failed cases of the units that wait for it.
pub fn open_cases(events: &[Recorded], project: &str, plan: &PlanFile) -> Vec<Case> {
    let given = cases_given_up(events, project, plan, REOPENED);
    call_order(events, project, &with_cuts(plan, events, project), given)
}

/// A held unit's case is opened again after a give-up at most this many times (R-014).
const REOPENED: usize = 3;

/// The safety-net and refused-give-out cases whose center gave up `REOPENED` times without a decision;
/// they are no longer open, the owner is told (R-014).
pub fn exhausted_cases(events: &[Recorded], project: &str, plan: &PlanFile) -> Vec<Case> {
    let all = cases_given_up(events, project, plan, usize::MAX);
    let state = State::shared(events);
    let all = all.into_iter().filter(|case| reopens(events, &state, project, case));
    all.filter(|case| gave_up(events, project, case) >= REOPENED).collect()
}

/// Whether the center's give-ups reopen the case: a safety-net or refused give-out case, a stuck unit held after it,
/// or an answered or unclear case of a unit that waits for an answer or runs again after it.
fn reopens(events: &[Recorded], state: &State, project: &str, case: &Case) -> bool {
    let held_after = || {
        let held = events.iter().map(Recorded::event);
        let mut held = held.filter(|e| e.kind == "unit_held" && e.project == project);
        let gave_up = |e: &Event| {
            e.data.as_ref().and_then(|d| d.get("reason")).and_then(|r| r.as_str()) == Some("center_gave_up")
        };
        held.any(|e| e.unit.as_deref() == Some(case.unit.as_str()) && e.seq > case.seq && !gave_up(e))
    };
    match case.kind {
        CaseKind::SafetyNet | CaseKind::GiveOutRefused => true,
        CaseKind::Stuck => held_after(),
        CaseKind::Answered | CaseKind::Unclear => matches!(
            state.status_in(project, &case.unit),
            Some(UnitStatus::WaitsAnswer | UnitStatus::Running)
        ),
        _ => false,
    }
}

/// Whether the give-up only records that another central session was still open (`HandoverError::AnotherOpen`).
fn gave_up_for_busy(event: &Event) -> bool {
    let reason = event
        .data
        .as_ref()
        .and_then(|d| d.get("reason"))
        .and_then(Value::as_str);
    let reason = reason.unwrap_or("");
    reason.starts_with("central session ") && reason.ends_with(" is still open")
}

/// A give-up of the center after which nothing followed: no owner item, no new call, the unit waits in silence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SilentGiveUp {
    pub unit: String,
    /// The seq of the `center_gave_up` event.
    pub seq: u64,
    pub kind: CaseKind,
    pub reason: String,
}

/// The silent give-ups of the project, in journal order (R-014, R-018).
pub fn silent_give_ups(events: &[Recorded], project: &str, plan: &PlanFile) -> Vec<SilentGiveUp> {
    let state = State::shared(events);
    let all = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    let waiting = crate::inbox::waiting_from_events(events);
    let silent = |g: &Event| {
        let unit = g.unit.as_deref().filter(|id| plan.units.iter().any(|u| u.id == *id))?;
        let mut called =
            all().filter(|e| e.kind == "center_called" && e.unit.as_deref() == Some(unit) && e.cause == g.cause);
        let kind = match called.next_back() {
            Some(c) => CaseKind::from_name(c.data.as_ref()?.get("case")?.as_str()?)?,
            None => failed_launch_kind(state.status_in(project, unit)?)?,
        };
        let case = Case {
            unit: unit.to_string(),
            kind,
            seq: g.cause?,
        };
        let answered = [UnitStatus::Done, UnitStatus::Merged, UnitStatus::Dropped];
        let followed = [
            "status",
            "center_called",
            "center_decision",
            "unit_held",
            "inbox_item_added",
        ];
        let followed =
            all().any(|e| e.seq > g.seq && e.unit.as_deref() == Some(unit) && followed.contains(&e.kind.as_str()));
        let listed = [CaseKind::Stuck, CaseKind::RunFailed, CaseKind::RolledBack];
        let listed = listed.contains(&kind) || matches!(kind, CaseKind::DependencyDropped | CaseKind::StartRefused);
        // Any other kind counts while the unit is stuck and no owner item waits for it.
        let asked = waiting
            .iter()
            .any(|i| i.project == project && i.waits_unit.as_deref() == Some(unit));
        let listed = listed || (!asked && state.status_in(project, unit) == Some(UnitStatus::Stuck));
        let ended = state.status_in(project, unit).is_some_and(|s| answered.contains(&s));
        let silent = listed && !reopens(events, &state, project, &case) && !ended && !followed;
        silent.then(|| SilentGiveUp {
            unit: case.unit,
            seq: g.seq,
            kind,
            reason: g
                .data
                .as_ref()
                .and_then(|d| d.get("reason"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    };
    // One per unit: the item for the first covers the later ones.
    let mut units = HashSet::new();
    all()
        .filter(|e| e.kind == "center_gave_up" && !gave_up_for_busy(e))
        .filter_map(silent)
        .filter(|g| units.insert(g.unit.clone()))
        .collect()
}

/// The case of a give-up that has no center_called event, from the unit's status.
fn failed_launch_kind(status: UnitStatus) -> Option<CaseKind> {
    match status {
        UnitStatus::Stuck => Some(CaseKind::Stuck),
        UnitStatus::RolledBack => Some(CaseKind::RolledBack),
        UnitStatus::Running | UnitStatus::AtGate => Some(CaseKind::RunFailed),
        _ => None,
    }
}

/// How often the center gave up the case.
fn gave_up(events: &[Recorded], project: &str, case: &Case) -> usize {
    let same = events.iter().map(Recorded::event);
    let same = same.filter(|e| e.project == project && e.unit.as_deref() == Some(case.unit.as_str()));
    same.filter(|e| e.kind == "center_gave_up" && e.cause == Some(case.seq) && !gave_up_for_busy(e))
        .count()
}

/// The cases of `open_cases`, where a reopened kind is handled after `limit` give-ups.
fn cases_given_up(events: &[Recorded], project: &str, plan: &PlanFile, limit: usize) -> Vec<Case> {
    let state = State::shared(events);
    let handled = |case: &Case| {
        let answered = |kinds: &[&str]| {
            events.iter().map(Recorded::event).any(|e| {
                kinds.contains(&e.kind.as_str())
                    && !(e.kind == "center_gave_up" && gave_up_for_busy(e))
                    && e.project == project
                    && e.unit.as_deref() == Some(case.unit.as_str())
                    && e.cause == Some(case.seq)
            })
        };
        if reopens(events, &state, project, case) {
            answered(&["center_decision"]) || gave_up(events, project, case) >= limit
        } else {
            answered(&["center_decision", "center_gave_up"])
        }
    };
    let no_rules = no_rules(events, project, plan);
    let view = with_cuts(plan, events, project);
    // A deferred item may have left the plan file; its units are still dependencies.
    let known = with_outcomes(&view, events, project);
    let units = plan.units.iter();
    let cases = units.filter_map(|u| {
        let question = questions(events, project, &u.id).find(|case| !handled(case));
        let first = question.or_else(|| {
            // A unit with no status record is read as in the list.
            let status = state.status_in(project, &u.id).unwrap_or(UnitStatus::InList);
            case_of(events, project, &u.id, status).filter(|case| !handled(case))
        });
        let behind = || {
            let dead = dead_deps(&state, events, project, &known, &u.id).into_iter();
            let mut cases = dead.map(|(_, seq, _)| Case {
                unit: u.id.clone(),
                kind: CaseKind::DependencyDropped,
                seq,
            });
            cases.find(|case| !handled(case))
        };
        let refused = || {
            let status = state.status_in(project, &u.id);
            let listed = matches!(status, Some(UnitStatus::InList | UnitStatus::WaitsSlot));
            let case = listed.then(|| refused_case(events, project, &view, &u.id)).flatten();
            case.filter(|case| !handled(case))
        };
        let started = || {
            let status = state.status_in(project, &u.id);
            let listed = matches!(status, None | Some(UnitStatus::InList | UnitStatus::WaitsSlot));
            let cases = if listed {
                start_refusals(events, project, &u.id)
            } else {
                Vec::new()
            };
            cases.into_iter().find(|case| !handled(case))
        };
        first.or_else(behind).or_else(refused).or_else(started).or_else(|| {
            let mut own = no_rules.iter().filter(|case| case.unit == u.id);
            own.find(|case| !handled(case)).cloned()
        })
    });
    // Nothing is composed before an added existing project has its view confirmed.
    let confirmed = !awaits_confirm(project, events);
    let empty = view.items.iter().filter(|item| {
        confirmed && item.wave == view.wave && !item.unclear && !view.units.iter().any(|u| u.item == item.id)
    });
    let uncomposed = empty.map(|item| {
        let made = last_seq(events, |e| {
            let field = |key| e.data.as_ref().and_then(|d| d.get(key)).and_then(Value::as_str);
            // An owner item is added by a plan change; the plan file's own changes carry a source.
            let id = match e.kind.as_str() {
                "plan_item_added" => field("id"),
                PLAN_CHANGE if field("change") == Some("added") && field("source").is_none() => field("item"),
                _ => None,
            };
            e.project == project && id == Some(item.id.as_str())
        });
        Case {
            unit: item.id.clone(),
            kind: CaseKind::Uncomposed,
            seq: made.unwrap_or(0),
        }
    });
    let proposed = events.iter().map(Recorded::event);
    let proposed = proposed.filter(|e| e.kind == "edit_proposed" && e.project == project);
    let edits = proposed.filter_map(|e| {
        let id = e.data.as_ref()?.get("id")?.as_str()?;
        Some(Case {
            unit: id.to_string(),
            kind: CaseKind::Edit,
            seq: e.seq,
        })
    });
    let signals = events.iter().map(Recorded::event);
    let signals = signals.filter(|e| e.kind == "counter_reached" && e.project == project);
    let counted = signals.filter_map(|e| {
        let data = e.data.as_ref()?;
        let kind = match data.get("result")?.as_str()? {
            "due" => CaseKind::CounterDue,
            result if result.starts_with("refused") => CaseKind::CounterRefused,
            _ => return None,
        };
        Some(Case {
            unit: data.get("counter")?.as_str()?.to_string(),
            kind,
            seq: e.seq,
        })
    });
    let mut spots = HashSet::new();
    let holds = events.iter().map(Recorded::event);
    let holds = holds.filter(|e| e.kind == SAFETY_NET_HELD && e.project == project);
    let held = holds.filter_map(|e| {
        let spot = e.data.as_ref()?.get("spot")?.as_str()?;
        let covered = view.items.iter().any(|item| {
            let named = item.title.strip_prefix(SAFETY_NET);
            named.is_some_and(|path| path.trim() == spot)
        });
        (spots.insert(spot) && !covered).then(|| Case {
            unit: spot.to_string(),
            kind: CaseKind::SafetyNet,
            seq: e.seq,
        })
    });
    let noes = events.iter().map(Recorded::event);
    let noes = noes.filter(|e| e.kind == "version_declined" && e.project == project);
    let declined = noes.filter_map(|e| {
        let version = e.data.as_ref()?.get("version")?.as_str()?;
        // A version released after its red check has nothing left to fix.
        let released = events.iter().map(Recorded::event).any(|r| {
            let named = r
                .data
                .as_ref()
                .and_then(|data| data.get("version"))
                .and_then(|v| v.as_str());
            r.kind == "version_released" && r.project == project && r.seq > e.seq && named == Some(version)
        });
        (!released).then(|| Case {
            unit: format!("version:{version}"),
            kind: CaseKind::DeclinedVersion,
            seq: e.seq,
        })
    });
    let refusals = events.iter().map(Recorded::event);
    let refusals = refusals.filter(|e| e.kind == "rebaseline_refused" && e.project == project);
    let rebaselines = refusals.filter_map(|e| {
        let sha = e.data.as_ref()?.get("requirements_sha256")?.as_str()?;
        Some(Case {
            unit: format!("rebaseline:{sha}"),
            kind: CaseKind::RebaselineRefused,
            seq: e.seq,
        })
    });
    let impacts = events.iter().map(Recorded::event);
    let impacts = impacts.filter(|e| e.kind == "view_impact" && e.project == project);
    let finished = impacts.filter_map(|e| {
        let data = e.data.as_ref()?;
        let code = data.get("finished_code")?.as_array()?;
        (!code.is_empty()).then(|| Case {
            unit: format!("view:{}", data["id"].as_str().unwrap_or_default()),
            kind: CaseKind::ViewFinished,
            seq: e.seq,
        })
    });
    cases
        .chain(
            uncomposed
                .chain(edits)
                .chain(counted)
                .chain(held)
                .chain(declined)
                .chain(rebaselines)
                .chain(finished)
                .filter(|case| !handled(case)),
        )
        .collect()
}

/// The cases of a unit whose session start was rejected twice for one reason since the latest `core_started`:
/// one per reason, the seq is the second rejection.
fn start_refusals(events: &[Recorded], project: &str, unit: &str) -> Vec<Case> {
    let began = last_seq(events, |e| e.kind == "core_started").unwrap_or(0);
    let mut counts = BTreeMap::new();
    let rejected = events.iter().map(Recorded::event);
    let rejected = rejected.filter(|e| e.kind == "session_start_rejected" && e.project == project && e.seq > began);
    let twice = rejected.filter_map(|e| {
        let data = e.data.as_ref()?;
        let reason = data.get("reason")?.as_str()?;
        let named = data.get("unit").and_then(Value::as_str).or(e.unit.as_deref())?;
        if named != unit {
            return None;
        }
        let count = counts.entry(reason).or_insert(0);
        *count += 1;
        (*count == 2).then(|| Case {
            unit: unit.to_string(),
            kind: CaseKind::StartRefused,
            seq: e.seq,
        })
    });
    twice.collect()
}

/// The dependencies that keep a unit in the list for ever, each with the seq of the event that made it so and
/// the fact about it; `plan` has the cuts applied, so that a cut dependency stands as its last part (R-031).
/// An unknown dependency or a cycle has the latest seq of the plan change that added it to the unit, of the
/// removal of the dependency and of the last wait on the unit or on it, else 0: a new dead one is a new case.
pub(crate) fn dead_deps(
    state: &State,
    events: &[Recorded],
    project: &str,
    plan: &PlanFile,
    unit: &str,
) -> Vec<(String, u64, &'static str)> {
    // As in give-out: a deferral holds back only a unit that still waits.
    let waiting = |id: &str| {
        matches!(
            state.status_in(project, id),
            None | Some(UnitStatus::InList | UnitStatus::WaitsSlot)
        )
    };
    let Some(own) = plan.units.iter().find(|u| u.id == unit).filter(|_| waiting(unit)) else {
        return Vec::new();
    };
    // Whether the waiting units lead from the dependency back to itself.
    let cyclic = |start: &str| {
        let mut seen = HashSet::new();
        let mut open = vec![start];
        while let Some(id) = open.pop() {
            let found = plan.units.iter().find(|u| u.id == id).filter(|_| waiting(id));
            for next in found.iter().flat_map(|u| &u.deps) {
                if next == start {
                    return true;
                }
                if seen.insert(next) {
                    open.push(next);
                }
            }
        }
        false
    };
    let waited = |dep: &str| {
        let seq = last_seq(events, |e| {
            let about = e.unit.as_deref().is_some_and(|u| u == unit || u == dep);
            let wait = e.data.as_ref().is_some_and(|d| d["outcome"] == "wait");
            e.kind == "center_decision" && e.project == project && about && wait
        });
        let removed = last_seq(events, |e| {
            let gone = e.data.as_ref().is_some_and(|d| d["change"] == "removed");
            e.kind == PLAN_CHANGE && e.project == project && e.unit.as_deref() == Some(dep) && gone
        });
        seq.max(removed).max(added(events, project, unit, dep)).unwrap_or(0)
    };
    let dead = own.deps.iter().filter_map(|dep| {
        let unknown = state.status_in(project, dep).is_none() && !plan.units.iter().any(|u| u.id == *dep);
        if unknown {
            return Some((dep.clone(), waited(dep), "unknown dependency"));
        }
        if cyclic(dep) {
            return Some((dep.clone(), waited(dep), "dependency cycle"));
        }
        let seq = match state.status_in(project, dep) {
            Some(UnitStatus::Done | UnitStatus::Merged) => None,
            Some(UnitStatus::Dropped) => last_seq(events, |e| {
                e.kind == STATUS_KIND && e.project == project && e.unit.as_deref() == Some(dep)
            }),
            _ if waiting(dep) => {
                // A unit of the deferred item itself is held with it, not behind it.
                let other = plan.units.iter().find(|u| u.id == *dep && u.item != own.item);
                other.and_then(|u| deferral(events, project, &u.item))
            }
            _ => None,
        };
        Some((dep.clone(), seq?, "dropped or deferred"))
    });
    dead.collect()
}

/// The seq of the plan change since which the unit's entry has listed the dependency without a break.
fn added(events: &[Recorded], project: &str, unit: &str, dep: &str) -> Option<u64> {
    let changes = events.iter().map(Recorded::event);
    let changes = changes.filter(|e| e.kind == PLAN_CHANGE && e.project == project && e.unit.as_deref() == Some(unit));
    changes.fold(None, |since, e| {
        let deps = e.data.as_ref().and_then(|d| d["entry"]["deps"].as_array());
        let listed = deps.is_some_and(|deps| deps.iter().any(|d| d == dep));
        listed.then(|| since.unwrap_or(e.seq))
    })
}

/// The seq of the outcome that holds the item deferred; as in give-out, any later outcome lifts it.
fn deferral(events: &[Recorded], project: &str, item: &str) -> Option<u64> {
    let mut back = events.iter().rev().map(Recorded::event);
    let latest = back.find_map(|e| {
        let data = e.data.as_ref().filter(|d| d["item"] == item)?;
        let outcome = ItemOutcome::deserialize(&data["outcome"]).ok()?;
        let ours = e.kind == "item_outcome" && e.project == project;
        ours.then_some((outcome, e.seq))
    });
    latest.filter(|(o, _)| *o == ItemOutcome::Defer).map(|(_, seq)| seq)
}

/// The conditions of a give-out refusal that waiting cannot change, each with its recorded reason.
pub(crate) fn fixed_conditions(e: &Event) -> BTreeMap<&str, &str> {
    let list = |key| e.data.as_ref().and_then(|d| d.get(key)).and_then(Value::as_array);
    let named = list("conditions").into_iter().flatten();
    let pairs = named.zip(list("reasons").into_iter().flatten());
    let texts = pairs.filter_map(|(c, why)| Some((c.as_str()?, why.as_str()?)));
    texts.filter(|(c, _)| FIXED_CONDITIONS.contains(c)).collect()
}

/// The unit's latest give-out refusal.
pub(crate) fn latest_refusal<'a>(events: &'a [Recorded], project: &str, unit: &str) -> Option<&'a Event> {
    let mut back = events.iter().rev().map(Recorded::event);
    back.find(|e| e.kind == "give_out_refused" && e.project == project && e.unit.as_deref() == Some(unit))
}

/// Whether the refusal is still true: no later plan change touched the unit or its item, or one of its
/// fixed conditions holds in the plan view.
fn still_holds(events: &[Recorded], project: &str, view: &PlanFile, unit: &str, refusal: &Event) -> bool {
    let Some(own) = view.units.iter().find(|u| u.id == unit) else {
        return true;
    };
    let changed = |e: &Event, id: &str| e.kind == PLAN_CHANGE && e.project == project && e.unit.as_deref() == Some(id);
    let mut later = events.iter().map(Recorded::event).filter(|e| e.seq > refusal.seq);
    if !later.any(|e| changed(e, unit) || changed(e, &own.item)) {
        return true;
    }
    // The view does not know the requirements: a missing link holds while the item names the same parents.
    let item = view.items.iter().find(|i| i.id == own.item);
    let parents = item.map(|i| i.parent.as_slice()).unwrap_or_default();
    let mut earlier = events.iter().rev().map(Recorded::event).filter(|e| e.seq < refusal.seq);
    let before = earlier.find(|e| changed(e, &own.item));
    let before = before.and_then(|e| Vec::<String>::deserialize(&e.data.as_ref()?["parent"]).ok());
    let unlinked = parents.is_empty() || before.is_some_and(|b| b == parents);
    let facts = GiveOutFacts {
        known_requirements: if unlinked { Vec::new() } else { parents.to_vec() },
        ..GiveOutFacts::default()
    };
    let violated = give_out_check(view, unit, &facts).err().unwrap_or_default();
    let recorded = fixed_conditions(refusal);
    violated
        .iter()
        .any(|r| matches!(r.kind, RefusalKind::Condition(c) if recorded.contains_key(c.as_str())))
}

/// The case of the unit's latest refusal while it holds, handled or not; its seq is that of the first refusal
/// with the same set of fixed conditions, so one set makes one case.
fn refused_case(events: &[Recorded], project: &str, view: &PlanFile, unit: &str) -> Option<Case> {
    let ours = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "give_out_refused" && e.project == project && e.unit.as_deref() == Some(unit));
    let set = |e| fixed_conditions(e).into_keys().collect::<Vec<_>>();
    let latest = latest_refusal(events, project, unit)?;
    let now = set(latest);
    if !still_holds(events, project, view, unit, latest) {
        return None;
    }
    let first = ours.clone().find(|e| !now.is_empty() && set(e) == now)?;
    Some(Case {
        unit: unit.to_string(),
        kind: CaseKind::GiveOutRefused,
        seq: first.seq,
    })
}

/// For each tool, its first request under no rule in a unit of the plan, handled or not (R-006).
fn no_rules(events: &[Recorded], project: &str, plan: &PlanFile) -> Vec<Case> {
    let mut tools = HashSet::new();
    let asked = events.iter().map(Recorded::event);
    let ours = asked.filter(|e| e.kind == "permission_no_rule" && e.project == project);
    let cases = ours.filter_map(|e| {
        let unit = e.unit.as_ref()?;
        plan.units.iter().find(|u| u.id == *unit)?;
        let tool = e.data.as_ref()?.get("tool")?.as_str()?;
        tools.insert(tool).then(|| Case {
            unit: unit.clone(),
            kind: CaseKind::NoRule,
            seq: e.seq,
        })
    });
    cases.collect()
}

/// The questions of the unit's executors whose session has not ended, handled or not, oldest first.
fn questions<'a>(events: &'a [Recorded], project: &'a str, unit: &'a str) -> impl Iterator<Item = Case> + 'a {
    let asked = events
        .iter()
        .map(Recorded::event)
        .filter(move |e| e.kind == "executor_question" && e.project == project && e.unit.as_deref() == Some(unit));
    let waiting = asked.filter(move |asked| {
        let session = asked.data.as_ref().and_then(|d| d.get("session"));
        let session = session.and_then(Value::as_str);
        !events.iter().map(Recorded::event).any(|e| {
            e.seq > asked.seq
                && e.project == project
                && SESSION_ENDS.contains(&e.kind.as_str())
                && e.who.session.as_deref() == session
        })
    });
    waiting.map(move |e| Case {
        unit: unit.to_string(),
        kind: CaseKind::Question,
        seq: e.seq,
    })
}

/// The case of one unit, handled or not.
fn case_of(events: &[Recorded], project: &str, unit: &str, status: UnitStatus) -> Option<Case> {
    let case = |kind, seq| {
        let unit = unit.to_string();
        Some(Case { unit, kind, seq })
    };
    let ours = |e: &Event, kind: &str| e.kind == kind && e.project == project && e.unit.as_deref() == Some(unit);
    let says = |e: &Event, key: &str, want: &str| {
        let value = e.data.as_ref().and_then(|d| d.get(key));
        value.and_then(Value::as_str) == Some(want)
    };
    let closed = matches!(status, UnitStatus::Done | UnitStatus::Merged | UnitStatus::Dropped);
    let redirected = last_seq(events, |e| ours(e, "view_redirected")).filter(|_| !closed);
    let undecided = |seq: &u64| last_seq(events, |e| e.seq > *seq && ours(e, "center_decision")).is_none();
    if let Some(seq) = redirected.filter(undecided) {
        return case(CaseKind::Redirected, seq);
    }
    // The owner's answer on a held unit is for the center to read (R-048).
    if let Some(held) = last_seq(events, |e| ours(e, "unit_held")) {
        let answer = last_seq(events, |e| {
            e.seq > held && e.kind == "inbox_item_answered" && says(e, "unit_to_release", unit)
        });
        if let Some(answer) = answer.filter(undecided).filter(|_| !closed) {
            return case(CaseKind::Answered, answer);
        }
    }
    // An asked question comes first: the unit waits for the answer, then for the center to read it.
    let asked = last_seq(events, |e| ours(e, "center_decision") && says(e, "outcome", "ask"));
    if let Some(asked) = asked {
        let answer = last_seq(events, |e| {
            e.seq > asked && e.kind == "inbox_item_answered" && says(e, "unit_to_release", unit)
        });
        if let Some(answer) = answer {
            if undecided(&answer) && !closed {
                return case(CaseKind::Answered, answer);
            }
        } else {
            // With no answer the unit waits, unless the question was withdrawn: then it is the center's again.
            let ask = events.iter().map(Recorded::event).find(|e| e.seq == asked)?;
            let item = ask.data.as_ref()?.get("item_id")?.as_str()?;
            let back = last_seq(events, |e| {
                let withdrawn = e.kind == "inbox_item_withdrawn" && e.project == project;
                e.seq > asked && withdrawn && says(e, "item_id", item)
            })?;
            // A unit that the program has moved on since the ask is left to its status rules.
            let waits = matches!(status, UnitStatus::Stuck | UnitStatus::WaitsAnswer)
                || last_seq(events, |e| ours(e, STATUS_KIND)) < Some(asked);
            if undecided(&back) && waits {
                let kind = if status == UnitStatus::Stuck {
                    CaseKind::Stuck
                } else {
                    let mut calls = events.iter().rev().map(Recorded::event);
                    let call = calls.find(|e| ours(e, "center_called") && e.cause == ask.cause)?;
                    CaseKind::from_name(call.data.as_ref()?.get("case")?.as_str()?)?
                };
                return case(kind, back).filter(|_| !closed);
            }
        }
    }
    let latest = |kind: &str| {
        last_seq(events, |e| {
            e.kind == kind && e.project == project && e.unit.as_deref() == Some(unit)
        })
    };
    let moved = latest(STATUS_KIND)?;
    // A gate that waits for a missing tool waits for its owner item, not for the center (R-064).
    let tool_waits = || {
        let missed = events
            .iter()
            .rev()
            .map(Recorded::event)
            .find(|e| ours(e, "gate_tool_missing"));
        let Some(missed) = missed.filter(|m| latest("gate_queued_again") < Some(m.seq)) else {
            return false;
        };
        let tool = missed.data.as_ref().and_then(|d| d.get("tool")).and_then(Value::as_str);
        let item = format!("tool/{project}/{}", tool.unwrap_or_default());
        let settled = |e: &Event| {
            matches!(e.kind.as_str(), "inbox_item_answered" | "inbox_item_withdrawn") && says(e, "item_id", &item)
        };
        tool.is_some() && last_seq(events, |e| e.seq > missed.seq && settled(e)).is_none()
    };
    // A decision newer than the last run, with no run queued and no refusal since, is a rework on its way (R-064).
    let rework_on_its_way = || {
        let decision = latest("center_decision");
        decision > latest(RUN_FINISHED) && latest(RUN_QUEUED) < decision && latest("rework_refused") < decision
    };
    match status {
        UnitStatus::Stuck => case(CaseKind::Stuck, moved),
        // The repair of a rolled-back unit with a fix is the new unit, not a case (R-079).
        UnitStatus::RolledBack if latest("fix_unit_needed") < Some(moved) => case(CaseKind::RolledBack, moved),
        // A queued retry, or an orphaned unit that the program gives out again, is no failed run (R-064).
        UnitStatus::Running
            if !queued_runs(events, project, unit).is_empty() || latest("unit_orphaned") > latest(RUN_QUEUED) =>
        {
            None
        }
        UnitStatus::Running | UnitStatus::AtGate
            if open_run(events, project, unit).is_none() && !tool_waits() && !rework_on_its_way() =>
        {
            let refused = latest("rework_refused").filter(|r| Some(*r) > latest("center_decision"));
            case(
                CaseKind::RunFailed,
                moved.max(latest(RUN_FINISHED)?).max(refused.unwrap_or(0)),
            )
        }
        UnitStatus::InMergeQueue => {
            // A files list is the owner's dirty checkout: the merge tries again by itself.
            let dirty = |e: &Event| {
                e.data
                    .as_ref()
                    .and_then(|d| d.get("files"))
                    .is_some_and(Value::is_array)
            };
            let blocked = last_seq(events, |e| e.seq > moved && ours(e, "merge_blocked") && !dirty(e))?;
            case(CaseKind::MergeBlocked, blocked)
        }
        UnitStatus::WaitsAnswer => {
            let before = last_seq(events, |e| e.seq < moved && ours(e, STATUS_KIND))?;
            let unclear = last_seq(events, |e| e.seq > before && ours(e, "executor_unclear"))?;
            // The owner's answer after the unclear report is a new answered case.
            let answer = last_seq(events, |e| {
                e.seq > unclear && e.kind == "inbox_item_answered" && says(e, "unit_to_release", unit)
            });
            let (kind, seq) = answer.map_or((CaseKind::Unclear, unclear), |a| (CaseKind::Answered, a));
            let decided = last_seq(events, |e| e.seq > seq && ours(e, "center_decision"));
            case(kind, seq).filter(|_| decided.is_none())
        }
        _ => None,
    }
}

/// The seq of the last event that is `wanted`.
fn last_seq(events: &[Recorded], wanted: impl Fn(&Event) -> bool) -> Option<u64> {
    let mut back = events.iter().rev().map(Recorded::event);
    back.find(|e| wanted(e)).map(|e| e.seq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centeranswer::Part;
    use crate::centercutapply::apply_cut;
    use crate::centerfacts::case_prompt;
    use crate::planjournal::record_plan_file;
    use crate::runevents::{record_run_finished, record_run_queued, record_run_started};
    use crate::status::{record_move_in, status_event_in};
    use crate::testdir::TestDir;
    use UnitStatus::{AtGate, InList, InMergeQueue, Merged, RolledBack, Running, Stuck, WaitsAnswer};
    use kapel_core::core::Core;
    use kapel_model::{Role, RunOutcome};
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_runs::run::RunId;
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn journal(name: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("centercase", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    /// Moves the unit along `path`; gives the seq of the last status event.
    fn moves(core: &mut Core, unit: &str, path: &[UnitStatus]) -> R<u64> {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let mut seq = 0;
        for to in path {
            let moved =
                record_move_in(core, "kapel", unit, *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            seq = moved.event().seq;
        }
        Ok(seq)
    }

    /// Records an event of `project` about `unit`; gives its seq.
    fn note(core: &mut Core, kind: &str, project: &str, unit: &str, data: Value) -> R<u64> {
        let mut event = draft_in("kapel", kind, Role::Program, Some(unit), data);
        event.project = project.to_string();
        Ok(core.record(event)?.event().seq)
    }

    /// The open cases as "unit kind seq"; the plan lists U-2 before U-1.
    fn cases(core: &Core, project: &str) -> R<Vec<String>> {
        let unit = |id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let plan = parse_plan(&format!("wave=1\n{}{}", unit("U-2"), unit("U-1"))).map_err(|e| format!("{e:?}"))?;
        let found = open_cases(core.events_after(0), project, &plan).into_iter();
        Ok(found
            .map(|c| format!("{} {} {}", c.unit, c.kind.name(), c.seq))
            .collect())
    }

    /// A `session_start_rejected` event as the product writes it: the unit in `data`, no top-level unit.
    fn rejected(core: &mut Core, unit: &str, reason: &str) -> R<u64> {
        let data = json!({"reason": reason, "unit": unit});
        let event = draft_in("kapel", "session_start_rejected", Role::Program, None, data);
        Ok(core.record(event)?.event().seq)
    }

    #[test]
    fn a_stream_of_failed_runs_does_not_starve_a_safety_net_or_an_edit_proposal() -> R {
        let unit = |n| format!("[[unit]]\nid='U-{n}'\nitem='P'\ntitle='t'\nfiles=['a.rs']\nsize=1\nwhat='w'\n");
        let text = format!("wave=1\n{}", (1..=5).map(unit).collect::<String>());
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        for late in [CaseKind::SafetyNet, CaseKind::Edit] {
            let (_dir, mut core) = journal(late.name())?;
            let mut run = 0;
            let mut fail = |core: &mut Core, unit: &str| -> R {
                run += 1;
                record_run_started(core, "kapel", RunId(run), unit, "d")?;
                record_run_finished(core, "kapel", RunId(run), unit, Some("d"), RunOutcome::NoResult)?;
                Ok(())
            };
            match late {
                CaseKind::SafetyNet => note(&mut core, SAFETY_NET_HELD, "kapel", "U-1", json!({"spot": "a.rs"}))?,
                _ => note(&mut core, "edit_proposed", "kapel", "E-1", json!({"id": "E-1"}))?,
            };
            for n in 1..=5 {
                moves(&mut core, &format!("U-{n}"), &[InList, Running])?;
                fail(&mut core, &format!("U-{n}"))?;
            }
            let mut called = Vec::new();
            for _ in 0..4 {
                let open = open_cases(core.events_after(0), "kapel", &plan);
                let first = open.first().ok_or("no open case")?;
                let mut call = draft_in("kapel", "center_called", Role::Program, Some(&first.unit), json!({}));
                call.cause = Some(first.seq);
                core.record(call)?;
                let mut decided = draft_in("kapel", "center_decision", Role::Center, Some(&first.unit), json!({}));
                decided.cause = Some(first.seq);
                core.record(decided)?;
                called.push(first.kind);
                let unit = first.unit.clone();
                fail(&mut core, if unit.starts_with("U-") { &unit } else { "U-1" })?;
            }
            assert!(called.contains(&late), "{late:?} {called:?}");
        }
        Ok(())
    }

    #[test]
    fn a_start_refused_twice_for_one_reason_opens_one_case_naming_both() -> R {
        let (_dir, mut core) = journal("start-twice")?;
        rejected(&mut core, "U-1", "version_mismatch")?;
        assert!(cases(&core, "kapel")?.is_empty());
        rejected(&mut core, "U-1", "missing_capabilities")?;
        assert!(cases(&core, "kapel")?.is_empty());
        let second = rejected(&mut core, "U-1", "version_mismatch")?;
        let want = [format!("U-1 start_refused {second}")];
        assert_eq!(cases(&core, "kapel")?, want);
        rejected(&mut core, "U-1", "version_mismatch")?;
        assert_eq!(cases(&core, "kapel")?, want);
        Ok(())
    }

    #[test]
    fn rejections_before_the_latest_core_start_open_no_case() -> R {
        let (_dir, mut core) = journal("start-old")?;
        rejected(&mut core, "U-1", "version_mismatch")?;
        rejected(&mut core, "U-1", "version_mismatch")?;
        core.record(kapel_core::failures::core_started(false))?;
        assert!(cases(&core, "kapel")?.is_empty());
        rejected(&mut core, "U-1", "version_mismatch")?;
        assert!(cases(&core, "kapel")?.is_empty());
        let second = rejected(&mut core, "U-1", "version_mismatch")?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 start_refused {second}")]);
        Ok(())
    }

    #[test]
    fn a_running_unit_has_no_start_case_and_a_decision_closes_it() -> R {
        let (_dir, mut core) = journal("start-running")?;
        rejected(&mut core, "U-1", "version_mismatch")?;
        let second = rejected(&mut core, "U-1", "version_mismatch")?;
        let running = moves(&mut core, "U-1", &[InList, Running])?;
        assert!(cases(&core, "kapel")?.is_empty(), "after {running}");
        moves(&mut core, "U-1", &[Stuck, InList])?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 start_refused {second}")]);
        note(&mut core, "center_decision", "kapel", "U-1", json!({}))?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 start_refused {second}")]);
        let mut event = draft_in("kapel", "center_decision", Role::Program, Some("U-1"), json!({}));
        event.cause = Some(second);
        core.record(event)?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_redirected_unit_with_no_status_record_opens_a_case_until_decided() -> R {
        let (_dir, mut core) = journal("no-status")?;
        let seq = note(&mut core, "view_redirected", "kapel", "U-1", json!({"id": "view-1"}))?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 redirected {seq}")]);
        note(&mut core, "center_decision", "kapel", "U-1", json!({}))?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn stuck_and_rolled_back_units_are_cases_in_plan_order() -> R {
        let (_dir, mut core) = journal("status")?;
        let stuck = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let path = [InList, Running, AtGate, InMergeQueue, Merged, RolledBack];
        let back = moves(&mut core, "U-2", &path)?;
        let want = [format!("U-2 rolled_back {back}"), format!("U-1 stuck {stuck}")];
        assert_eq!(cases(&core, "kapel")?, want);
        note(&mut core, "fix_unit_needed", "kapel", "U-2", json!({"fix": "U-2-fix"}))?;
        assert_eq!(cases(&core, "kapel")?, want[1..]);
        Ok(())
    }

    #[test]
    fn a_rolled_back_fix_without_a_later_fix_is_a_case() -> R {
        let (_dir, mut core) = journal("fix-back")?;
        let path = [InList, Running, AtGate, InMergeQueue, Merged, RolledBack];
        let first = moves(&mut core, "U-2", &path)?;
        note(&mut core, "fix_unit_needed", "kapel", "U-2", json!({"fix": "U-2-fix"}))?;
        assert!(cases(&core, "kapel")?.is_empty());
        let back = moves(&mut core, "U-2-fix", &path)?;
        let plan = parse_plan("wave=1\n[[unit]]\nid='U-2-fix'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n")
            .map_err(|e| format!("{e:?}"))?;
        let found = open_cases(core.events_after(0), "kapel", &plan);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].unit.as_str(), found[0].kind.name(), found[0].seq),
            ("U-2-fix", "rolled_back", back)
        );
        assert!(back > first);
        Ok(())
    }

    #[test]
    fn an_item_of_the_current_wave_without_units_is_uncomposed_until_decided() -> R {
        let (_dir, mut core) = journal("uncomposed")?;
        let text = "wave=2
item=[{id='A',title='t',wave=2},{id='B',title='t',wave=2,unclear=true},{id='C',title='t',wave=3},\
{id='D',title='t',wave=2},{id='E',title='t',wave=1}]
unit=[{id='U-1',item='D',title='t',what='w',files=[],size=1}]";
        let mut plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let found = |core: &Core, plan: &PlanFile| -> Vec<String> {
            let cases = open_cases(core.events_after(0), "kapel", plan).into_iter();
            cases
                .map(|c| format!("{} {} {}", c.unit, c.kind.name(), c.seq))
                .collect()
        };
        assert_eq!(found(&core, &plan), ["A uncomposed 0"]);
        note(&mut core, "wave_started", "kapel", "", json!({"wave": 2}))?;
        let added = note(
            &mut core,
            "plan_item_added",
            "kapel",
            "",
            json!({"id": "G", "title": "gap"}),
        )?;
        assert_eq!(found(&core, &plan), ["A uncomposed 0"]);
        plan.wave = 3;
        let reached = ["C uncomposed 0".to_string(), format!("G uncomposed {added}")];
        assert_eq!(found(&core, &plan), reached);
        let part = json!({"title": "t", "what": "w", "files": ["a.rs"], "size": 1, "check": "c"});
        let data = json!({"outcome": "compose", "ids": ["G-1"], "parts": [part]});
        note(&mut core, "center_decision", "kapel", "G", data)?;
        assert_eq!(found(&core, &plan), reached[..1]);
        let mut gave_up = draft_in("kapel", "center_gave_up", Role::Program, Some("C"), json!({}));
        gave_up.cause = Some(0);
        core.record(gave_up)?;
        assert!(found(&core, &plan).is_empty());
        Ok(())
    }

    #[test]
    fn a_rejection_does_not_hide_an_item_the_plan_holds_again() -> R {
        let (_dir, mut core) = journal("rejected")?;
        let plan = parse_plan("wave=1\nitem=[{id='A',title='t',wave=1}]").map_err(|e| format!("{e:?}"))?;
        let data = json!({"item": "A", "reason": "no parent"});
        note(&mut core, "plan_item_rejected", "kapel", "", data)?;
        let kept = open_cases(core.events_after(0), "kapel", &plan);
        assert_eq!(
            kept.iter().map(|c| (c.unit.as_str(), c.kind)).collect::<Vec<_>>(),
            [("A", CaseKind::Uncomposed)]
        );
        let gone = parse_plan("wave=1\n").map_err(|e| format!("{e:?}"))?;
        assert!(open_cases(core.events_after(0), "kapel", &gone).is_empty());
        Ok(())
    }

    #[test]
    fn two_projects_sharing_a_unit_id_do_not_mix_their_cases() -> R {
        let (_dir, mut core) = journal("two")?;
        moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        core.record(
            status_event_in("other", "U-1", None, InList, Role::Program, &proof).map_err(|e| format!("{e:?}"))?,
        )?;
        assert_eq!(cases(&core, "other")?, Vec::<String>::new());
        record_run_started(&mut core, "other", RunId(1), "U-1", "d")?;
        assert!(open_run(core.events_after(0), "kapel", "U-1").is_none());
        assert!(open_run(core.events_after(0), "other", "U-1").is_some());
        assert_eq!(cases(&core, "kapel")?.len(), 1);
        Ok(())
    }

    #[test]
    fn a_finished_run_is_a_failed_one_only_without_an_open_run() -> R {
        let (_dir, mut core) = journal("run")?;
        moves(&mut core, "U-1", &[InList, Running])?;
        assert!(cases(&core, "kapel")?.is_empty());
        for run in [RunId(1), RunId(2)] {
            record_run_started(&mut core, "kapel", run, "U-1", "d")?;
            assert!(cases(&core, "kapel")?.is_empty());
            record_run_finished(&mut core, "kapel", run, "U-1", Some("d"), RunOutcome::NoResult)?;
            let finished = core.next_seq()? - 1;
            assert_eq!(cases(&core, "kapel")?, [format!("U-1 run_failed {finished}")]);
        }
        let gate = moves(&mut core, "U-1", &[AtGate])?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 run_failed {gate}")]);
        record_run_started(&mut core, "kapel", RunId(3), "U-1", "d")?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_rework_on_its_way_is_no_failed_run_until_it_is_queued_refused_or_finished() -> R {
        let (_dir, mut core) = journal("rework")?;
        moves(&mut core, "U-1", &[InList, Running])?;
        record_run_started(&mut core, "kapel", RunId(1), "U-1", "d")?;
        record_run_finished(&mut core, "kapel", RunId(1), "U-1", Some("d"), RunOutcome::NoResult)?;
        moves(&mut core, "U-1", &[AtGate])?;
        for outcome in ["unclear", "rework"] {
            note(
                &mut core,
                "center_decision",
                "kapel",
                "U-1",
                json!({"outcome": outcome}),
            )?;
            moves(&mut core, "U-1", &[Running])?;
            assert!(cases(&core, "kapel")?.is_empty());
            moves(&mut core, "U-1", &[AtGate])?;
        }
        moves(&mut core, "U-1", &[Running])?;
        let refused = note(&mut core, "rework_refused", "kapel", "U-1", json!({"reason": "usage"}))?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 run_failed {refused}")]);
        Ok(())
    }

    #[test]
    fn a_queued_rework_that_ended_without_a_hand_in_is_a_failed_run() -> R {
        let (_dir, mut core) = journal("queued")?;
        moves(&mut core, "U-1", &[InList, Running, AtGate])?;
        note(
            &mut core,
            "center_decision",
            "kapel",
            "U-1",
            json!({"outcome": "rework"}),
        )?;
        moves(&mut core, "U-1", &[Running])?;
        record_run_queued(&mut core, "kapel", RunId(1), "U-1")?;
        record_run_finished(&mut core, "kapel", RunId(1), "U-1", Some("d"), RunOutcome::NoResult)?;
        assert_eq!(
            cases(&core, "kapel")?,
            [format!("U-1 run_failed {}", core.next_seq()? - 1)]
        );
        Ok(())
    }

    #[test]
    fn a_gate_waiting_for_a_missing_tool_opens_no_failed_run_case_until_the_answer() -> R {
        let (_dir, mut core) = journal("tool")?;
        moves(&mut core, "U-1", &[InList, Running])?;
        record_run_started(&mut core, "kapel", RunId(1), "U-1", "d")?;
        record_run_finished(&mut core, "kapel", RunId(1), "U-1", Some("d"), RunOutcome::NoResult)?;
        let gate = moves(&mut core, "U-1", &[AtGate])?;
        let miss = json!({"tool": "cargo-mutants"});
        // A miss of another unit or project does not hide the case.
        note(&mut core, "gate_tool_missing", "kapel", "U-2", miss.clone())?;
        note(&mut core, "gate_tool_missing", "other", "U-1", miss.clone())?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 run_failed {gate}")]);
        note(&mut core, "gate_tool_missing", "kapel", "U-1", miss)?;
        assert!(cases(&core, "kapel")?.is_empty());
        let answer = json!({"item_id": "tool/kapel/cargo-mutants"});
        note(&mut core, "inbox_item_answered", "kapel", "U-1", answer)?;
        note(&mut core, "gate_queued_again", "kapel", "U-1", json!({}))?;
        moves(&mut core, "U-1", &[Running])?;
        record_run_started(&mut core, "kapel", RunId(2), "U-1", "d")?;
        record_run_finished(&mut core, "kapel", RunId(2), "U-1", Some("d"), RunOutcome::NoResult)?;
        let back = moves(&mut core, "U-1", &[AtGate])?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 run_failed {back}")]);
        Ok(())
    }

    #[test]
    fn a_running_unit_whose_retry_is_queued_or_due_has_no_failed_run() -> R {
        let (_dir, mut core) = journal("retry")?;
        moves(&mut core, "U-1", &[InList, Running])?;
        let fail = |core: &mut Core, run| -> R<Vec<String>> {
            record_run_started(core, "kapel", run, "U-1", "d")?;
            record_run_finished(core, "kapel", run, "U-1", Some("d"), RunOutcome::NoResult)?;
            Ok(vec![format!("U-1 run_failed {}", core.next_seq()? - 1)])
        };
        record_run_queued(&mut core, "kapel", RunId(1), "U-1")?;
        let failed = fail(&mut core, RunId(1))?;
        assert_eq!(cases(&core, "kapel")?, failed);
        note(&mut core, "unit_orphaned", "other", "U-1", json!({}))?;
        note(&mut core, "unit_orphaned", "kapel", "U-2", json!({}))?;
        assert_eq!(cases(&core, "kapel")?, failed);
        note(&mut core, "unit_orphaned", "kapel", "U-1", json!({}))?;
        assert!(cases(&core, "kapel")?.is_empty());
        record_run_queued(&mut core, "kapel", RunId(2), "U-1")?;
        assert!(cases(&core, "kapel")?.is_empty());
        let failed = fail(&mut core, RunId(2))?;
        assert_eq!(cases(&core, "kapel")?, failed);
        // A queued run alone, with nothing orphaned since, also holds the case back.
        record_run_queued(&mut core, "kapel", RunId(3), "U-1")?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_case_is_handled_only_by_a_matching_center_event() -> R {
        let (_dir, mut core) = journal("handled")?;
        let first = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        for kind in ["center_decision", "center_gave_up"] {
            let seq = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
            let open = [format!("U-1 stuck {seq}")];
            for (event_kind, project, unit, cause, handles) in [
                ("note", "kapel", "U-1", Some(seq), false),
                (kind, "other", "U-1", Some(seq), false),
                (kind, "kapel", "U-2", Some(seq), false),
                (kind, "kapel", "U-1", Some(first), false),
                (kind, "kapel", "U-1", Some(seq), true),
            ] {
                let mut event = draft_in("kapel", event_kind, Role::Program, Some(unit), json!({}));
                (event.project, event.cause) = (project.to_string(), cause);
                core.record(event)?;
                let want: &[String] = if handles { &[] } else { &open };
                assert_eq!(cases(&core, "kapel")?, want, "{event_kind} {project} {unit} {cause:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_give_up_for_a_busy_central_session_does_not_close_a_case() -> R {
        let busy = json!({"reason": "central session 7 is still open"});
        let other = json!({"reason": "the analysis failed"});
        let give_up = |core: &mut Core, cause: u64, data: &Value| -> R {
            let mut event = draft_in("kapel", "center_gave_up", Role::Program, Some("U-1"), data.clone());
            event.cause = Some(cause);
            core.record(event)?;
            Ok(())
        };
        for (name, stuck) in [("stuck", true), ("failed", false)] {
            let (_dir, mut core) = journal(name)?;
            let (seq, kind) = if stuck {
                (moves(&mut core, "U-1", &[InList, Running, Stuck])?, "stuck")
            } else {
                moves(&mut core, "U-1", &[InList, Running])?;
                record_run_started(&mut core, "kapel", RunId(1), "U-1", "d")?;
                record_run_finished(&mut core, "kapel", RunId(1), "U-1", Some("d"), RunOutcome::NoResult)?;
                (core.next_seq()? - 1, "run_failed")
            };
            give_up(&mut core, seq, &busy)?;
            assert_eq!(cases(&core, "kapel")?, [format!("U-1 {kind} {seq}")], "{name}");
            give_up(&mut core, seq, &other)?;
            assert!(cases(&core, "kapel")?.is_empty(), "{name}");
        }
        let (_dir, mut core) = journal("answered")?;
        moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let release = json!({"unit_to_release": "U-1"});
        note(&mut core, "unit_held", "kapel", "U-1", json!({}))?;
        let answer = note(&mut core, "inbox_item_answered", "kapel", "", release)?;
        give_up(&mut core, answer, &busy)?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 answered {answer}")]);
        Ok(())
    }

    #[test]
    fn a_question_comes_before_the_status_case_until_handled_or_its_session_ends() -> R {
        let (_dir, mut core) = journal("question")?;
        let stuck = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let stuck = [format!("U-1 stuck {stuck}")];
        let ask = |core: &mut Core, session: &str| {
            let data = json!({"session": session, "questions": []});
            note(core, "executor_question", "kapel", "U-1", data)
        };
        note(&mut core, "executor_question", "other", "U-1", json!({"session": "1"}))?;
        assert_eq!(cases(&core, "kapel")?, stuck);
        let first = ask(&mut core, "1")?;
        let second = ask(&mut core, "2")?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 question {first}")]);
        for (kind, project, session) in [
            ("session_result", "other", "1"),
            ("session_result", "kapel", "3"),
            ("session_init", "kapel", "1"),
        ] {
            let mut event = draft_in("kapel", kind, Role::Executor, Some("U-1"), json!({}));
            (event.project, event.who.session) = (project.to_string(), Some(session.to_string()));
            core.record(event)?;
            assert_eq!(cases(&core, "kapel")?, [format!("U-1 question {first}")]);
        }
        for kind in SESSION_ENDS {
            let asked = ask(&mut core, kind)?;
            let mut end = draft_in("kapel", kind, Role::Program, Some("U-1"), json!({}));
            end.who.session = Some(kind.to_string());
            assert!(questions(core.events_after(0), "kapel", "U-1").any(|c| c.seq == asked));
            core.record(end)?;
            assert!(!questions(core.events_after(0), "kapel", "U-1").any(|c| c.seq == asked));
        }
        for (kind, seq, next) in [
            ("center_decision", first, vec![format!("U-1 question {second}")]),
            ("center_gave_up", second, stuck.to_vec()),
        ] {
            let mut event = draft_in("kapel", kind, Role::Program, Some("U-1"), json!({}));
            event.cause = Some(seq);
            core.record(event)?;
            assert_eq!(cases(&core, "kapel")?, next);
        }
        Ok(())
    }

    #[test]
    fn the_first_request_of_a_tool_under_no_rule_is_a_case_after_the_others() -> R {
        let (_dir, mut core) = journal("norule")?;
        let ask = |core: &mut Core, project, unit, tool| {
            note(core, "permission_no_rule", project, unit, json!({"tool": tool}))
        };
        ask(&mut core, "other", "U-1", "Read")?;
        ask(&mut core, "kapel", "U-9", "Read")?;
        let read = ask(&mut core, "kapel", "U-1", "Read")?;
        ask(&mut core, "kapel", "U-2", "Read")?;
        let web = ask(&mut core, "kapel", "U-1", "Web")?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 no_rule {read}")]);
        let stuck = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 stuck {stuck}")]);
        let rest = [
            vec![format!("U-1 no_rule {read}")],
            vec![format!("U-1 no_rule {web}")],
            vec![],
        ];
        for (kind, cause, want) in [
            ("center_gave_up", stuck, &rest[0]),
            ("center_decision", read, &rest[1]),
            ("center_gave_up", web, &rest[2]),
        ] {
            let mut event = draft_in("kapel", kind, Role::Program, Some("U-1"), json!({}));
            event.cause = Some(cause);
            core.record(event)?;
            assert_eq!(&cases(&core, "kapel")?, want);
        }
        Ok(())
    }

    #[test]
    fn a_blocked_merge_is_a_case_until_the_unit_moves_on() -> R {
        let (_dir, mut core) = journal("blocked")?;
        moves(&mut core, "U-1", &[InList, Running, AtGate])?;
        note(&mut core, "merge_blocked", "kapel", "U-1", json!({}))?;
        moves(&mut core, "U-1", &[InMergeQueue])?;
        note(&mut core, "merge_blocked", "other", "U-1", json!({}))?;
        note(&mut core, "merge_blocked", "kapel", "U-2", json!({}))?;
        assert!(cases(&core, "kapel")?.is_empty());
        for _ in 0..2 {
            let seq = note(&mut core, "merge_blocked", "kapel", "U-1", json!({}))?;
            assert_eq!(cases(&core, "kapel")?, [format!("U-1 merge_blocked {seq}")]);
        }
        moves(&mut core, "U-1", &[Merged])?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_merge_held_by_a_dirty_checkout_is_no_case() -> R {
        let (_dir, mut core) = journal("dirty")?;
        moves(&mut core, "U-1", &[InList, Running, AtGate, InMergeQueue])?;
        let dirty = json!({"reason": "dirty checkout", "files": ["a.rs"]});
        note(&mut core, "merge_blocked", "kapel", "U-1", dirty.clone())?;
        assert!(cases(&core, "kapel")?.is_empty());
        let other = note(
            &mut core,
            "merge_blocked",
            "kapel",
            "U-1",
            json!({"reason": "conflict"}),
        )?;
        let open = [format!("U-1 merge_blocked {other}")];
        assert_eq!(cases(&core, "kapel")?, open);
        note(&mut core, "merge_blocked", "kapel", "U-1", dirty)?;
        assert_eq!(cases(&core, "kapel")?, open);
        Ok(())
    }

    #[test]
    fn an_asked_unit_waits_then_is_answered_until_the_next_decision() -> R {
        let (_dir, mut core) = journal("asked")?;
        let stuck = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let (stuck, ask) = ([format!("U-1 stuck {stuck}")], json!({"outcome": "ask"}));
        let release = |unit: &str| json!({"unit_to_release": unit});
        note(&mut core, "inbox_item_answered", "kapel", "U-1", release("U-1"))?;
        note(&mut core, "center_decision", "other", "U-1", ask.clone())?;
        assert_eq!(cases(&core, "kapel")?, stuck);
        note(&mut core, "center_decision", "kapel", "U-1", ask.clone())?;
        note(&mut core, "inbox_item_answered", "kapel", "U-1", release("U-2"))?;
        assert!(cases(&core, "kapel")?.is_empty());
        let answer = note(&mut core, "inbox_item_answered", "kapel", "U-1", release("U-1"))?;
        note(&mut core, "center_decision", "other", "U-1", json!({}))?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 answered {answer}")]);
        let mut gave_up = draft_in("kapel", "center_gave_up", Role::Program, Some("U-1"), json!({}));
        gave_up.cause = Some(answer);
        core.record(gave_up)?;
        assert!(cases(&core, "kapel")?.is_empty());
        note(
            &mut core,
            "center_decision",
            "kapel",
            "U-1",
            json!({"outcome": "rework"}),
        )?;
        assert_eq!(cases(&core, "kapel")?, stuck);
        note(&mut core, "center_decision", "kapel", "U-1", ask)?;
        note(&mut core, "inbox_item_answered", "kapel", "U-1", release("U-1"))?;
        moves(&mut core, "U-1", &[InList, Running, AtGate, InMergeQueue, Merged])?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_withdrawn_question_gives_the_unit_back_until_the_next_decision() -> R {
        let (_dir, mut core) = journal("withdrawn")?;
        let stuck = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let ask = json!({"outcome": "ask", "item_id": "center-1"});
        note(&mut core, "center_decision", "kapel", "U-1", ask.clone())?;
        let item = |id: &str| json!({"item_id": id});
        note(&mut core, "inbox_item_withdrawn", "kapel", "U-1", item("center-2"))?;
        note(&mut core, "inbox_item_withdrawn", "other", "U-1", item("center-1"))?;
        assert!(cases(&core, "kapel")?.is_empty());
        let back = note(&mut core, "inbox_item_withdrawn", "kapel", "U-1", item("center-1"))?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 stuck {back}")]);
        let rework = json!({"outcome": "rework"});
        note(&mut core, "center_decision", "kapel", "U-1", rework)?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 stuck {stuck}")]);

        // A unit that is not stuck gets the kind of the case that asked.
        let case = called(&mut core, "U-2", "run_failed")?;
        let ask = json!({"outcome": "ask", "item_id": "center-3"});
        let mut asked = draft_in("kapel", "center_decision", Role::Center, Some("U-2"), ask);
        asked.cause = Some(case);
        core.record(asked)?;
        let back = note(&mut core, "inbox_item_withdrawn", "kapel", "U-2", item("center-3"))?;
        let open = cases(&core, "kapel")?;
        assert_eq!(open[0], format!("U-2 run_failed {back}"));
        moves(&mut core, "U-2", &[AtGate, InMergeQueue, Merged])?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 stuck {stuck}")]);
        Ok(())
    }

    #[test]
    fn a_withdrawal_of_a_fresh_run_leaves_the_unit_in_the_list() -> R {
        let (_dir, mut core) = journal("freshwithdrawn")?;
        let case = called(&mut core, "U-1", "stuck")?;
        moves(&mut core, "U-1", &[Stuck])?;
        let ask = json!({"outcome": "ask", "item_id": "center-1"});
        let mut asked = draft_in("kapel", "center_decision", Role::Center, Some("U-1"), ask);
        asked.cause = Some(case);
        core.record(asked)?;
        moves(&mut core, "U-1", &[InList])?;
        let item = json!({"item_id": "center-1"});
        note(&mut core, "inbox_item_withdrawn", "kapel", "U-1", item)?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_held_unit_is_stuck_until_the_answer_and_then_answered_until_decided() -> R {
        let (_dir, mut core) = journal("held")?;
        let stuck = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let stuck = [format!("U-1 stuck {stuck}")];
        let release = json!({"unit_to_release": "U-1"});
        note(&mut core, "inbox_item_answered", "kapel", "", release.clone())?;
        note(&mut core, "unit_held", "kapel", "U-1", json!({}))?;
        assert_eq!(cases(&core, "kapel")?, stuck);
        let answer = note(&mut core, "inbox_item_answered", "kapel", "", release.clone())?;
        assert_eq!(cases(&core, "kapel")?, [format!("U-1 answered {answer}")]);
        note(
            &mut core,
            "center_decision",
            "kapel",
            "U-1",
            json!({"outcome": "rework"}),
        )?;
        assert_eq!(cases(&core, "kapel")?, stuck);
        note(&mut core, "unit_held", "kapel", "U-1", json!({}))?;
        note(&mut core, "inbox_item_answered", "kapel", "", release)?;
        moves(&mut core, "U-1", &[InList, Running, AtGate, InMergeQueue, Merged])?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn each_declined_version_is_a_case_until_decided_or_given_up() -> R {
        let (_dir, mut core) = journal("declined")?;
        let data = json!({"version": "1.2.0", "reason": "slow"});
        let first = note(&mut core, "version_declined", "kapel", "", data.clone())?;
        let second = note(&mut core, "version_declined", "kapel", "", data)?;
        let both = [first, second].map(|seq| format!("version:1.2.0 declined_version {seq}"));
        assert_eq!(cases(&core, "kapel")?, both);
        assert!(cases(&core, "other")?.is_empty());
        for (kind, cause, left) in [("center_decision", first, &both[1..]), ("center_gave_up", second, &[])] {
            let mut event = draft_in("kapel", kind, Role::Program, Some("version:1.2.0"), json!({}));
            event.cause = Some(cause);
            core.record(event)?;
            assert_eq!(cases(&core, "kapel")?, left);
        }
        Ok(())
    }

    #[test]
    fn a_version_released_after_its_decline_opens_no_case_and_a_decided_one_stays_out() -> R {
        let (_dir, mut core) = journal("declined-released")?;
        let data = json!({"version": "1.2.0"});
        note(&mut core, "version_declined", "kapel", "", data.clone())?;
        note(&mut core, "version_released", "kapel", "", data.clone())?;
        assert!(cases(&core, "kapel")?.is_empty());
        let again = note(&mut core, "version_declined", "kapel", "", data.clone())?;
        assert_eq!(
            cases(&core, "kapel")?,
            [format!("version:1.2.0 declined_version {again}")]
        );
        let other = note(&mut core, "version_declined", "kapel", "", json!({"version": "1.3.0"}))?;
        note(&mut core, "version_released", "other", "", json!({"version": "1.3.0"}))?;
        let mut event = draft_in(
            "kapel",
            "center_decision",
            Role::Program,
            Some("version:1.3.0"),
            json!({}),
        );
        event.cause = Some(other);
        core.record(event)?;
        note(&mut core, "version_released", "kapel", "", data)?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn only_a_release_of_the_same_project_and_version_closes_a_declined_case() -> R {
        let (_dir, mut core) = journal("declined-same-release")?;
        let data = json!({"version": "1.3.0"});
        let declined = note(&mut core, "version_declined", "kapel", "", data.clone())?;
        let open = [format!("version:1.3.0 declined_version {declined}")];
        note(&mut core, "version_released", "other", "", data.clone())?;
        assert_eq!(cases(&core, "kapel")?, open);
        note(&mut core, "version_released", "kapel", "", json!({"version": "1.4.0"}))?;
        assert_eq!(cases(&core, "kapel")?, open);
        note(&mut core, "version_released", "kapel", "", data)?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn finished_code_of_a_view_impact_is_a_case_until_the_center_decides() -> R {
        let (_dir, mut core) = journal("view_finished")?;
        let none = json!({"id": "view-1", "finished_code": []});
        note(&mut core, "view_impact", "kapel", "", none)?;
        assert!(cases(&core, "kapel")?.is_empty());
        let data = json!({"id": "view-2", "finished_code": ["U-1"]});
        let seq = note(&mut core, "view_impact", "kapel", "", data)?;
        let open = format!("view:view-2 view_finished {seq}");
        assert_eq!(cases(&core, "kapel")?, [open]);
        assert!(cases(&core, "other")?.is_empty());
        for cause in [seq + 1, seq] {
            let mut event = draft_in(
                "kapel",
                "center_decision",
                Role::Program,
                Some("view:view-2"),
                json!({}),
            );
            event.cause = Some(cause);
            core.record(event)?;
            assert_eq!(cases(&core, "kapel")?.len(), usize::from(cause != seq));
        }
        Ok(())
    }

    #[test]
    fn a_refused_rebaseline_review_is_a_case_until_the_center_decides() -> R {
        let (_dir, mut core) = journal("rebaseline")?;
        let data = json!({"requirements_sha256": "abc123", "review": "R-028 is vague"});
        let seq = note(&mut core, "rebaseline_refused", "kapel", "", data)?;
        let open = format!("rebaseline:abc123 rebaseline_refused {seq}");
        assert_eq!(cases(&core, "kapel")?, [open]);
        assert!(cases(&core, "other")?.is_empty());
        let mut event = draft_in(
            "kapel",
            "center_decision",
            Role::Program,
            Some("rebaseline:abc123"),
            json!({}),
        );
        event.cause = Some(seq);
        core.record(event)?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_refused_counter_signal_is_a_case_until_handled() -> R {
        let (_dir, mut core) = journal("refused")?;
        let done = json!({"counter": "c0", "result": "done"});
        note(&mut core, "counter_reached", "kapel", "c0", done)?;
        assert!(cases(&core, "kapel")?.is_empty());
        let refused = json!({"counter": "c1", "result": "refused: no rule"});
        let seq = note(&mut core, "counter_reached", "kapel", "c1", refused)?;
        assert_eq!(cases(&core, "kapel")?, [format!("c1 counter_refused {seq}")]);
        assert!(cases(&core, "other")?.is_empty());
        let mut event = draft_in("kapel", "center_decision", Role::Program, Some("c1"), json!({}));
        event.cause = Some(seq);
        core.record(event)?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_held_spot_is_one_case_until_its_item_is_in_the_view_or_the_center_decided() -> R {
        let (_dir, mut core) = journal("safetynet")?;
        let spot = json!({"spot": "a.rs"});
        let first = note(&mut core, SAFETY_NET_HELD, "kapel", "U-1", spot.clone())?;
        note(&mut core, SAFETY_NET_HELD, "kapel", "U-2", spot)?;
        let other = note(&mut core, SAFETY_NET_HELD, "kapel", "U-2", json!({"spot": "b.rs"}))?;
        let both = [format!("a.rs safety_net {first}"), format!("b.rs safety_net {other}")];
        assert_eq!(cases(&core, "kapel")?, both);
        assert!(cases(&core, "other")?.is_empty());
        let item = json!({"id": "S", "title": "Safety net: a.rs"});
        note(&mut core, "plan_item_added", "kapel", "", item)?;
        assert_eq!(cases(&core, "kapel")?, both[1..]);
        let mut decided = draft_in("kapel", "center_decision", Role::Program, Some("b.rs"), json!({}));
        decided.cause = Some(other);
        core.record(decided)?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_given_up_held_case_is_open_again_until_the_third_give_up() -> R {
        let text = "wave=1\nunit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,check='cargo test'}]";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        for kind in [CaseKind::SafetyNet, CaseKind::GiveOutRefused] {
            let (_dir, mut core) = journal(kind.name())?;
            moves(&mut core, "U-1", &[InList])?;
            let (unit, seq) = match kind {
                CaseKind::SafetyNet => (
                    "a.rs",
                    note(&mut core, SAFETY_NET_HELD, "kapel", "U-1", json!({"spot": "a.rs"}))?,
                ),
                _ => {
                    let data = json!({"conditions": ["size"], "reasons": ["why size"]});
                    ("U-1", note(&mut core, "give_out_refused", "kapel", "U-1", data)?)
                }
            };
            let case = Case {
                unit: unit.to_string(),
                kind,
                seq,
            };
            let open = |core: &Core| open_cases(core.events_after(0), "kapel", &plan);
            let spent = |core: &Core| exhausted_cases(core.events_after(0), "kapel", &plan);
            for given_up in 0..3 {
                assert_eq!(open(&core), std::slice::from_ref(&case), "{kind:?} {given_up}");
                assert!(spent(&core).is_empty(), "{kind:?} {given_up}");
                let mut event = draft_in("kapel", "center_gave_up", Role::Program, Some(unit), json!({}));
                event.cause = Some(seq);
                core.record(event)?;
            }
            assert!(open(&core).is_empty(), "{kind:?}");
            assert_eq!(spent(&core), std::slice::from_ref(&case), "{kind:?}");
            let mut event = draft_in("kapel", "center_decision", Role::Program, Some(unit), json!({}));
            event.cause = Some(seq);
            core.record(event)?;
            assert!(spent(&core).is_empty(), "{kind:?}");
        }
        Ok(())
    }

    #[test]
    fn an_answered_case_of_a_unit_that_waits_for_an_answer_is_open_again_until_the_third_give_up() -> R {
        let (_dir, mut core) = journal("waits-answer")?;
        moves(&mut core, "U-1", &[InList, Running, WaitsAnswer])?;
        note(&mut core, "center_decision", "kapel", "U-1", json!({"outcome": "ask"}))?;
        let answer = note(
            &mut core,
            "inbox_item_answered",
            "kapel",
            "",
            json!({"unit_to_release": "U-1"}),
        )?;
        let open = [format!("U-1 answered {answer}")];
        for given_up in 0..3 {
            assert_eq!(cases(&core, "kapel")?, open, "{given_up}");
            let mut event = draft_in("kapel", "center_gave_up", Role::Program, Some("U-1"), json!({}));
            event.cause = Some(answer);
            core.record(event)?;
        }
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_center_decision_after_a_give_up_closes_a_held_case_for_good() -> R {
        let (_dir, mut core) = journal("decided-after")?;
        let spot = note(&mut core, SAFETY_NET_HELD, "kapel", "U-1", json!({"spot": "a.rs"}))?;
        let mut gave_up = draft_in("kapel", "center_gave_up", Role::Program, Some("a.rs"), json!({}));
        gave_up.cause = Some(spot);
        core.record(gave_up)?;
        assert_eq!(cases(&core, "kapel")?, [format!("a.rs safety_net {spot}")]);
        let mut decided = draft_in("kapel", "center_decision", Role::Program, Some("a.rs"), json!({}));
        decided.cause = Some(spot);
        core.record(decided)?;
        assert!(cases(&core, "kapel")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_unit_behind_a_dropped_or_deferred_dependency_is_one_case_per_event() -> R {
        let (_dir, mut core) = journal("dependency")?;
        let text = "wave=1
item=[{id='P',title='t',wave=1},{id='Q',title='t',wave=1}]
unit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,deps=['U-2','U-3']},\
{id='U-2',item='P',title='t',what='w',files=[],size=1},{id='U-3',item='Q',title='t',what='w',files=[],size=1}]";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let found = |core: &Core| open_cases(core.events_after(0), "kapel", &plan);
        let behind = |seq| Case {
            unit: "U-1".to_string(),
            kind: CaseKind::DependencyDropped,
            seq,
        };
        // The units of Q and P are all composed, so no other case is open.
        assert!(found(&core).is_empty());
        let gone = json!({"status": UnitStatus::Dropped});
        let dropped = note(&mut core, STATUS_KIND, "kapel", "U-2", gone)?;
        let deferred = json!({"item": "Q", "outcome": "defer"});
        let deferred = note(&mut core, "item_outcome", "kapel", "", deferred)?;
        for (seq, dep) in [(dropped, "U-2"), (deferred, "U-3")] {
            let case = behind(seq);
            assert_eq!(found(&core), std::slice::from_ref(&case));
            let facts = case_prompt(core.events_after(0), "kapel", &plan, &case, &[], "/code");
            let want = format!("Unit U-1 waits for {dep}, which is dropped or deferred");
            assert!(facts.contains(&want), "{facts}");
            assert!(facts.contains("undepend first"), "{facts}");
            let mut decided = draft_in("kapel", "center_decision", Role::Center, Some("U-1"), json!({}));
            decided.cause = Some(seq);
            core.record(decided)?;
        }
        assert!(found(&core).is_empty());
        let again = json!({"item": "Q", "outcome": "defer"});
        let again = note(&mut core, "item_outcome", "kapel", "", again)?;
        assert_eq!(found(&core), [behind(again)]);
        moves(&mut core, "U-1", &[InList, Running])?;
        assert!(found(&core).is_empty());
        // A dependency that already runs will finish, though its item is deferred.
        let (_dir, mut core) = journal("dependency-running")?;
        moves(&mut core, "U-3", &[InList, Running])?;
        let late = json!({"item": "Q", "outcome": "defer"});
        note(&mut core, "item_outcome", "kapel", "", late)?;
        assert!(found(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_unit_behind_a_dropped_unit_is_ready_after_the_undepend_and_no_second_case_opens() -> R {
        let (_dir, mut core) = journal("undepend-ready")?;
        let text = "wave=1
unit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,deps=['U-2']},\
{id='U-2',item='P',title='t',what='w',files=[],size=1}]";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        moves(&mut core, "U-1", &[InList])?;
        let gone = json!({"status": UnitStatus::Dropped});
        note(&mut core, STATUS_KIND, "kapel", "U-2", gone)?;
        let open = open_cases(core.events_after(0), "kapel", &plan);
        assert_eq!(open.len(), 1);
        let ready = |core: &Core| {
            let view = with_cuts(&plan, core.events_after(0), "kapel");
            let listed = crate::pick::statuses(core, "kapel");
            let ready = kapel_plan::ready_units(&view, &listed);
            ready.iter().map(|id| id.to_string()).collect::<Vec<_>>()
        };
        assert!(ready(&core).is_empty());
        let deps = ["U-2".to_string()];
        crate::centerwait::apply_undepend(&mut core, "kapel", "s-1", &plan, &open[0], &deps, "gone")
            .map_err(|e| format!("{e:?}"))?;
        assert_eq!(ready(&core), ["U-1"]);
        assert!(open_cases(core.events_after(0), "kapel", &plan).is_empty());
        Ok(())
    }

    #[test]
    fn an_unknown_dependency_or_a_cycle_is_a_case_but_a_cut_dependency_is_not() -> R {
        let (_dir, mut core) = journal("dependency-unknown")?;
        let text = "wave=1
unit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,deps=['U-9']},\
{id='U-2',item='P',title='t',what='w',files=[],size=1,deps=['U-3']},\
{id='U-3',item='P',title='t',what='w',files=[],size=1,deps=['U-2']},\
{id='U-4',item='P',title='t',what='w',files=[],size=1,deps=['U-5']},\
{id='U-5',item='P',title='t',what='w',files=[],size=1}]";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let part = json!({"title": "t", "what": "w", "files": [], "size": 1, "check": "c"});
        let cut = json!({"outcome": "cut", "ids": ["U-5-1"], "parts": [part]});
        note(&mut core, "center_decision", "kapel", "U-5", cut)?;
        let found = open_cases(core.events_after(0), "kapel", &plan);
        let units: Vec<&str> = found.iter().map(|c| c.unit.as_str()).collect();
        assert_eq!(units, ["U-1", "U-2", "U-3"]);
        let facts = [
            "U-9: unknown dependency",
            "U-3: dependency cycle",
            "U-2: dependency cycle",
        ];
        for (case, fact) in found.iter().zip(facts) {
            assert_eq!(case.kind, CaseKind::DependencyDropped);
            let prompt = case_prompt(core.events_after(0), "kapel", &plan, case, &[], "/code");
            assert!(prompt.contains(fact), "{prompt}");
        }
        // A cycle through a unit that already runs will end.
        moves(&mut core, "U-3", &[InList, Running])?;
        let left = open_cases(core.events_after(0), "kapel", &plan);
        assert!(left.iter().all(|c| c.unit == "U-1"), "{left:?}");
        Ok(())
    }

    #[test]
    fn each_new_unknown_dependency_is_a_new_case() -> R {
        let (_dir, mut core) = journal("dependency-second")?;
        let plan = |deps: &str, title: &str| {
            let unit = format!("id='U-1',item='P',title='{title}',what='w',files=[],size=1,deps=[{deps}]");
            parse_plan(&format!("wave=1\nunit=[{{{unit}}}]")).map_err(|e| format!("{e:?}"))
        };
        for (deps, dep) in [("'U-9'", "U-9"), ("'U-9','U-8'", "U-8")] {
            let changed = plan(deps, "t")?;
            record_plan_file(&mut core, "kapel", &changed)?;
            let found = open_cases(core.events_after(0), "kapel", &changed);
            let [case] = found.as_slice() else {
                return Err(format!("{dep}: {found:?}").into());
            };
            let prompt = case_prompt(core.events_after(0), "kapel", &changed, case, &[], "/code");
            assert!(prompt.contains(&format!("{dep}: unknown dependency")), "{prompt}");
            let mut decided = draft_in("kapel", "center_decision", Role::Center, Some("U-1"), json!({}));
            decided.cause = Some(case.seq);
            core.record(decided)?;
            // Another change of the entry does not make the dependency new.
            let retitled = plan(deps, "other")?;
            record_plan_file(&mut core, "kapel", &retitled)?;
            assert_eq!(open_cases(core.events_after(0), "kapel", &retitled), []);
        }
        Ok(())
    }

    #[test]
    fn a_unit_refused_for_a_fixed_condition_is_one_case_per_set_and_can_be_cut() -> R {
        let (_dir, mut core) = journal("giveout")?;
        let text = "wave=1\nunit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,check='cargo test'}]";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let found = |core: &Core| open_cases(core.events_after(0), "kapel", &plan);
        let refuse = |core: &mut Core, conditions: &[&str]| {
            let reasons: Vec<String> = conditions.iter().map(|c| format!("why {c}")).collect();
            let data = json!({"conditions": conditions, "reasons": reasons});
            note(core, "give_out_refused", "kapel", "U-1", data)
        };
        let decide = |core: &mut Core, seq| -> R {
            let mut event = draft_in("kapel", "center_decision", Role::Center, Some("U-1"), json!({}));
            event.cause = Some(seq);
            core.record(event)?;
            Ok(())
        };
        moves(&mut core, "U-1", &[InList])?;
        refuse(&mut core, &["own_base", "unclear", "env_version"])?;
        assert!(found(&core).is_empty());
        let size = refuse(&mut core, &["size", "own_base"])?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::GiveOutRefused,
            seq: size,
        };
        assert_eq!(found(&core), std::slice::from_ref(&case));
        let facts = case_prompt(core.events_after(0), "kapel", &plan, &case, &[], "/code");
        assert!(facts.contains("size: why size\n"), "{facts}");
        assert!(facts.contains("cut, withdraw or ask"), "{facts}");
        assert!(!facts.contains("why own_base"), "{facts}");
        decide(&mut core, size)?;
        refuse(&mut core, &["size", "unclear"])?;
        assert!(found(&core).is_empty());
        let more = refuse(&mut core, &["size", "file_list"])?;
        assert_eq!(
            found(&core),
            [Case {
                seq: more,
                ..case.clone()
            }]
        );
        let part = json!({"title": "t", "what": "w", "files": ["a.rs"], "size": 1, "check": ""});
        let parts: Vec<Part> = serde_json::from_value(json!([part, part]))?;
        let case = Case { seq: more, ..case };
        apply_cut(&mut core, "kapel", "s", &plan, &case, "too big", &parts).map_err(|e| format!("{e:?}"))?;
        assert!(found(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_lifted_refusal_opens_no_case_and_the_facts_give_the_latest_reasons() -> R {
        let (_dir, mut core) = journal("giveout-lifted")?;
        let plan = |size: u32, parent: &str| {
            let item = format!("item=[{{id='P',title='t',wave=1,parent=[{parent}]}}]");
            let unit = format!("id='U-1',item='P',title='t',what='w',files=['a'],size={size},check='c'");
            parse_plan(&format!("wave=1\n{item}\nunit=[{{{unit}}}]")).map_err(|e| format!("{e:?}"))
        };
        moves(&mut core, "U-1", &[InList])?;
        let big = plan(5000, "'R-1'")?;
        record_plan_file(&mut core, "kapel", &big)?;
        let both = ["size", "requirement_link"];
        let data = json!({"conditions": both, "reasons": ["old size", "old link"]});
        note(&mut core, "give_out_refused", "kapel", "U-1", data)?;
        let data = json!({"conditions": both, "reasons": ["new size", "new link"]});
        note(&mut core, "give_out_refused", "kapel", "U-1", data)?;
        let found = open_cases(core.events_after(0), "kapel", &big);
        let [case] = found.as_slice() else {
            return Err(format!("{found:?}").into());
        };
        let facts = case_prompt(core.events_after(0), "kapel", &big, case, &[], "/code");
        assert!(facts.contains("size: new size\n"), "{facts}");
        assert!(!facts.contains("old size"), "{facts}");
        // One condition lifted, the other not: the case stays. Both lifted: no case.
        for (size, parent, open) in [(1, "'R-1'", 1), (5000, "'R-2'", 1), (1, "'R-2'", 0)] {
            let fixed = plan(size, parent)?;
            record_plan_file(&mut core, "kapel", &fixed)?;
            let found = open_cases(core.events_after(0), "kapel", &fixed);
            assert_eq!(found.len(), open, "{size} {parent}");
        }
        Ok(())
    }

    #[test]
    fn dead_deps_reads_one_shared_state_for_all_units_of_a_big_plan() -> R {
        let (_dir, mut core) = journal("shared-state")?;
        let mut text = String::from("wave=1\nitem=[{id='P',title='t',wave=1}]\nunit=[");
        for n in 0..400 {
            let deps = if n == 0 { "" } else { "'U-0'" };
            text += &format!("{{id='U-{n}',item='P',title='t',what='w',files=[],size=1,deps=[{deps}]}},");
        }
        let plan = parse_plan(&(text + "]")).map_err(|e| format!("{e:?}"))?;
        let gone = json!({"status": UnitStatus::Dropped});
        let dropped = note(&mut core, STATUS_KIND, "kapel", "U-0", gone)?;
        for n in 0..3000 {
            note(&mut core, "noise", "kapel", "U-1", json!({"n": n}))?;
        }
        let events = core.events_after(0);
        let state = State::from_events(events);
        for unit in &plan.units {
            let found = dead_deps(&state, events, "kapel", &plan, &unit.id);
            let want = if unit.id == "U-0" {
                vec![]
            } else {
                vec![("U-0".to_string(), dropped, "dropped or deferred")]
            };
            assert_eq!(found, want, "{}", unit.id);
        }
        Ok(())
    }

    #[test]
    fn a_case_kind_is_read_back_from_its_name() {
        for kind in CaseKind::ALL {
            assert_eq!(CaseKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(CaseKind::from_name("no_such_kind"), None);
    }

    #[test]
    fn a_hold_marked_as_a_give_up_does_not_reopen_a_stuck_case() -> R {
        let (_dir, mut core) = journal("marker")?;
        let seq = moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq,
        };
        let held = |core: &Core| {
            reopens(
                core.events_after(0),
                &State::shared(core.events_after(0)),
                "kapel",
                &case,
            )
        };
        note(
            &mut core,
            "unit_held",
            "kapel",
            "U-1",
            json!({"reason": "center_gave_up"}),
        )?;
        assert!(!held(&core));
        note(&mut core, "unit_held", "kapel", "U-1", json!({"reason": "other"}))?;
        assert!(held(&core));
        Ok(())
    }

    /// A unit that a failed review sent to running, its case, and the center's call for it; gives the case seq.
    fn called(core: &mut Core, unit: &str, kind: &str) -> R<u64> {
        moves(core, unit, &[InList, Running])?;
        let case = note(core, "review_failed", "kapel", unit, json!({}))?;
        let mut event = draft_in(
            "kapel",
            "center_called",
            Role::Program,
            Some(unit),
            json!({"case": kind}),
        );
        event.cause = Some(case);
        core.record(event)?;
        Ok(case)
    }

    fn gave_up_on(core: &mut Core, unit: &str, cause: u64, reason: &str) -> R {
        let mut event = draft_in(
            "kapel",
            "center_gave_up",
            Role::Program,
            Some(unit),
            json!({"reason": reason}),
        );
        event.cause = Some(cause);
        core.record(event)?;
        Ok(())
    }

    fn silent(core: &Core) -> R<Vec<(CaseKind, String)>> {
        let text = "wave=1\nunit=[{id='U-1',item='P',title='t',what='w',files=[],size=1,check='cargo test'}]";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let found = silent_give_ups(core.events_after(0), "kapel", &plan).into_iter();
        Ok(found.map(|s| (s.kind, s.reason)).collect())
    }

    #[test]
    fn a_give_up_that_nothing_followed_is_silent_with_its_kind_and_reason() -> R {
        let (_dir, mut core) = journal("silent")?;
        let case = called(&mut core, "U-1", "run_failed")?;
        assert!(silent(&core)?.is_empty());
        gave_up_on(&mut core, "U-1", case, "the analysis failed")?;
        assert_eq!(
            silent(&core)?,
            [(CaseKind::RunFailed, "the analysis failed".to_string())]
        );
        Ok(())
    }

    #[test]
    fn a_failed_launch_give_up_without_a_call_is_silent_by_the_unit_status() -> R {
        let (_dir, mut core) = journal("launch-failed")?;
        let case = note(&mut core, "review_failed", "kapel", "U-1", json!({}))?;
        moves(&mut core, "U-1", &[InList, Running, Stuck])?;
        gave_up_on(&mut core, "U-1", case, "the session did not start")?;
        let reason = "the session did not start".to_string();
        assert_eq!(silent(&core)?, [(CaseKind::Stuck, reason)]);
        note(&mut core, "inbox_item_added", "kapel", "U-1", json!({}))?;
        assert!(silent(&core)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_give_up_that_something_followed_or_that_does_not_count_is_not_silent() -> R {
        let after = |what: &str, core: &mut Core| -> R {
            match what {
                "status" => drop(moves(core, "U-1", &[Stuck])?),
                "inbox" => drop(note(core, "inbox_item_added", "kapel", "U-1", json!({}))?),
                _ => {}
            }
            Ok(())
        };
        for what in ["status", "inbox", "dropped", "busy", "question", "held"] {
            let (_dir, mut core) = journal(what)?;
            let kind = match what {
                "question" => "question",
                "held" => "stuck",
                _ => "run_failed",
            };
            let case = called(&mut core, "U-1", kind)?;
            if what == "held" {
                note(&mut core, "unit_held", "kapel", "U-1", json!({}))?;
            }
            if what == "dropped" {
                let gone = json!({"status": UnitStatus::Dropped});
                note(&mut core, "status", "kapel", "U-1", gone)?;
            }
            let reason = if what == "busy" {
                "central session 7 is still open"
            } else {
                "failed"
            };
            gave_up_on(&mut core, "U-1", case, reason)?;
            after(what, &mut core)?;
            assert!(silent(&core)?.is_empty(), "{what}");
        }
        Ok(())
    }

    /// The unit's answered case ends in a refused decision and a give-up; gives the give-up's cause.
    fn refused_answer(core: &mut Core, path: &[UnitStatus]) -> R<u64> {
        moves(core, "U-1", path)?;
        let answer = note(core, "inbox_item_answered", "kapel", "U-1", json!({}))?;
        let mut call = draft_in(
            "kapel",
            "center_called",
            Role::Program,
            Some("U-1"),
            json!({"case": "answered"}),
        );
        call.cause = Some(answer);
        core.record(call)?;
        let mut refused = draft_in(
            "kapel",
            "center_decision_refused",
            Role::Program,
            Some("U-1"),
            json!({}),
        );
        refused.cause = Some(answer);
        core.record(refused)?;
        gave_up_on(core, "U-1", answer, "the decision was refused")?;
        Ok(answer)
    }

    #[test]
    fn a_give_up_of_an_answered_case_that_left_the_unit_stuck_is_silent_until_an_item_is_added() -> R {
        let (_dir, mut core) = journal("answered-stuck")?;
        let answer = refused_answer(&mut core, &[InList, Running, Stuck])?;
        gave_up_on(&mut core, "U-1", answer, "a second give-up")?;
        assert_eq!(
            silent(&core)?,
            [(CaseKind::Answered, "the decision was refused".to_string())]
        );
        note(&mut core, "inbox_item_added", "kapel", "U-1", json!({}))?;
        assert!(silent(&core)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_give_up_of_an_answered_case_whose_unit_runs_again_is_not_silent() -> R {
        let (_dir, mut core) = journal("answered-running")?;
        refused_answer(&mut core, &[InList, Running])?;
        assert!(silent(&core)?.is_empty());
        Ok(())
    }

    #[test]
    fn only_the_apply_module_records_a_give_up() -> R {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut recorders = Vec::new();
        let mut folders = Vec::new();
        for krate in std::fs::read_dir(&root)? {
            folders.push(krate?.path().join("src"));
        }
        while let Some(folder) = folders.pop() {
            let Ok(files) = std::fs::read_dir(folder) else {
                continue;
            };
            for file in files {
                let path = file?.path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path)?;
                let code = text.split("#[cfg(test)]").next().unwrap_or("");
                let name = "\"center_gave_up\"";
                let drafted = code.match_indices(name).any(|(at, _)| {
                    let mut from = at.saturating_sub(80);
                    while !code.is_char_boundary(from) {
                        from += 1;
                    }
                    let before = &code[from..at];
                    before.contains("draft_in(") || before.contains("draft(")
                });
                if drafted {
                    recorders.push(
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    );
                }
            }
        }
        assert_eq!(recorders, ["centerapply.rs"]);
        Ok(())
    }
}
