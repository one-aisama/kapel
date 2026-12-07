//! The outcome of a plan item at the end of a wave is checked and recorded (R-043, R-044, R-045).

use crate::base::draft_in;
use crate::word::words_from_events;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::{Item, ItemOutcome, OutcomeError, PlanFile, check_outcome};
use kapel_word::{ProtectedAction, Subject, authorize};
use serde_json::json;
use std::fmt;

/// The outcome asked for one item of the plan.
#[derive(Debug, Clone, Copy)]
pub struct OutcomeAsk<'a> {
    pub item: &'a str,
    pub outcome: ItemOutcome,
    pub reason: &'a str,
    /// The new wording; needed for an override and not recorded for any other outcome.
    pub new_title: Option<&'a str>,
}

/// Why an outcome was not recorded.
#[derive(Debug)]
pub enum ItemOutcomeError {
    UnknownItem(String),
    Refused(OutcomeError),
    /// An override needs a new title that is not blank.
    TitleRequired,
    Core(CoreError),
}

impl fmt::Display for ItemOutcomeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownItem(item) => write!(f, "no item {item} in the plan"),
            Self::Refused(why) => f.write_str(match why {
                OutcomeError::OwnerWordRequired => "this outcome needs the owner's word",
                OutcomeError::ReasonRequired => "a reason is needed",
                OutcomeError::RoleNotAllowed => "this role may not record an outcome",
            }),
            Self::TitleRequired => f.write_str("an override needs a new title"),
            Self::Core(e) => e.fmt(f),
        }
    }
}

/// Checks the outcome and records it with the old wording of the item; a refusal records nothing.
pub fn record(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    ask: &OutcomeAsk<'_>,
    who: Role,
    session: &str,
) -> Result<(), ItemOutcomeError> {
    let found = plan.items.iter().find(|i| i.id == ask.item);
    let item = found.ok_or_else(|| ItemOutcomeError::UnknownItem(ask.item.to_string()))?;
    let word = owner_allows(core, project, item, ask.outcome);
    check_outcome(item, ask.outcome, who, word, ask.reason).map_err(ItemOutcomeError::Refused)?;
    let title = match ask.outcome {
        ItemOutcome::Override => {
            let new = ask.new_title.filter(|t| !t.trim().is_empty());
            Some(new.ok_or(ItemOutcomeError::TitleRequired)?)
        }
        _ => None,
    };
    let data = json!({
        "item": item.id,
        "wave": plan.wave,
        "outcome": ask.outcome,
        "reason": ask.reason,
        "title": title,
        "old_title": item.title,
    });
    let mut event = draft_in(project, "item_outcome", who, None, data);
    event.who.session = Some(session.to_string());
    core.record(event).map(drop).map_err(ItemOutcomeError::Core)
}

/// Whether the journal holds an owner word that allows this outcome of the item.
fn owner_allows(core: &Core, project: &str, item: &Item, outcome: ItemOutcome) -> bool {
    let action = match outcome {
        ItemOutcome::Withdraw => ProtectedAction::WithdrawOwnerViewItem,
        ItemOutcome::Override => ProtectedAction::OverrideOwnerViewItem,
        ItemOutcome::Defer => ProtectedAction::DeferOwnerViewItem,
        ItemOutcome::Continue | ItemOutcome::CutFiner => return false,
    };
    let events = core.events_after(0);
    let answered = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "inbox_item_answered");
    let inbox = answered.filter_map(|e| serde_json::from_value(e.data.as_ref()?.get("word")?.clone()).ok());
    let subject = Subject {
        project: project.to_string(),
        target: item.id.clone(),
    };
    let allows = |w| authorize(action, &subject, Some(&w)).is_ok();
    words_from_events(events).into_iter().chain(inbox).any(allows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::word::record_word;
    use kapel_plan::parse_plan;
    use kapel_word::{OwnerWord, PlanChange, Verdict, WordKind};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    use ItemOutcome::{Continue, CutFiner, Defer, Override, Withdraw};

    fn setup(name: &str, view: bool) -> R<(TestDir, Core, PlanFile)> {
        let dir = TestDir::new("itemoutcome", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let text = format!("wave=3\n[[item]]\nid='P'\ntitle='old'\nwave=3\nview={view}\n");
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, plan))
    }

    fn run(core: &mut Core, plan: &PlanFile, outcome: ItemOutcome, title: &str) -> Result<(), ItemOutcomeError> {
        let ask = OutcomeAsk {
            item: "P",
            outcome,
            reason: "why",
            new_title: Some(title),
        };
        record(core, "web", plan, &ask, Role::Center, "s-1")
    }

    #[test]
    fn all_five_outcomes_of_a_technical_item_are_recorded_and_override_keeps_the_old_wording() -> R {
        let (_dir, mut core, plan) = setup("five", false)?;
        let before = core.events_after(0).len();
        let blank = run(&mut core, &plan, Override, "  ");
        assert!(matches!(blank, Err(ItemOutcomeError::TitleRequired)));
        assert_eq!(core.events_after(0).len(), before);
        for outcome in [Continue, CutFiner, Override, Withdraw, Defer] {
            run(&mut core, &plan, outcome, "new").map_err(|e| format!("{e:?}"))?;
            let title = (outcome == Override).then_some("new");
            let want = json!({"item": "P", "wave": 3, "outcome": outcome, "reason": "why",
                "title": title, "old_title": "old"});
            let last = core.events_after(0).last().ok_or("no record")?;
            assert_eq!(last.event().data, Some(want));
        }
        assert_eq!(core.events_after(0).len(), before + 5);
        Ok(())
    }

    #[test]
    fn refusals_are_told_in_plain_words() {
        use OutcomeError::{OwnerWordRequired, ReasonRequired, RoleNotAllowed};
        let cases = [
            (ItemOutcomeError::UnknownItem("P".into()), "no item P in the plan"),
            (
                ItemOutcomeError::Refused(OwnerWordRequired),
                "this outcome needs the owner's word",
            ),
            (ItemOutcomeError::Refused(ReasonRequired), "a reason is needed"),
            (
                ItemOutcomeError::Refused(RoleNotAllowed),
                "this role may not record an outcome",
            ),
            (ItemOutcomeError::TitleRequired, "an override needs a new title"),
        ];
        for (error, words) in cases {
            assert_eq!(error.to_string(), words);
        }
    }

    #[test]
    fn a_view_item_needs_the_word_for_the_same_change() -> R {
        let changes = [
            (Withdraw, PlanChange::Withdraw),
            (Override, PlanChange::Override),
            (Defer, PlanChange::Defer),
        ];
        for (outcome, change) in changes {
            let (_dir, mut core, plan) = setup(&format!("view{outcome:?}"), true)?;
            let before = core.events_after(0).len();
            let refused = run(&mut core, &plan, outcome, "new");
            let needs = OutcomeError::OwnerWordRequired;
            assert!(matches!(refused, Err(ItemOutcomeError::Refused(e)) if e == needs));
            assert_eq!(core.events_after(0).len(), before);
            let word = OwnerWord {
                kind: WordKind::PlanItem,
                text: "ok".to_string(),
                subject: Subject {
                    project: "web".to_string(),
                    target: "P".to_string(),
                },
                at_ms: 1,
                verdict: Some(Verdict::Yes),
                reason: None,
                plan_change: Some(change),
            };
            record_word(&mut core, &word)?;
            run(&mut core, &plan, outcome, "new").map_err(|e| format!("{e:?}"))?;
            assert_eq!(core.events_after(0).len(), before + 2);
        }
        Ok(())
    }
}
