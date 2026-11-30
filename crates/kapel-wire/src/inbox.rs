//! Inbox items and their answers recorded in the journal.

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Event;
use kapel_model::Role;
use kapel_word::{Answer, InboxItem};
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
    });
    draft("inbox_item_added", Role::Program, item.waits_unit.as_deref(), data)
}

/// The event for an answered item: the whole word is kept as in the word event, so the text is verbatim.
pub fn answered_event(a: &Answer) -> Event {
    let data = json!({
        "item_id": a.item_id,
        "choice": a.choice,
        "word": serde_json::to_value(&a.word).unwrap_or(Value::Null),
        "unit_to_release": a.unit_to_release,
    });
    draft("inbox_item_answered", Role::Owner, None, data)
}

/// Appends the new item to the journal.
pub fn record_item(core: &mut Core, item: &InboxItem) -> Result<(), CoreError> {
    core.record(item_added_event(item)).map(drop)
}

/// Appends the answer to the journal.
pub fn record_answer(core: &mut Core, a: &Answer) -> Result<(), CoreError> {
    core.record(answered_event(a)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_word::{Inbox, Origin, PlanChange, WordRecorder};

    fn open(name: &str) -> Result<(Core, std::path::PathBuf), String> {
        let path = std::env::temp_dir().join(format!("kapel-wire-inbox-{}-{name}.jsonl", std::process::id()));
        drop(std::fs::remove_file(&path));
        Core::open(&path).map(|c| (c, path.clone())).map_err(|e| e.to_string())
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
        let (mut core, path) = open("added")?;
        let options = vec!["a".to_string(), "b".to_string()];
        let q = InboxItem::question("q", "p1", "Which?", "U-9", options, 1, Some("U-9".into()));
        let q = q.map_err(|e| format!("{e:?}"))?;
        let plan = InboxItem::plan_item("pi", "p1", "Defer?", "PI-7", PlanChange::Defer);
        let plan = plan.map_err(|e| format!("{e:?}"))?;
        record_item(&mut core, &q).map_err(|e| e.to_string())?;
        record_item(&mut core, &plan).map_err(|e| e.to_string())?;
        let got = data_of(&core, "inbox_item_added");
        let want_q = json!({"id": "q", "project": "p1", "kind": "view_question", "title": "Which?",
            "subject": "U-9", "options": ["a", "b"], "recommended": 1});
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
        drop(std::fs::remove_file(path));
        Ok(())
    }

    #[test]
    fn answer_is_recorded_with_its_choice() -> Result<(), String> {
        let (mut core, path) = open("answered")?;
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
        drop(std::fs::remove_file(path));
        Ok(())
    }
}
