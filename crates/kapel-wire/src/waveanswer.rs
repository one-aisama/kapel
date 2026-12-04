//! The `DECISION: wave` answer of a wave review, parsed, checked and recorded (R-043).

use crate::base::draft_in;
use crate::centerapply::ApplyError;
use crate::itemoutcome::{ItemOutcomeError, OutcomeAsk, record};
use crate::plan::record_plan_change;
use crate::status::{MoveRecordError, record_move_in};
use crate::wavereview::{Review, stalled};
use crate::withdraw::WithdrawApplyError;
use crate::withdrawfacts::withdraw_from_journal;
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{ItemOutcome, MoveProof, PlanFile, check_move};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    items: Vec<WaveEntry>,
}

/// What the center answered about one open item of the wave.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaveEntry {
    pub item: String,
    pub outcome: ItemOutcome,
    #[serde(default)]
    pub reason: String,
    /// Why the item does not move; never blank for a stalled item.
    pub analysis: Option<String>,
    /// The new wording of an overridden item.
    pub title: Option<String>,
}

/// Reads the line `DECISION: wave` and one JSON object: each open item of the review has exactly one outcome, no
/// other item is named, and each item of `stalled` has an analysis.
pub fn parse(review: &Review, stalled: &[String], text: &str) -> Result<Vec<WaveEntry>, String> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    // serde also reads a struct from an array, so the object form is checked here.
    if first.trim_end() != "DECISION: wave" || !rest.trim_start().starts_with('{') {
        return Err("the answer must be the line `DECISION: wave` and then one JSON object".to_string());
    }
    let answer: Answer = serde_json::from_str(rest).map_err(|e| format!("bad decision JSON: {e}"))?;
    if let Some(other) = answer.items.iter().find(|e| !review.items.contains(&e.item)) {
        return Err(format!("item {} is not open in this wave", other.item));
    }
    for id in &review.items {
        let count = answer.items.iter().filter(|e| e.item == *id).count();
        if count != 1 {
            return Err(format!("item {id} needs exactly one outcome, got {count}"));
        }
    }
    let unexplained = answer
        .items
        .iter()
        .find(|e| stalled.contains(&e.item) && e.analysis.as_deref().is_none_or(|a| a.trim().is_empty()));
    if let Some(entry) = unexplained {
        return Err(format!("stalled item {} needs an analysis", entry.item));
    }
    Ok(answer.items)
}

const NO_PROOF: MoveProof = MoveProof {
    merged: false,
    full_run_green: false,
};

/// Records the center's answer to the review of an ended wave, in one batch; a refusal records nothing.
pub fn apply(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    session: &str,
    review: &Review,
    text: &str,
) -> Result<(), ApplyError> {
    let need = stalled(core.events_after(0), project, plan, review);
    let entries = parse(review, &need, text).map_err(ApplyError::Refused)?;
    let event = |kind: &str, data: Value| {
        let mut event = draft_in(project, kind, Role::Center, None, data);
        event.who.session = Some(session.to_string());
        event.cause = Some(review.seq);
        event
    };
    core.batch(|core| {
        for entry in &entries {
            let id = entry.item.as_str();
            if need.contains(&entry.item) {
                let data = json!({"item": id, "wave": review.wave, "analysis": entry.analysis});
                core.record(event("stalled_analysis", data))?;
            }
            let ask = OutcomeAsk {
                item: id,
                outcome: entry.outcome,
                reason: &entry.reason,
                new_title: entry.title.as_deref(),
            };
            record(core, project, plan, &ask, Role::Center, session).map_err(|e| match e {
                ItemOutcomeError::Core(e) => ApplyError::from(e),
                e => ApplyError::Refused(format!("item {id}: {e:?}")),
            })?;
            if entry.outcome == ItemOutcome::Withdraw {
                drop_units(core, project, plan, id, &entry.reason)?;
            }
        }
        core.record(event("wave_reviewed", json!({"wave": review.wave})))?;
        Ok(())
    })
}

/// Drops each unit of the withdrawn item that can still be dropped and records its removal from the plan.
fn drop_units(core: &mut Core, project: &str, plan: &PlanFile, item: &str, reason: &str) -> Result<(), ApplyError> {
    let failed = |e: &dyn std::fmt::Debug| ApplyError::Failed(format!("{e:?}"));
    for unit in plan.units.iter().filter(|u| u.item == item) {
        let id = unit.id.as_str();
        let status = State::from_events(core.events_after(0)).status_in(project, id);
        // A unit never listed is not done either; it enters the list so that it can be dropped.
        if status.is_none() {
            let listed = record_move_in(core, project, id, UnitStatus::InList, Role::Program, &NO_PROOF);
            listed.map_err(|e| failed(&e))?;
        } else if check_move(status, UnitStatus::Dropped, Role::Center, &NO_PROOF).is_err() {
            continue;
        }
        let applied = withdraw_from_journal(core, project, id, Role::Center, reason);
        applied.map_err(|e| match e {
            WithdrawApplyError::Plan(_) | WithdrawApplyError::Move(MoveRecordError::Move(_)) => {
                ApplyError::Refused(format!("unit {id}: {e:?}"))
            }
            _ => failed(&e),
        })?;
        let parent = [item.to_string()];
        let affects = kapel_plan::affects(plan, id);
        let changed = record_plan_change(core, project, "removed", id, &parent, Role::Center, reason, &affects);
        changed.map_err(|e| failed(&e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wavereview::pending;

    const FIRST: &str = r#"{"item":"P-1","outcome":"cut_finer","reason":"why","analysis":"blocked"}"#;
    const SECOND: &str = r#"{"item":"P-2","outcome":"continue"}"#;

    fn parsed(items: &[&str]) -> Result<Vec<WaveEntry>, String> {
        let review = Review {
            wave: 1,
            seq: 7,
            items: vec!["P-1".to_string(), "P-2".to_string()],
        };
        let text = format!("DECISION: wave\n{{\"items\":[{}]}}", items.join(","));
        parse(&review, &["P-1".to_string()], &text)
    }

    #[test]
    fn a_good_answer_is_read() {
        let first = WaveEntry {
            item: "P-1".to_string(),
            outcome: ItemOutcome::CutFiner,
            reason: "why".to_string(),
            analysis: Some("blocked".to_string()),
            title: None,
        };
        let second = WaveEntry {
            item: "P-2".to_string(),
            outcome: ItemOutcome::Continue,
            reason: String::new(),
            analysis: None,
            title: None,
        };
        assert_eq!(parsed(&[FIRST, SECOND]), Ok(vec![first, second]));
    }

    #[test]
    fn a_missing_item_another_item_and_a_missing_analysis_are_refused() {
        let other = SECOND.replace("P-2", "P-9");
        let blank = FIRST.replace("blocked", " ");
        let absent = FIRST.replace(r#","analysis":"blocked""#, "");
        let cases: [(&[&str], &str); 4] = [
            (&[FIRST], "item P-2 needs exactly one outcome, got 0"),
            (&[FIRST, SECOND, &other], "item P-9 is not open"),
            (&[&blank, SECOND], "stalled item P-1 needs an analysis"),
            (&[&absent, SECOND], "stalled item P-1 needs an analysis"),
        ];
        for (items, why) in cases {
            let got = parsed(items);
            assert!(matches!(&got, Err(e) if e.contains(why)), "{items:?}: {got:?}");
        }
    }

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// Applies the five outcomes to an ended wave over P-1..P-5, where P-1 is stalled, U-1 was never listed and
    /// U-2 is merged; gives the result and the journal before and after.
    fn applied(name: &str, view: bool) -> R<(Result<(), ApplyError>, usize, Core)> {
        let dir = TestDir::new("waveanswer", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut text = String::from("wave=1\n");
        for n in 1..=5 {
            text += &format!("[[item]]\nid='P-{n}'\ntitle='t'\nwave=1\nview={view}\n");
        }
        for n in 1..=2 {
            text += &format!("[[unit]]\nid='U-{n}'\nitem='P-4'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        }
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        use UnitStatus::{AtGate, InList, InMergeQueue, Merged, Running};
        for to in [InList, Running, AtGate, InMergeQueue, Merged] {
            record_move_in(&mut core, "web", "U-2", to, Role::Program, &NO_PROOF).map_err(|e| format!("{e:?}"))?;
        }
        let open = json!({"wave": 1, "open_items": ["P-1", "P-2", "P-3", "P-4", "P-5"]});
        core.record(draft_in("web", "wave_ended", Role::Program, None, open))?;
        let stall = json!({"item": "P-1"});
        core.record(draft_in("web", "item_stalled", Role::Program, None, stall))?;
        let review = pending(core.events_after(0), "web").ok_or("no review")?;
        let outcomes = ["continue", "cut_finer", "override", "withdraw", "defer"];
        let items: Vec<Value> = (1..=5)
            .map(|n| {
                json!({"item": format!("P-{n}"), "outcome": outcomes[n - 1], "reason": "why",
                    "analysis": "blocked", "title": "new"})
            })
            .collect();
        let answer = format!("DECISION: wave\n{}", json!({"items": items}));
        let before = core.events_after(0).len();
        let result = apply(&mut core, "web", &plan, "s-1", &review, &answer);
        Ok((result, before, core))
    }

    #[test]
    fn the_outcomes_are_recorded_and_the_withdrawn_item_loses_its_open_units() -> R {
        let (result, before, core) = applied("five", false)?;
        assert_eq!(result, Ok(()));
        let new: Vec<_> = core.events_after(0)[before..].iter().map(|r| r.event()).collect();
        let of = |kind: &str| new.iter().filter(|e| e.kind == kind).collect::<Vec<_>>();
        assert_eq!(of("item_outcome").len(), 5);
        let analysis = json!({"item": "P-1", "wave": 1, "analysis": "blocked"});
        assert_eq!(of("stalled_analysis")[0].data, Some(analysis));
        let removed: Vec<_> = of("plan_change").iter().filter_map(|e| e.unit.as_deref()).collect();
        assert_eq!(removed, ["U-1"]);
        let last = new.last().ok_or("no record")?;
        // Before the answer the journal ends with wave_ended and item_stalled.
        let end = core.events_after(0)[before - 2].event().seq;
        assert_eq!((last.kind.as_str(), last.cause), ("wave_reviewed", Some(end)));
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("web", "U-1"), Some(UnitStatus::Dropped));
        assert_eq!(state.status_in("web", "U-2"), Some(UnitStatus::Merged));
        Ok(())
    }

    #[test]
    fn a_view_item_without_the_owner_word_records_nothing() -> R {
        let (result, before, core) = applied("view", true)?;
        assert!(matches!(result, Err(ApplyError::Refused(r)) if r.contains("OwnerWordRequired")));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
