//! The center asks the owner about a unit: the decision, the inbox item and the wait (R-018, R-019, R-017).

use crate::centeranswer::About;
use crate::centerapply::{ApplyError, record_decision};
use crate::centercase::{Case, CaseKind};
use crate::findingask::{Earlier, earlier_ask};
use crate::inbox::{record_item, record_withdrawal, waiting_from_events};
use crate::status::record_move_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::State;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use kapel_word::{InboxError, InboxItem, InboxKind, PlanChange};
use serde_json::json;

/// Records the center's question and its inbox item in one batch; a running unit then waits for the answer.
#[allow(
    clippy::too_many_arguments,
    reason = "the fields of one ask decision and where it goes"
)]
pub fn apply_ask(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    question: &str,
    options: &[String],
    recommended: usize,
    about: About,
    change: Option<PlanChange>,
) -> Result<(), ApplyError> {
    let unit = case.unit.as_str();
    let earlier = earlier_ask(core.events_after(0), project, unit, question);
    if let Some(Earlier {
        item_id,
        answer: Some(answer),
    }) = &earlier
    {
        let said = format!("the owner already answered this finding ({item_id}): {answer}; it applies to {unit} too");
        return Err(ApplyError::Refused(said));
    }
    let asked = earlier.is_some();
    let id = earlier.map_or_else(|| format!("center-{}", case.seq), |e| e.item_id);
    let item = ask_item(
        &id,
        project,
        plan,
        (unit, case.kind),
        question,
        options,
        recommended,
        about,
        change,
    )?;
    core.batch(|core| {
        withdraw_unplanned_questions(core, project, plan).map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        let status = State::from_events(core.events_after(0)).status_in(project, unit);
        let data = json!({"outcome": "ask", "question": question, "options": options,
            "recommended": recommended, "withdraw_item": change == Some(PlanChange::Withdraw),
            "about": about, "change": change, "item_id": id});
        record_decision(core, project, session, case, data)?;
        if !asked {
            record_item(core, &item)?;
        }
        if status == Some(UnitStatus::Running) {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            let moved = record_move_in(core, project, unit, UnitStatus::WaitsAnswer, Role::Program, &proof);
            moved.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        }
        Ok(())
    })
}

/// Withdraws the project's open `center-<seq>` questions whose subject is neither a unit nor a plan item, once each.
/// It runs in `apply_ask` and once per core run from the center desk's first pass; other questions are left alone.
pub fn withdraw_unplanned_questions(core: &mut Core, project: &str, plan: &PlanFile) -> Result<(), CoreError> {
    let named = |s: &str| plan.units.iter().any(|u| u.id == s) || plan.items.iter().any(|i| i.id == s);
    let open: Vec<String> = waiting_from_events(core.events_after(0))
        .into_iter()
        .map(|i| i.id)
        .collect();
    let added = core.events_after(0).iter().map(|r| r.event());
    let added = added.filter(|e| e.project == project && e.kind == "inbox_item_added");
    let mut off = Vec::new();
    for data in added.filter_map(|e| e.data.as_ref()) {
        let text = |key: &str| data.get(key).and_then(|v| v.as_str()).unwrap_or_default();
        let asked = matches!(text("kind"), "center_question" | "view_question") && text("id").starts_with("center-");
        if asked && open.iter().any(|i| i == text("id")) && !named(text("subject")) {
            off.push(text("id").to_string());
        }
    }
    for id in off {
        record_withdrawal(core, project, &id, "the question did not name a unit of the plan")?;
    }
    Ok(())
}

/// The inbox item of an ask: a proposed change goes before what the question is about (R-017, R-045).
#[allow(
    clippy::too_many_arguments,
    reason = "the fields of one ask decision and where it goes"
)]
fn ask_item(
    id: &str,
    project: &str,
    plan: &PlanFile,
    (unit, case_kind): (&str, CaseKind),
    question: &str,
    options: &[String],
    recommended: usize,
    about: About,
    change: Option<PlanChange>,
) -> Result<InboxItem, ApplyError> {
    let refused = |e: InboxError| ApplyError::Refused(format!("{e:?}"));
    if !plan.units.iter().any(|u| u.id == unit) && !plan.items.iter().any(|i| i.id == unit) {
        let said = format!("an owner question must name a unit or a plan item of the project, not {unit}");
        return Err(ApplyError::Refused(said));
    }
    let waits = Some(unit.to_string());
    if let Some(change) = change {
        let found = plan.units.iter().find(|u| u.id == unit);
        let missing = || ApplyError::Refused(format!("unit {unit} is not in the plan"));
        let plan_item = match case_kind {
            CaseKind::Uncomposed => unit,
            _ => &found.ok_or_else(missing)?.item,
        };
        let mut item = InboxItem::plan_item(id, project, question, plan_item, change).map_err(refused)?;
        item.waits_unit = waits;
        return Ok(item);
    }
    let kind = match about {
        About::View => InboxKind::ViewQuestion,
        About::Stack => InboxKind::StackChoice,
        About::Money | About::Risk => InboxKind::CenterQuestion,
        About::SecurityLoosening => {
            let kind = InboxKind::SecurityLoosening;
            let mut item = InboxItem::new(id, project, kind, question, unit).map_err(refused)?;
            item.waits_unit = waits;
            return Ok(item);
        }
    };
    let options = options.to_vec();
    let mut item = InboxItem::question(id, project, question, unit, options, recommended, waits).map_err(refused)?;
    item.kind = kind;
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centercase::{CaseKind, open_cases};
    use crate::centerreply::{Reply, handle_answer};
    use crate::inbox::waiting_from_events;
    use crate::testdir::TestDir;
    use UnitStatus::{InList, Running, Stuck, WaitsAnswer};
    use kapel_journal::Recorded;
    use kapel_plan::parse_plan;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    /// A journal where U-1 got stuck, which made the one open case, and then went along `then`.
    fn with_case(name: &str, then: &[UnitStatus]) -> R<(TestDir, Core, PlanFile, Case)> {
        let dir = TestDir::new("centerask", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let go = |core: &mut Core, path: &[UnitStatus]| -> R {
            for to in path {
                record_move_in(core, "web", "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            Ok(())
        };
        go(&mut core, &[InList, Running, Stuck])?;
        let case = open_cases(core.events_after(0), "web", &plan).pop();
        go(&mut core, then)?;
        Ok((dir, core, plan, case.ok_or("no open case")?))
    }

    fn ask(
        core: &mut Core,
        plan: &PlanFile,
        case: &Case,
        count: usize,
        about: About,
        change: Option<PlanChange>,
    ) -> Result<(), ApplyError> {
        let options: Vec<String> = ["a", "b"].iter().take(count).map(ToString::to_string).collect();
        apply_ask(core, "web", "s-1", plan, case, "Which?", &options, 1, about, change)
    }

    #[test]
    fn an_ask_waits_in_the_inbox_until_the_answer_makes_a_case() -> R {
        let rows: [(&[UnitStatus], bool, UnitStatus, &str); 3] = [
            (&[InList, Running], false, WaitsAnswer, "view_question"),
            (&[], false, Stuck, "view_question"),
            (&[InList, Running], true, WaitsAnswer, "plan_item_change"),
        ];
        for (row, (path, withdraw, status, kind)) in rows.into_iter().enumerate() {
            let (_dir, mut core, plan, case) = with_case(&row.to_string(), path)?;
            let change = withdraw.then_some(PlanChange::Withdraw);
            ask(&mut core, &plan, &case, 2, About::View, change).map_err(|e| format!("{e:?}"))?;
            let events = core.events_after(0);
            assert_eq!(
                State::from_events(events).status_in("web", "U-1"),
                Some(status),
                "row {row}"
            );
            let waiting = waiting_from_events(events);
            let id = format!("center-{}", case.seq);
            let got = waiting
                .iter()
                .map(|w| (&w.id, w.kind.as_str(), w.waits_unit.as_deref()));
            assert_eq!(got.collect::<Vec<_>>(), [(&id, kind, Some("U-1"))], "row {row}");
            let all = || events.iter().map(Recorded::event);
            let decision = all().find(|e| e.kind == "center_decision").and_then(|e| e.data.clone());
            let want = json!({"outcome": "ask", "question": "Which?", "options": ["a", "b"], "recommended": 1,
                "withdraw_item": withdraw, "about": "view", "change": change, "item_id": id, "case": case.kind.name()});
            assert_eq!(decision, Some(want), "row {row}");
            let analysed = all().any(|e| e.kind == "stuck_analysis");
            assert_eq!(analysed, status == Stuck, "row {row}");
            let added = all()
                .find(|e| e.kind == "inbox_item_added")
                .and_then(|e| e.data.clone());
            let subject = if withdraw { "P" } else { "U-1" };
            assert_eq!(added.map(|d| d["subject"].clone()), Some(json!(subject)), "row {row}");
            assert_eq!(open_cases(events, "web", &plan), [], "row {row}");
            let release = json!({"item_id": id, "unit_to_release": "U-1"});
            core.record(draft_in("kapel", "inbox_item_answered", Role::Owner, None, release))?;
            let open = open_cases(core.events_after(0), "web", &plan);
            let kinds: Vec<_> = open.iter().map(|c| c.kind).collect();
            assert_eq!(kinds, [CaseKind::Answered], "row {row}");
        }
        Ok(())
    }

    #[test]
    fn each_about_and_each_change_gives_its_inbox_item() -> R {
        use PlanChange::{Defer, Override, Withdraw};
        let rows = [
            ("view", None, 2, "view_question"),
            ("stack", None, 2, "stack_choice"),
            ("money", None, 2, "center_question"),
            ("risk", None, 2, "center_question"),
            ("security_loosening", None, 0, "security_loosening"),
            ("view", Some(Withdraw), 0, "plan_item_change"),
            ("money", Some(Defer), 0, "plan_item_change"),
            ("view", Some(Override), 0, "plan_item_change"),
        ];
        for (row, (about, change, count, kind)) in rows.into_iter().enumerate() {
            let (_dir, mut core, plan, case) = with_case(&format!("about-{row}"), &[InList, Running])?;
            let options: Vec<String> = ["a", "b"].iter().take(count).map(ToString::to_string).collect();
            let body = json!({"question": "Which?", "options": options, "recommended": 1,
                "about": about, "change": change});
            let text = format!("DECISION: ask\n{body}");
            let reply = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, &text);
            assert_eq!(reply, Reply::Done(Vec::new()), "row {row}");
            let events = core.events_after(0);
            let waiting = waiting_from_events(events);
            let got = waiting.iter().map(|w| (w.kind.as_str(), w.waits_unit.as_deref()));
            assert_eq!(got.collect::<Vec<_>>(), [(kind, Some("U-1"))], "row {row}");
            let find = |name: &str| events.iter().map(Recorded::event).find(|e| e.kind == name);
            let data = |name: &str| find(name).and_then(|e| e.data.clone()).ok_or("no record");
            let decision = data("center_decision")?;
            assert_eq!(decision["about"], json!(about), "row {row}");
            assert_eq!(decision["change"], json!(change), "row {row}");
            assert_eq!(data("inbox_item_added")?["options"], json!(options), "row {row}");
            if change.is_some() {
                let item = ask_item(
                    "i",
                    "web",
                    &plan,
                    ("U-1", case.kind),
                    "Which?",
                    &options,
                    1,
                    About::View,
                    change,
                );
                assert_eq!(item.map(|i| i.plan_change), Ok(change), "row {row}");
            }
        }
        Ok(())
    }

    #[test]
    fn an_uncomposed_case_asks_with_a_plan_change_on_its_own_item() -> R {
        let (_dir, mut core, mut plan, case) = with_case("uncomposed", &[InList, Running])?;
        let items = "wave=1\n[[item]]\nid='P-2'\ntitle='t'\nwave=1\n";
        plan.items = parse_plan(items).map_err(|e| format!("{e:?}"))?.items;
        let other = Case {
            unit: "P-2".to_string(),
            kind: CaseKind::Uncomposed,
            seq: case.seq + 1,
        };
        ask(&mut core, &plan, &other, 0, About::View, Some(PlanChange::Defer)).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0);
        let got = waiting_from_events(events);
        let got = got.iter().map(|w| (w.kind.as_str(), w.waits_unit.as_deref()));
        assert_eq!(got.collect::<Vec<_>>(), [("plan_item_change", Some("P-2"))]);
        let all = || events.iter().map(Recorded::event);
        let added = all()
            .find(|e| e.kind == "inbox_item_added")
            .and_then(|e| e.data.clone());
        assert_eq!(added.map(|d| d["subject"].clone()), Some(json!("P-2")));
        assert!(all().any(|e| e.kind == "center_decision"));
        Ok(())
    }

    #[test]
    fn an_ask_is_recorded_while_the_held_item_waits() -> R {
        let (_dir, mut core, plan, case) = with_case("held", &[])?;
        let kind = InboxKind::CenterQuestion;
        let mut item = InboxItem::new("held-web-U-1-1", "web", kind, "Held", "U-1").map_err(|e| format!("{e:?}"))?;
        item.waits_unit = Some("U-1".to_string());
        record_item(&mut core, &item)?;
        assert_eq!(ask(&mut core, &plan, &case, 2, About::View, None), Ok(()));
        let events = core.events_after(0);
        assert!(events.iter().any(|e| e.event().kind == "center_decision"));
        let ids = waiting_from_events(events).into_iter().map(|i| i.id);
        assert_eq!(
            ids.collect::<Vec<_>>(),
            ["held-web-U-1-1".to_string(), format!("center-{}", case.seq)]
        );
        Ok(())
    }

    /// U-1 was asked about a finding in src/run.py (item center-5); U-2 finds it too and asks the same.
    fn same_finding(name: &str, answered: bool) -> R<(TestDir, Core, PlanFile, Case)> {
        let (dir, mut core, mut plan, case) = with_case(name, &[InList, Running])?;
        let two = "wave=1\n[[unit]]\nid='U-2'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        plan.units.extend(parse_plan(two).map_err(|e| format!("{e:?}"))?.units);
        let found = json!({"check": "bandit", "findings": [{"file": "src/run.py", "line": 3, "text": "B404 x"}]});
        let asked = json!({"outcome": "ask", "question": "Allow B404 in src/run.py?", "item_id": "center-5"});
        for unit in ["U-1", "U-2"] {
            core.record(draft_in(
                "web",
                "check_findings",
                Role::Program,
                Some(unit),
                found.clone(),
            ))?;
            if unit == "U-1" {
                core.record(draft_in(
                    "web",
                    "center_decision",
                    Role::Center,
                    Some(unit),
                    asked.clone(),
                ))?;
            }
        }
        if answered {
            let word = json!({"item_id": "center-5", "word": {"text": "allowed"}});
            core.record(draft_in("kapel", "inbox_item_answered", Role::Owner, None, word))?;
        }
        let other = Case {
            unit: "U-2".to_string(),
            kind: CaseKind::Uncomposed,
            seq: case.seq + 1,
        };
        Ok((dir, core, plan, other))
    }

    #[test]
    fn a_second_ask_about_an_answered_finding_is_refused_with_the_answer() -> R {
        let (_dir, mut core, plan, case) = same_finding("answered", true)?;
        let before = core.events_after(0).len();
        let refused = apply_ask(
            &mut core,
            "web",
            "s",
            &plan,
            &case,
            "Allow B404 in src/run.py?",
            &["a".into(), "b".into()],
            0,
            About::View,
            None,
        );
        let want = "the owner already answered this finding (center-5): allowed; it applies to U-2 too";
        assert_eq!(refused, Err(ApplyError::Refused(want.to_string())));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_second_ask_about_an_open_finding_names_its_item_and_raises_none() -> R {
        let (_dir, mut core, plan, case) = same_finding("open", false)?;
        record_move_in(
            &mut core,
            "web",
            "U-2",
            UnitStatus::InList,
            Role::Program,
            &MoveProof {
                merged: false,
                full_run_green: false,
            },
        )
        .map_err(|e| format!("{e:?}"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(&mut core, "web", "U-2", Running, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        let asks = ["a".to_string(), "b".to_string()];
        apply_ask(
            &mut core,
            "web",
            "s",
            &plan,
            &case,
            "Allow B404 in src/run.py?",
            &asks,
            0,
            About::View,
            None,
        )
        .map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0);
        let all = || events.iter().map(Recorded::event);
        let decisions = all().filter(|e| e.kind == "center_decision" && e.unit.as_deref() == Some("U-2"));
        let ids: Vec<_> = decisions
            .filter_map(|e| e.data.as_ref().map(|d| d["item_id"].clone()))
            .collect();
        assert_eq!(ids, [json!("center-5")]);
        assert_eq!(all().filter(|e| e.kind == "inbox_item_added").count(), 0);
        assert_eq!(State::from_events(events).status_in("web", "U-2"), Some(WaitsAnswer));
        Ok(())
    }

    #[test]
    fn bad_options_are_refused_and_nothing_is_recorded() -> R {
        let (_dir, mut core, plan, case) = with_case("bad", &[InList, Running])?;
        let before = core.events_after(0).len();
        let refused = ask(&mut core, &plan, &case, 1, About::View, None);
        assert_eq!(refused, Err(ApplyError::Refused("OptionCount".to_string())));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_question_on_a_subject_outside_the_plan_is_refused_and_nothing_is_recorded() -> R {
        let (_dir, mut core, plan, case) = with_case("subject", &[InList, Running])?;
        let before = core.events_after(0).len();
        for subject in ["center-7026", "start:U-1:why", "U-99"] {
            let other = Case {
                unit: subject.to_string(),
                kind: CaseKind::Uncomposed,
                seq: case.seq + 1,
            };
            let want = format!("an owner question must name a unit or a plan item of the project, not {subject}");
            let refused = ask(&mut core, &plan, &other, 2, About::View, None);
            assert_eq!(refused, Err(ApplyError::Refused(want)), "{subject}");
            assert_eq!(core.events_after(0).len(), before, "{subject}");
        }
        Ok(())
    }

    #[test]
    fn an_open_question_off_the_plan_is_withdrawn_once() -> R {
        let (_dir, mut core, mut plan, _case) = with_case("withdraw", &[])?;
        let items = "wave=1\n[[item]]\nid='P-2'\ntitle='t'\nwave=1\n";
        plan.items = parse_plan(items).map_err(|e| format!("{e:?}"))?.items;
        let options = vec!["a".to_string(), "b".to_string()];
        for (id, subject, kind) in [
            ("center-7026", "start:U-1:why", InboxKind::ViewQuestion),
            ("center-7027", "U-1", InboxKind::CenterQuestion),
            ("center-7028", "P-2", InboxKind::ViewQuestion),
            ("view-1-confirm", "view-1@abc", InboxKind::ViewQuestion),
        ] {
            let item = InboxItem::question(id, "web", "Why?", subject, options.clone(), 0, None);
            let mut item = item.map_err(|e| format!("{e:?}"))?;
            item.kind = kind;
            record_item(&mut core, &item)?;
        }
        withdraw_unplanned_questions(&mut core, "web", &plan)?;
        let withdrawn = |core: &Core| {
            let events = core.events_after(0).iter().map(|r| r.event().clone());
            let kept = events.filter(|e| e.kind == "inbox_item_withdrawn");
            kept.filter_map(|e| e.data).collect::<Vec<_>>()
        };
        let reason = "the question did not name a unit of the plan";
        assert_eq!(withdrawn(&core), [json!({"item_id": "center-7026", "reason": reason})]);
        withdraw_unplanned_questions(&mut core, "web", &plan)?;
        assert_eq!(withdrawn(&core).len(), 1);
        let ids = waiting_from_events(core.events_after(0)).into_iter().map(|i| i.id);
        assert_eq!(
            ids.collect::<Vec<_>>(),
            ["center-7027", "center-7028", "view-1-confirm"].map(String::from)
        );
        Ok(())
    }
}
