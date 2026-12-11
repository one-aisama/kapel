//! Inbox items and their answers recorded in the journal.

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_model::Role;
use kapel_word::{Answer, Inbox, InboxError, InboxItem, Question, Route, raise_now};
use serde_json::{Value, json};

/// The event for a new inbox item; the unit that waits for the answer is the event's unit.
pub fn item_added_event(item: &InboxItem) -> Event {
    let data = json!({
        "id": item.id,
        "project": item.project,
        "kind": item.kind.machine_name(),
        "title": item.title,
        "subject": item.subject,
        "options": item.options,
        "recommended": item.recommended,
        "plan_change": item.plan_change,
    });
    let unit = item.waits_unit.as_deref();
    draft_in(&item.project, "inbox_item_added", Role::Program, unit, data)
}

/// The event for an answered item: the whole word is kept as in the word event, so the text is verbatim.
pub fn answered_event(a: &Answer) -> Event {
    let data = json!({
        "item_id": a.item_id,
        "choice": a.choice,
        "word": serde_json::to_value(&a.word).unwrap_or(Value::Null),
        "unit_to_release": a.unit_to_release,
    });
    draft_in(KAPEL_WIDE, "inbox_item_answered", Role::Owner, None, data)
}

/// The event for an item the program takes back because its cause is gone; it carries no word of the owner.
pub fn withdrawn_event(project: &str, item_id: &str, reason: &str) -> Event {
    let data = json!({"item_id": item_id, "reason": reason});
    draft_in(project, "inbox_item_withdrawn", Role::Program, None, data)
}

/// Appends the new item to the journal.
pub fn record_item(core: &mut Core, item: &InboxItem) -> Result<(), CoreError> {
    core.record(item_added_event(item)).map(drop)
}

/// Appends the answer to the journal, then the same answer for every other unit whose center decision named the item.
pub fn record_answer(core: &mut Core, a: &Answer) -> Result<(), CoreError> {
    let decisions = core.events_after(0).iter().map(Recorded::event);
    let named = decisions.filter(|e| e.kind == "center_decision");
    let named =
        named.filter(|e| e.data.as_ref().and_then(|d| d.get("item_id")).and_then(Value::as_str) == Some(&a.item_id));
    let mut others: Vec<String> = Vec::new();
    for unit in named.filter_map(|e| e.unit.as_deref()) {
        if a.unit_to_release.as_deref() != Some(unit) && !others.iter().any(|o| o == unit) {
            others.push(unit.to_string());
        }
    }
    core.record(answered_event(a))?;
    for unit in others {
        let more = Answer {
            unit_to_release: Some(unit),
            ..a.clone()
        };
        core.record(answered_event(&more))?;
    }
    Ok(())
}

/// Appends the withdrawal of a waiting item to the journal.
pub fn record_withdrawal(core: &mut Core, project: &str, item_id: &str, reason: &str) -> Result<(), CoreError> {
    core.record(withdrawn_event(project, item_id, reason)).map(drop)
}

/// Why a question could not be raised.
#[derive(Debug)]
pub enum RaiseError {
    Inbox(InboxError),
    Core(CoreError),
}

/// Routes the question; an item for the owner is added to the inbox and recorded in the journal.
pub fn raise_question(core: &mut Core, inbox: &mut Inbox, q: &Question, id: &str) -> Result<Route, RaiseError> {
    let route = raise_now(inbox, q, id).map_err(RaiseError::Inbox)?;
    if matches!(route, Route::OwnerInbox(_))
        && let Some(item) = inbox.open_items().into_iter().find(|i| i.id == id)
    {
        record_item(core, item).map_err(RaiseError::Core)?;
    }
    Ok(route)
}

/// An item that was added to the journal and is neither answered nor withdrawn yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingItem {
    pub id: String,
    pub project: String,
    pub kind: String,
    pub title: String,
    pub waits_unit: Option<String>,
}

/// Items added and not yet answered or withdrawn, in journal order.
pub fn waiting_from_events(events: &[Recorded]) -> Vec<WaitingItem> {
    let text = |e: &Event, key: &str| {
        let value = e.data.as_ref().and_then(|d| d.get(key));
        value.and_then(Value::as_str).unwrap_or_default().to_string()
    };
    let mut items: Vec<WaitingItem> = Vec::new();
    for e in events.iter().map(Recorded::event) {
        match e.kind.as_str() {
            "inbox_item_added" => items.push(WaitingItem {
                id: text(e, "id"),
                project: text(e, "project"),
                kind: text(e, "kind"),
                title: text(e, "title"),
                waits_unit: e.unit.clone(),
            }),
            "inbox_item_answered" | "inbox_item_withdrawn" => {
                let id = text(e, "item_id");
                items.retain(|i| i.id != id);
            }
            _ => {}
        }
    }
    items
}

/// The inbox header for the open items of the journal, the same text as `Inbox::header`.
pub fn waiting_header(events: &[Recorded]) -> String {
    format!("Waiting for you: {}", waiting_from_events(events).len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_word::{Origin, PlanChange, RouteRefusal, RuleClass, WordRecorder};

    fn open(name: &str) -> Result<(TestDir, Core), String> {
        let dir = TestDir::new("inbox", name).map_err(|e| e.to_string())?;
        let core = Core::open(&dir.join("journal.jsonl")).map_err(|e| e.to_string())?;
        Ok((dir, core))
    }

    fn data_of(core: &Core, kind: &str) -> Vec<(Option<String>, Value)> {
        let found = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .filter(|e| e.kind == kind);
        found
            .map(|e| (e.unit.clone(), e.data.clone().unwrap_or(Value::Null)))
            .collect()
    }

    #[test]
    fn question_and_plan_item_are_recorded_with_their_fields() -> Result<(), String> {
        let (_dir, mut core) = open("added")?;
        let options = vec!["a".to_string(), "b".to_string()];
        let q = InboxItem::question("q", "p1", "Which?", "U-9", options, 1, Some("U-9".into()));
        let q = q.map_err(|e| format!("{e:?}"))?;
        let plan = InboxItem::plan_item("pi", "p1", "Defer?", "PI-7", PlanChange::Defer);
        let plan = plan.map_err(|e| format!("{e:?}"))?;
        record_item(&mut core, &q).map_err(|e| e.to_string())?;
        record_item(&mut core, &plan).map_err(|e| e.to_string())?;
        let got = data_of(&core, "inbox_item_added");
        let want_q = json!({"id": "q", "project": "p1", "kind": "view_question", "title": "Which?",
            "subject": "U-9", "options": ["a", "b"], "recommended": 1, "plan_change": null});
        assert_eq!(got[0], (Some("U-9".to_string()), want_q));
        assert_eq!(got[1].0, None);
        assert_eq!(got[1].1["kind"], "plan_item_change");
        assert_eq!(
            (got[1].1["subject"].as_str(), got[1].1["recommended"].is_null()),
            (Some("PI-7"), true)
        );
        assert_eq!(
            core.events_after(0)
                .iter()
                .filter(|r| r.event().who.role == Role::Program)
                .count(),
            3
        );
        assert_eq!(got[1].1["plan_change"], "defer");
        let added = core.events_after(0).iter().map(Recorded::event);
        let mut added = added.filter(|e| e.kind == "inbox_item_added");
        assert!(added.all(|e| e.project == "p1"));
        Ok(())
    }

    #[test]
    fn answer_is_recorded_with_its_choice() -> Result<(), String> {
        let (_dir, mut core) = open("answered")?;
        let mut inbox = Inbox::default();
        let options = vec!["a".to_string(), "b".to_string()];
        let q = InboxItem::question("q", "p1", "Which?", "U-9", options, 0, Some("U-9".into()));
        inbox
            .add(q.map_err(|e| format!("{e:?}"))?)
            .map_err(|e| format!("{e:?}"))?;
        let origin = Origin::OwnerPanel { panel: "main".into() };
        let text = "the \"second\"\none".to_string();
        let a = inbox.answer(
            "q",
            origin,
            Some(1),
            text.clone(),
            5,
            None,
            None,
            &mut WordRecorder::new(),
        );
        let a = a.map_err(|e| format!("{e:?}"))?;
        record_answer(&mut core, &a).map_err(|e| e.to_string())?;
        let got = data_of(&core, "inbox_item_answered");
        assert_eq!(
            (got.len(), got[0].1["item_id"].as_str(), got[0].1["choice"].as_u64()),
            (1, Some("q"), Some(1))
        );
        assert_eq!(got[0].1["unit_to_release"].as_str(), Some("U-9"));
        assert_eq!(got[0].1["word"]["text"].as_str(), Some(text.as_str()));
        assert_eq!(answered_event(&a).project, KAPEL_WIDE);
        let last = core.events_after(0).last().map(|r| r.event().project.as_str());
        assert_eq!(last, Some(KAPEL_WIDE));
        Ok(())
    }

    fn question(id: &str) -> Result<InboxItem, String> {
        let options = vec!["a".to_string(), "b".to_string()];
        InboxItem::question(id, "p1", "Which?", "U-9", options, 0, Some("U-9".into())).map_err(|e| format!("{e:?}"))
    }

    fn three_added_one_answered(core: &mut Core) -> Result<Inbox, String> {
        let mut inbox = Inbox::default();
        for id in ["q1", "q2", "q3"] {
            record_item(core, &question(id)?).map_err(|e| e.to_string())?;
        }
        inbox.add(question("q2")?).map_err(|e| format!("{e:?}"))?;
        inbox.add(question("q3")?).map_err(|e| format!("{e:?}"))?;
        let mut first = Inbox::default();
        first.add(question("q1")?).map_err(|e| format!("{e:?}"))?;
        let origin = Origin::OwnerPanel { panel: "main".into() };
        let a = first.answer(
            "q1",
            origin,
            Some(0),
            "a".into(),
            5,
            None,
            None,
            &mut WordRecorder::new(),
        );
        record_answer(core, &a.map_err(|e| format!("{e:?}"))?).map_err(|e| e.to_string())?;
        Ok(inbox)
    }

    #[test]
    fn three_added_and_one_answered_leave_two_and_the_header_matches() -> Result<(), String> {
        let (_dir, mut core) = open("waiting")?;
        let inbox = three_added_one_answered(&mut core)?;
        let waiting = waiting_from_events(core.events_after(0));
        let ids: Vec<&str> = waiting.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["q2", "q3"]);
        assert_eq!(waiting[0].kind, "view_question");
        assert_eq!(waiting[0].waits_unit.as_deref(), Some("U-9"));
        assert_eq!(waiting_header(core.events_after(0)), inbox.header());
        Ok(())
    }

    #[test]
    fn restarted_journal_gives_the_same_list() -> Result<(), String> {
        let (_dir, mut core) = open("restart")?;
        three_added_one_answered(&mut core)?;
        let before = waiting_from_events(core.events_after(0));
        let path = core.path().to_path_buf();
        drop(core);
        let reopened = Core::open(&path).map_err(|e| e.to_string())?;
        assert_eq!(waiting_from_events(reopened.events_after(0)), before);
        Ok(())
    }

    fn ask(asker: Role, class: Option<RuleClass>) -> Question {
        let (session, project, text) = ("s1".to_string(), "p1".to_string(), "Run rm?".to_string());
        Question {
            asker,
            session,
            project,
            text,
            class,
            ask_rule: true,
            call: None,
        }
    }

    #[test]
    fn security_ask_is_recorded_and_waiting() -> Result<(), String> {
        let (_dir, mut core) = open("raise-security")?;
        let mut inbox = Inbox::default();
        let q = ask(Role::Executor, Some(RuleClass::Security));
        let routed = raise_question(&mut core, &mut inbox, &q, "i1").map_err(|e| format!("{e:?}"))?;
        assert_eq!(routed, Route::OwnerInbox(kapel_word::InboxKind::SecurityPermission));
        assert_eq!(data_of(&core, "inbox_item_added").len(), 1);
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!((waiting.len(), waiting[0].kind.as_str()), (1, "security_permission"));
        Ok(())
    }

    #[test]
    fn executor_question_and_refused_route_record_nothing() -> Result<(), String> {
        let (_dir, mut core) = open("raise-none")?;
        let mut inbox = Inbox::default();
        let executor = ask(Role::Executor, None);
        let routed = raise_question(&mut core, &mut inbox, &executor, "i1").map_err(|e| format!("{e:?}"))?;
        assert_eq!(routed, Route::ToCenter);
        let center = ask(Role::Center, None);
        let routed = raise_question(&mut core, &mut inbox, &center, "i2").map_err(|e| format!("{e:?}"))?;
        assert_eq!(routed, Route::Refused(RouteRefusal::OutsideFourOccasions));
        assert!(data_of(&core, "inbox_item_added").is_empty());
        Ok(())
    }
}

#[cfg(test)]
mod release_tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_word::{Origin, WordRecorder};

    #[test]
    fn an_answer_releases_every_unit_whose_decision_named_the_item() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("inbox", "release")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        for unit in ["U-1", "U-2", "U-2", "U-3"] {
            let data = json!({"outcome": "ask", "item_id": "center-5"});
            core.record(draft_in("p", "center_decision", Role::Center, Some(unit), data))?;
        }
        let other = json!({"outcome": "ask", "item_id": "center-6"});
        core.record(draft_in("p", "center_decision", Role::Center, Some("U-4"), other))?;
        let mut inbox = Inbox::default();
        let options = vec!["a".to_string(), "b".to_string()];
        let q = InboxItem::question("center-5", "p", "Which?", "U-1", options, 0, Some("U-1".into()));
        inbox
            .add(q.map_err(|e| format!("{e:?}"))?)
            .map_err(|e| format!("{e:?}"))?;
        let origin = Origin::OwnerPanel { panel: "main".into() };
        let a = inbox.answer(
            "center-5",
            origin,
            Some(0),
            "a".into(),
            5,
            None,
            None,
            &mut WordRecorder::new(),
        );
        let a = a.map_err(|e| format!("{e:?}"))?;
        record_answer(&mut core, &a)?;
        let events = core.events_after(0).iter().map(Recorded::event);
        let answered = events.filter(|e| e.kind == "inbox_item_answered");
        let got: Vec<_> = answered.filter_map(|e| e.data.as_ref()).collect();
        let released: Vec<_> = got
            .iter()
            .map(|d| (d["item_id"].as_str(), d["unit_to_release"].as_str()))
            .collect();
        assert_eq!(
            released,
            [
                (Some("center-5"), Some("U-1")),
                (Some("center-5"), Some("U-2")),
                (Some("center-5"), Some("U-3"))
            ]
        );
        Ok(())
    }
}
