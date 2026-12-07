//! Which ended wave waits for the center's review, which of its open items need an analysis, and the task text (R-043).

use crate::centerfacts::NO_SHELL;
use kapel_journal::{Event, Recorded, State};
use kapel_model::UnitStatus;
use kapel_plan::PlanFile;
use serde_json::Value;

const PREAMBLE: &str = "You are the center of this project's build; a wave has ended with open items. \
Rebuild the near plan anew from the goal and the requirements. You only read and decide, the program carries the \
decision out.";

const ANSWER_FORMAT: &str = r#"Your final text is your decision: the first line is `DECISION: wave`, then one JSON object and nothing after it:
DECISION: wave
{"items":[{"item":"<item id>","outcome":"continue","reason":"why","analysis":"why it does not move","title":"new wording"}]}
Give each open item exactly one outcome: continue, cut_finer, override, withdraw or defer. A stalled item needs an analysis; an override needs a title, the new wording of the item. Withdraw, override and defer of an item with the owner's view need the owner's word.
"#;

/// An ended wave that waits for its review; `seq` is the journal seq of its wave_ended event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub wave: u64,
    pub seq: u64,
    pub items: Vec<String>,
}

/// The items that a wave_ended event lists as open.
fn listed(event: &Event) -> impl Iterator<Item = &str> {
    let items = event.data.as_ref().and_then(|d| d["open_items"].as_array());
    items.into_iter().flatten().filter_map(Value::as_str)
}

fn of_project<'a>(events: &'a [Recorded], project: &'a str) -> impl DoubleEndedIterator<Item = &'a Event> {
    events.iter().map(Recorded::event).filter(move |e| e.project == project)
}

/// The latest ended wave of the project with open items, unless it was reviewed or its review was given up.
pub fn pending(events: &[Recorded], project: &str) -> Option<Review> {
    let mut ends = of_project(events, project).rev();
    let end = ends.find(|e| e.kind == "wave_ended" && listed(e).next().is_some())?;
    let closed = of_project(events, project)
        .any(|e| matches!(e.kind.as_str(), "wave_reviewed" | "wave_review_gave_up") && e.cause == Some(end.seq));
    let review = Review {
        wave: end.data.as_ref()?["wave"].as_u64()?,
        seq: end.seq,
        items: listed(end).map(str::to_string).collect(),
    };
    (!closed).then_some(review)
}

/// The open items that need an analysis: recorded as stalled after the end of this wave, or listed as open by
/// at least `no_movement_waves` ended waves up to this one.
pub fn stalled(events: &[Recorded], project: &str, plan: &PlanFile, review: &Review) -> Vec<String> {
    let stalled = |item: &str| {
        let recorded = of_project(events, project).any(|e| {
            e.kind == "item_stalled" && e.seq > review.seq && e.data.as_ref().is_some_and(|d| d["item"] == item)
        });
        let ends = of_project(events, project)
            .filter(|e| e.kind == "wave_ended" && e.seq <= review.seq && listed(e).any(|i| i == item));
        recorded || ends.count() >= plan.settings.no_movement_waves as usize
    };
    review.items.iter().filter(|i| stalled(i)).cloned().collect()
}

/// The whole task of a center session that reviews an ended wave.
pub fn prompt(events: &[Recorded], project: &str, plan: &PlanFile, review: &Review) -> String {
    let state = State::from_events(events);
    let need = stalled(events, project, plan, review);
    let mut text = format!("{PREAMBLE}\n{NO_SHELL}\n\nEnded wave: {}\n", review.wave);
    for id in &review.items {
        text += &format!("\nPlan item {id}");
        if let Some(item) = plan.items.iter().find(|i| i.id == *id) {
            let view = if item.view { "yes" } else { "no" };
            text += &format!(": {}\nOwner's view: {view}", item.title);
        }
        let analysis = if need.contains(id) {
            "yes, give an analysis"
        } else {
            "no"
        };
        text += &format!("\nStalled: {analysis}\n");
        for unit in plan.units.iter().filter(|u| u.item == *id) {
            let status = state.status_in(project, &unit.id).unwrap_or(UnitStatus::InList);
            text += &format!("Unit {} ({}): {}\n", unit.id, status.label(), unit.title);
        }
    }
    text + &format!("\n## Answer\n{ANSWER_FORMAT}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn note(core: &mut Core, project: &str, kind: &str, cause: Option<u64>, data: Value) -> R {
        let mut event = draft_in(project, kind, Role::Program, None, data);
        event.cause = cause;
        core.record(event)?;
        Ok(())
    }

    fn end(core: &mut Core, project: &str, wave: u32, open: &[&str]) -> R<u64> {
        note(
            core,
            project,
            "wave_ended",
            None,
            json!({"wave": wave, "open_items": open}),
        )?;
        Ok(core.events_after(0).last().ok_or("no event")?.event().seq)
    }

    #[test]
    fn the_latest_end_with_open_items_waits_until_reviewed_or_given_up() -> R {
        for closing in ["wave_reviewed", "wave_review_gave_up"] {
            let dir = TestDir::new("wavereview", closing)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            assert_eq!(pending(core.events_after(0), "p"), None);
            let first = end(&mut core, "p", 1, &["P-1"])?;
            let seq = end(&mut core, "p", 2, &["P-2", "P-3"])?;
            end(&mut core, "p", 3, &[])?;
            end(&mut core, "other", 4, &["P-9"])?;
            note(&mut core, "p", closing, Some(first), json!({}))?;
            note(&mut core, "other", closing, Some(seq), json!({}))?;
            let items = vec!["P-2".to_string(), "P-3".to_string()];
            assert_eq!(pending(core.events_after(0), "p"), Some(Review { wave: 2, seq, items }));
            note(&mut core, "p", closing, Some(seq), json!({}))?;
            assert_eq!(pending(core.events_after(0), "p"), None);
        }
        Ok(())
    }

    #[test]
    fn an_open_item_is_stalled_by_its_record_or_by_the_count_of_ends_that_list_it() -> R {
        let dir = TestDir::new("wavereview", "stalled")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut plan = kapel_plan::parse_plan("wave=3").map_err(|e| format!("{e:?}"))?;
        note(&mut core, "p", "item_stalled", None, json!({"item": "P-2"}))?;
        end(&mut core, "p", 2, &["P-1"])?;
        end(&mut core, "other", 2, &["P-2"])?;
        end(&mut core, "p", 3, &["P-1", "P-2", "P-3"])?;
        note(&mut core, "p", "item_stalled", None, json!({"item": "P-3"}))?;
        note(&mut core, "other", "item_stalled", None, json!({"item": "P-2"}))?;
        let events = core.events_after(0);
        let review = pending(events, "p").ok_or("no review")?;
        assert_eq!(stalled(events, "p", &plan, &review), ["P-1", "P-3"]);
        plan.settings.no_movement_waves = 3;
        assert_eq!(stalled(events, "p", &plan, &review), ["P-3"]);
        Ok(())
    }

    #[test]
    fn the_prompt_lists_items_units_stalled_marks_and_the_answer_format() -> R {
        let dir = TestDir::new("wavereview", "prompt")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = "wave=3
item=[{id='P-1',title='first item',wave=3,view=true},{id='P-2',title='second item',wave=3}]
unit=[{id='U-1',item='P-1',title='one',what='w',files=[],size=1},
    {id='U-2',item='P-1',title='two',what='w',files=[],size=1}]";
        let plan = kapel_plan::parse_plan(text).map_err(|e| format!("{e:?}"))?;
        end(&mut core, "p", 2, &["P-1"])?;
        end(&mut core, "p", 3, &["P-1", "P-2"])?;
        core.record(draft_in(
            "p",
            "status",
            Role::Program,
            Some("U-1"),
            json!({"status": "stuck"}),
        ))?;
        let events = core.events_after(0);
        let review = pending(events, "p").ok_or("no review")?;
        let items = "Ended wave: 3\n\
            \nPlan item P-1: first item\nOwner's view: yes\nStalled: yes, give an analysis\n\
            Unit U-1 (stuck): one\nUnit U-2 (in list): two\n\
            \nPlan item P-2: second item\nOwner's view: no\nStalled: no\n\n## Answer\n";
        let text = prompt(events, "p", &plan, &review);
        assert_eq!(text, format!("{PREAMBLE}\n{NO_SHELL}\n\n{items}{ANSWER_FORMAT}"));
        let parts = [
            "DECISION: wave\n{\"items\":[{\"item\"",
            "continue, cut_finer, override, withdraw or defer",
            "Withdraw, override and defer of an item with the owner's view need the owner's word",
        ];
        assert!(parts.iter().all(|part| text.contains(part)));
        Ok(())
    }
}
