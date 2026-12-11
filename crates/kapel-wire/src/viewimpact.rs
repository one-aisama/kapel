//! The owner's yes on a retelling: its impact goes into the journal and the affected running units are parked (R-046).

use crate::base::draft_in;
use crate::buildloop::LoopError;
use crate::centerapply::ApplyError;
use crate::gated::end_run;
use crate::linestart::open_run;
use crate::pick::statuses;
use crate::status::record_move_in;
use crate::viewchange::view_record;
use crate::word::words_from_events;
use kapel_core::core::Core;
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use kapel_reqs::redirect::{Unconfirmed, confirmed_impact};
use serde_json::json;

const IMPACT: &str = "view_impact";
const NO_PROOF: MoveProof = MoveProof {
    merged: false,
    full_run_green: false,
};

/// Applies the confirmed view `id` once and returns the units it parked; without the owner's yes it is refused and
/// nothing is recorded. A second call records nothing and parks nothing.
pub fn apply_view(core: &mut Core, project: &str, plan: &PlanFile, id: &str) -> Result<Vec<String>, ApplyError> {
    let events = core.events_after(0);
    let mut done = events.iter().map(|r| r.event());
    if done.any(|e| e.project == project && e.kind == IMPACT && e.data.as_ref().is_some_and(|d| d["id"] == id)) {
        return Ok(Vec::new());
    }
    let record = view_record(events, project, id);
    let record = record.ok_or_else(|| ApplyError::Refused(format!("no recorded view {id}")))?;
    let statuses = statuses(core, project);
    let view = confirmed_impact(&record, project, &words_from_events(events), plan, &statuses).map_err(|e| {
        let why = match e {
            Unconfirmed::NoWord => "the owner has not answered this retelling",
            Unconfirmed::VerdictNo => "the owner said no to this retelling",
            Unconfirmed::NoVerdict => "the owner's answer to this retelling is neither yes nor no",
        };
        ApplyError::Refused(why.to_string())
    })?;
    let impact = view.impact;
    let data = json!({"id": id, "requirements": impact.requirements, "items": impact.items,
        "in_flight": impact.in_flight, "finished_code": impact.finished_code,
        "not_started": impact.not_started, "going_on": impact.going_on});
    core.batch(|core| {
        core.record(draft_in(project, IMPACT, Role::Program, None, data))?;
        let mut parked = Vec::new();
        // A unit that has not started has no run to stop and no status to move: it is only told, so the center decides.
        // One with no status record at all is read as in the list, so it opens a Redirected case too.
        for unit in &impact.not_started {
            redirect_unit(core, project, unit, id, record.retelling(), false)?;
        }
        for unit in impact.in_flight {
            if redirect_unit(core, project, &unit, id, record.retelling(), true)? {
                parked.push(unit);
            }
        }
        Ok(parked)
    })
}

/// Records view_redirected of the view `id` for `unit`; with `park` a running unit is also parked: its run ended, or
/// its status moved when it has no run yet. Returns whether the unit was parked.
pub(crate) fn redirect_unit(
    core: &mut Core,
    project: &str,
    unit: &str,
    id: &str,
    retelling: &str,
    park: bool,
) -> Result<bool, ApplyError> {
    let data = json!({"id": id, "retelling": retelling});
    core.record(draft_in(project, "view_redirected", Role::Program, Some(unit), data))?;
    if !park || statuses(core, project).get(unit) != Some(&UnitStatus::Running) {
        return Ok(false);
    }
    // A unit is running from the moment it is given out, so it may have no run to end yet.
    if open_run(core.events_after(0), project, unit).is_some() {
        end_run(core, project, unit, RunOutcome::NoResult, UnitStatus::WaitsAnswer).map_err(|e| {
            ApplyError::Failed(match e {
                LoopError::Move(e) => e.to_string(),
                LoopError::Core(e) => e.to_string(),
                _ => format!("the run of unit {unit} could not be ended"),
            })
        })?;
    } else {
        let to = UnitStatus::WaitsAnswer;
        record_move_in(core, project, unit, to, Role::Program, &NO_PROOF)
            .map_err(|e| ApplyError::Failed(e.to_string()))?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::open_cases;
    use crate::centerfacts::case_prompt;
    use crate::runevents::record_run_started;
    use crate::testdir::TestDir;
    use crate::viewchange::{record_request, record_retelling};
    use crate::word::record_word;
    use kapel_plan::parse_plan;
    use kapel_runs::run::RunId;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};

    #[test]
    fn a_yes_parks_only_the_two_affected_of_five_running_units() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("viewimpact", "parks")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut text =
            "wave=1\nitem=[{id='A',title='t',wave=1,parent=['R-046']},{id='B',title='t',wave=1,parent=['R-001']}]\n"
                .to_string();
        let units = ["U-1", "U-2", "U-3", "U-4", "U-5"];
        for (n, unit) in (1..).zip(units) {
            let item = if n == 2 || n == 4 { "A" } else { "B" };
            text += &format!("[[unit]]\nid='{unit}'\nitem='{item}'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
            for to in [UnitStatus::InList, UnitStatus::Running] {
                record_move_in(&mut core, "web", unit, to, Role::Program, &NO_PROOF).map_err(|e| format!("{e:?}"))?;
            }
            // The affected U-4 is given out only: running, with no run started.
            if n != 4 {
                record_run_started(&mut core, "web", RunId(n), unit, "d")?;
            }
        }
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let id = record_request(&mut core, "web", "new").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "web", &id, "retold", &[46]).map_err(|e| format!("{e:?}"))?;
        let record = view_record(core.events_after(0), "web", &id).ok_or("no record")?;
        let mut word = OwnerWord {
            kind: WordKind::View,
            text: "no".into(),
            subject: Subject {
                project: "web".into(),
                target: record.target(),
            },
            at_ms: 1,
            verdict: Some(Verdict::No),
            reason: None,
            plan_change: None,
        };
        let told = |core: &mut Core| apply_view(core, "web", &plan, &id).map_err(|e| e.to_string());
        let unanswered = Err("the owner has not answered this retelling".to_string());
        assert_eq!(told(&mut core), unanswered);
        record_word(&mut core, &word)?;
        let before = core.events_after(0).len();
        let refused = apply_view(&mut core, "web", &plan, &id);
        assert!(matches!(refused, Err(ApplyError::Refused(_))));
        let said_no = Err("the owner said no to this retelling".to_string());
        assert_eq!(told(&mut core), said_no);
        assert_eq!(core.events_after(0).len(), before);
        word.verdict = Some(Verdict::Yes);
        record_word(&mut core, &word)?;
        let parked = apply_view(&mut core, "web", &plan, &id).map_err(|e| format!("{e:?}"))?;
        assert_eq!(parked, ["U-2", "U-4"]);
        let events = core.events_after(0);
        let told = events.iter().map(|r| r.event()).find(|e| e.kind == IMPACT);
        let want = json!({"id": id, "requirements": [46], "items": ["A"], "in_flight": ["U-2", "U-4"],
            "finished_code": [], "not_started": [], "going_on": ["U-1", "U-3", "U-5"]});
        assert_eq!(told.and_then(|e| e.data.clone()), Some(want));
        let now = statuses(&core, "web");
        for unit in units {
            let hit = parked.iter().any(|p| p == unit);
            let status = if hit {
                UnitStatus::WaitsAnswer
            } else {
                UnitStatus::Running
            };
            assert_eq!(now.get(unit), Some(&status), "{unit}");
            assert_eq!(open_run(events, "web", unit).is_none(), hit, "{unit}");
        }
        let cases = open_cases(events, "web", &plan);
        let got: Vec<_> = cases.iter().map(|c| (c.unit.as_str(), c.kind.name())).collect();
        assert_eq!(got, [("U-2", "redirected"), ("U-4", "redirected")]);
        let task = case_prompt(events, "web", &plan, &cases[0], &[], "/code");
        assert!(task.contains("\nview_redirected {\"id\":\"view-1\",\"retelling\":\"retold\"}\n"));
        let recorded = events.len();
        let again = apply_view(&mut core, "web", &plan, &id).map_err(|e| format!("{e:?}"))?;
        assert_eq!((again.len(), core.events_after(0).len()), (0, recorded));
        core.record(draft_in("web", "center_decision", Role::Center, Some("U-2"), json!({})))?;
        assert_eq!(open_cases(core.events_after(0), "web", &plan), cases[1..]);
        Ok(())
    }

    #[test]
    fn a_yes_also_redirects_the_units_that_have_not_started() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("viewimpact", "not-started")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut text =
            "wave=1\nitem=[{id='A',title='t',wave=1,parent=['R-046']},{id='B',title='t',wave=1,parent=['R-001']}]\n"
                .to_string();
        let steps = [
            ("U-1", "A", vec![UnitStatus::InList, UnitStatus::Running]),
            ("U-2", "A", vec![UnitStatus::InList]),
            ("U-3", "A", vec![UnitStatus::InList, UnitStatus::WaitsSlot]),
            ("U-4", "B", vec![UnitStatus::InList]),
        ];
        for (unit, item, path) in steps {
            text += &format!("[[unit]]\nid='{unit}'\nitem='{item}'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
            for to in path {
                record_move_in(&mut core, "web", unit, to, Role::Program, &NO_PROOF).map_err(|e| format!("{e:?}"))?;
            }
        }
        record_run_started(&mut core, "web", RunId(1), "U-1", "d")?;
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let id = record_request(&mut core, "web", "new").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "web", &id, "retold", &[46]).map_err(|e| format!("{e:?}"))?;
        let target = view_record(core.events_after(0), "web", &id)
            .ok_or("no record")?
            .target();
        let subject = Subject {
            project: "web".into(),
            target,
        };
        let word = OwnerWord {
            kind: WordKind::View,
            text: "yes".into(),
            subject,
            at_ms: 1,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        };
        record_word(&mut core, &word)?;
        let parked = apply_view(&mut core, "web", &plan, &id).map_err(|e| format!("{e:?}"))?;
        assert_eq!(parked, ["U-1"]);
        let events = core.events_after(0);
        for (unit, want) in [("U-1", 1), ("U-2", 1), ("U-3", 1), ("U-4", 0)] {
            let hits = events.iter().map(|r| r.event());
            let got = hits
                .filter(|e| e.kind == "view_redirected" && e.unit.as_deref() == Some(unit))
                .count();
            assert_eq!(got, want, "{unit}");
        }
        let now = statuses(&core, "web");
        assert_eq!(now.get("U-1"), Some(&UnitStatus::WaitsAnswer));
        assert_eq!(now.get("U-2"), Some(&UnitStatus::InList));
        assert_eq!(now.get("U-3"), Some(&UnitStatus::WaitsSlot));
        let cases = open_cases(events, "web", &plan);
        let got: Vec<_> = cases.iter().map(|c| (c.unit.as_str(), c.kind.name())).collect();
        assert_eq!(
            got,
            [("U-1", "redirected"), ("U-2", "redirected"), ("U-3", "redirected")]
        );
        let recorded = events.len();
        assert!(
            apply_view(&mut core, "web", &plan, &id)
                .map_err(|e| format!("{e:?}"))?
                .is_empty()
        );
        assert_eq!(core.events_after(0).len(), recorded);
        // A decision on the not-started U-2 closes its case; a later view redirects it again and opens a new one.
        core.record(draft_in("web", "center_decision", Role::Center, Some("U-2"), json!({})))?;
        assert_eq!(open_cases(core.events_after(0), "web", &plan).len(), 2);
        let second = record_request(&mut core, "web", "newer").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "web", &second, "again", &[46]).map_err(|e| format!("{e:?}"))?;
        let target = view_record(core.events_after(0), "web", &second)
            .ok_or("no record")?
            .target();
        let word = OwnerWord {
            subject: Subject {
                project: "web".into(),
                target,
            },
            ..word
        };
        record_word(&mut core, &word)?;
        apply_view(&mut core, "web", &plan, &second).map_err(|e| format!("{e:?}"))?;
        let again = open_cases(core.events_after(0), "web", &plan);
        assert!(again.iter().any(|c| c.unit == "U-2" && c.kind.name() == "redirected"));
        Ok(())
    }
}
