//! The owner's answer to an inbox item, copied to its open twins.

use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_word::{Answer, Inbox, InboxItem, Verdict, WordRecorder};

/// The answer to `item` and the same answer to each open twin of it, every one on its own item and unit.
pub(crate) fn answers(
    core: &Core,
    id: &str,
    item: InboxItem,
    choice: Option<usize>,
    words: String,
    (verdict, reason): (Option<Verdict>, Option<String>),
    now_ms: u64,
) -> Result<Vec<Answer>, Refusal> {
    let refused = |e: &dyn ToString| Refusal::Refused(e.to_string());
    let twins = crate::notices::open_twins(core.events_after(0), id);
    let twins = twins.into_iter().map(|twin| InboxItem {
        id: twin.id,
        title: twin.title,
        waits_unit: twin.waits_unit,
        ..item.clone()
    });
    let mut answers = Vec::new();
    for item in std::iter::once(item.clone()).chain(twins.collect::<Vec<_>>()) {
        let item_id = item.id.clone();
        let mut inbox = Inbox::default();
        inbox.add(item).map_err(|e| refused(&e))?;
        let (words, reason) = (words.clone(), reason.clone());
        let origin = crate::answer::panel();
        let answer = inbox.answer(
            &item_id,
            origin,
            choice,
            words,
            now_ms,
            verdict,
            reason,
            &mut WordRecorder::new(),
        );
        answers.push(answer.map_err(|e| refused(&e))?);
    }
    Ok(answers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_link::Reply;

    type R = Result<(), Box<dyn std::error::Error>>;

    struct NoLive;

    impl crate::live::Live for NoLive {}

    #[test]
    fn an_answer_to_a_question_answers_its_open_twins_and_leaves_others() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-twins-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let both = || vec!["a".to_string(), "b".to_string()];
        let asks = [
            ("i1", "One", both(), "U-1"),
            ("i2", "Two", both(), "U-2"),
            ("i3", "Three", vec!["a".into(), "c".into()], "U-3"),
        ];
        for (id, title, options, unit) in asks {
            let item = InboxItem::question(id, "p", title, "U-9", options, 0, Some(unit.into()));
            kapel_wire::inbox::record_item(&mut core, &item.map_err(|e| format!("{e:?}"))?)?;
        }
        let choice = Reply::Choice {
            index: 1,
            text: "b".into(),
        };
        crate::answer::answer(&mut core, &mut NoLive, "inbox/i1", &choice, 5).map_err(|e| format!("{e:?}"))?;
        let open = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        assert_eq!(open.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["i3"]);
        let events = core.events_after(0).iter().map(|r| r.event());
        let answered: Vec<_> = events.filter(|e| e.kind == "inbox_item_answered").collect();
        let released = answered
            .iter()
            .map(|e| e.data.as_ref().and_then(|d| d["unit_to_release"].as_str()));
        assert_eq!(released.collect::<Vec<_>>(), [Some("U-1"), Some("U-2")]);
        let words = core.events_after(0).iter().filter(|r| r.event().kind == "owner_word");
        assert_eq!(words.count(), 2);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
