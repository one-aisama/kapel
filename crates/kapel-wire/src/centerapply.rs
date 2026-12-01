//! The center's decision on a case, or its give-up, written to the journal (R-119, R-091, R-099).

use crate::base::draft_in;
use crate::centercase::Case;
use kapel_core::core::{Core, CoreError};
use kapel_core::failures::stuck_analysis;
use kapel_journal::State;
use kapel_model::{Role, UnitStatus};
use serde_json::{Value, json};

/// Why a decision of the center was not applied.
#[derive(Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The rules do not allow the decision and nothing was recorded.
    Refused(String),
    /// A journal or move error.
    Failed(String),
}

/// Records the decision on `case`; a stuck unit also gets the analysis, in the same batch (R-119).
#[allow(dead_code, reason = "a later unit applies the center's decisions through it")]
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
    let stuck = State::from_events(core.events_after(0)).status(&case.unit) == Some(UnitStatus::Stuck);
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
    core.record(event).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::open_cases;
    use crate::status::record_move;
    use crate::testdir::TestDir;
    use UnitStatus::{InList, Running, Stuck};
    use kapel_journal::{Event, Recorded};
    use kapel_plan::{MoveProof, parse_plan};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    fn moves(core: &mut Core, path: &[UnitStatus]) -> R {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in path {
            record_move(core, "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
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
}
