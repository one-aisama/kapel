//! The loop's start of a sub-center: its scope is checked against the journalled ones and recorded (R-016).

use crate::buildloop::{StepOutcome, SubcenterAsk};
use crate::linestart::{Executor, Rejected};
use crate::session::{record_created, registry_of};
use crate::subcenterhandoff::record_missing_center;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::{Scope, SessionState, created_event};
use serde_json::{Value, json};

const SCOPE_KIND: &str = "subcenter_scope";

/// Asks the executor for a sub-center and records how it went; `None`: the executor starts no sub-centers.
pub(crate) fn start_subcenter_step(
    core: &mut Core,
    project: &str,
    executor: &mut dyn Executor,
    ask: &SubcenterAsk,
) -> Result<Option<StepOutcome>, CoreError> {
    let existing = live_scopes(core, project);
    let Some(started) = executor.subcenter(ask, &existing, core.events_after(0)) else {
        return Ok(None);
    };
    match started {
        Ok((record, scope)) => {
            let roots = ask.worktree_roots.iter().map(|root| root.to_string_lossy());
            let roots: Vec<_> = roots.collect();
            let data = json!({
                "owner": scope.owner, "items": scope.items, "areas": scope.areas,
                "line_cap": ask.line_cap, "worktree_roots": roots,
            });
            let event = crate::base::draft_in(project, SCOPE_KIND, Role::Program, None, data);
            let mut relies = created_event(&record, project);
            relies.kind = "session_started".into();
            relies.data = json!({"session": record.number, "items": scope.items});
            core.batch(|core| {
                record_missing_center(core, project, &record)?;
                record_created(core, &record, project)?;
                core.record(relies.into_event(0))?;
                core.record(event)?;
                Ok::<_, CoreError>(())
            })?;
            let session = record.number;
            Ok(Some(StepOutcome::SubcenterStarted { session }))
        }
        Err(Rejected { reason, event }) => {
            if let Some(event) = event {
                let event = event.into_event(core.next_seq()?);
                core.append(event)?;
            }
            Ok(Some(StepOutcome::SubcenterRejected { reason }))
        }
    }
}

/// The scopes of the project's sub-centers whose sessions have not ended.
pub(crate) fn live_scopes(core: &Core, project: &str) -> Vec<Scope> {
    live_scopes_in(core, core.events_after(0), project)
}

/// The same for events given one by one, such as the project's events from the index.
pub(crate) fn live_scopes_in<'a>(
    core: &Core,
    events: impl IntoIterator<Item = &'a Recorded>,
    project: &str,
) -> Vec<Scope> {
    let registry = registry_of(core);
    events
        .into_iter()
        .map(Recorded::event)
        .filter(|e| e.kind == SCOPE_KIND && e.project == project)
        .filter_map(|e| scope_of(e.data.as_ref()?))
        .filter(|scope| {
            let state = registry.get(&scope.owner).and_then(|entry| entry.state);
            !state.is_some_and(SessionState::is_terminal)
        })
        .collect()
}

/// The scope in the data of a `subcenter_scope` event.
fn scope_of(data: &Value) -> Option<Scope> {
    let list = |key: &str| {
        let values = data.get(key)?.as_array()?.iter();
        Some(values.filter_map(Value::as_str).map(String::from).collect())
    };
    Some(Scope {
        owner: data.get("owner")?.as_str()?.into(),
        items: list("items")?,
        areas: list("areas")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buildloop::{Signal, step};
    use crate::giveout::GiveOutInputs;
    use crate::pick::LoopContext;
    use crate::session::record_incoming;
    use crate::sessionexec::SessionExecutor;
    use crate::sessionexec::tests::StandIn;
    use crate::subcenterhandoff::center_number;
    use crate::testdir::TestDir;
    use kapel_env::coderules::CodeRules;
    use kapel_metrics::settings::Settings;
    use kapel_plan::{UsageReading, parse_plan};
    use kapel_sessions::SessionRecord;

    #[test]
    fn a_subcenter_is_recorded_with_its_scope_which_refuses_another_until_its_session_ends()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("subcenterstart", "started")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: Vec::new(),
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "p",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let ask = SubcenterAsk {
            items: vec!["P-001".into()],
            areas: Vec::new(),
            worktree_roots: vec![dir.to_path_buf()],
            line_cap: 2,
        };
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        // Asks for a sub-center as session `number`; gives the outcomes and the kinds it recorded.
        let start = |core: &mut Core, number: &str| {
            let harness = StandIn {
                folder: dir.to_string_lossy().into_owned(),
                number: number.into(),
                launched: Vec::new(),
                write_roots: 0,
                gifts: Vec::new(),
            };
            let mut executor = SessionExecutor::new(harness, "p".into(), plan.clone(), rules.clone(), None);
            let before = core.events_after(0).len();
            let signal = Signal::StartSubcenter(ask.clone());
            let reading = UsageReading { percent: 10 };
            let outcomes = step(core, &ctx, &mut executor, reading, signal).map_err(|e| format!("{e:?}"))?;
            let recorded = core.events_after(0).iter().skip(before);
            let kinds: Vec<_> = recorded.map(|r| r.event().kind.clone()).collect();
            Ok::<_, String>((outcomes, kinds))
        };
        // The note leaves one free seq: the write of the scope fails, and `session_created` goes with it (R-099).
        let path = dir.join("cut.jsonl");
        let mut cut = Core::open(&path)?;
        let mut note = crate::base::draft_in("kapel", "note", Role::Program, None, json!({}));
        note.seq = u64::MAX - 1;
        cut.append(note)?;
        let recorded = cut.events_after(0).to_vec();
        let failed = start(&mut cut, "S-1");
        assert_eq!(failed, Err("Core(SeqExhausted)".into()));
        assert_eq!(cut.events_after(0), recorded);
        assert_eq!(kapel_journal::read_all(&path)?.events, recorded);

        let (outcomes, kinds) = start(&mut core, "S-1")?;
        let started = StepOutcome::SubcenterStarted { session: "S-1".into() };
        assert_eq!(outcomes, [started]);
        let all = [
            "session_created",
            "session_created",
            "session_started",
            "subcenter_scope",
        ];
        assert_eq!(kinds, all);
        assert_eq!(registry_of(&core).started_by("S-1"), Some("main-p"));
        let standing = core.events_after(0).iter().rev().nth(3).ok_or("no center")?;
        assert_eq!(standing.event().who.role, Role::Program);
        let relies = core
            .events_after(0)
            .iter()
            .rev()
            .nth(1)
            .and_then(|r| r.event().data.clone());
        assert_eq!(relies, Some(json!({"session": "S-1", "items": ["P-001"]})));
        let data = core.events_after(0).last().and_then(|r| r.event().data.clone());
        let expected = json!({
            "owner": "S-1", "items": ["P-001"], "areas": [],
            "line_cap": 2, "worktree_roots": [dir.to_string_lossy()],
        });
        assert_eq!(data, Some(expected));

        let (outcomes, kinds) = start(&mut core, "S-2")?;
        let reason = "item P-001 already belongs to S-1".into();
        assert_eq!(outcomes, [StepOutcome::SubcenterRejected { reason }]);
        assert_eq!(kinds, ["session_start_rejected"]);

        let first = registry_of(&core).get("S-1").ok_or("no session S-1")?.record.clone();
        // A later center without a starter becomes the main one and stays it when ended: the placeholder is not used again.
        let later = SessionRecord {
            number: "main-q".into(),
            started_by: None,
            ..first.clone()
        };
        record_created(&mut core, &later, "p")?;
        assert_eq!(center_number(core.events_after(0), "p"), "main-q");
        for line in [
            r#"{"type": "system", "subtype": "init", "model": "m1"}"#,
            r#"{"type": "result", "subtype": "success", "is_error": false}"#,
        ] {
            let incoming = kapel_claude::parse_line(line).map_err(|e| format!("{e:?}"))?;
            record_incoming(&mut core, &first, "p", &incoming)?;
            record_incoming(&mut core, &later, "p", &incoming)?;
        }
        assert_eq!(center_number(core.events_after(0), "p"), "main-q");
        assert_eq!(center_number(core.events_after(0), "q"), "main-q-2");
        let state = registry_of(&core).get("S-1").and_then(|entry| entry.state);
        assert_eq!(state, Some(SessionState::Finished));
        let (outcomes, kinds) = start(&mut core, "S-3")?;
        let started = StepOutcome::SubcenterStarted { session: "S-3".into() };
        assert_eq!(outcomes, [started]);
        assert_eq!(kinds, ["session_created", "session_started", "subcenter_scope"]);
        assert_eq!(registry_of(&core).started_by("S-3"), Some("main-q"));
        Ok(())
    }
}
