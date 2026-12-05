//! The owner's acts on a work of the structure page: withdraw a unit, add a remark (R-047, R-033).

use kapel_link::Action;

use crate::data::Refusal;
use crate::data::card::WorkState;
use crate::live::Live;
use crate::text::t;

impl Live {
    /// Withdraws the unit with the owner's word as the reason; no core action defers a unit.
    pub(super) fn set_work_state(&mut self, project: &str, work: &str, state: WorkState) -> Result<(), Refusal> {
        match state {
            WorkState::Removed => self.act(&Action::WithdrawUnit {
                project: project.to_owned(),
                unit: work.to_owned(),
                reason: t("card.hint_word"),
            }),
            _ => Err(Refusal::Unavailable),
        }
    }

    /// Sends the owner's remark about the product; the work only places it in the page.
    pub(super) fn add_remark(&mut self, project: &str, _work: &str, text: &str) -> Result<(), Refusal> {
        self.act(&Action::Remark {
            project: project.to_owned(),
            version: None,
            text: text.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError};

    use super::*;
    use crate::live::tests::live;

    #[test]
    fn a_removed_work_is_withdrawn_and_a_remark_is_sent() {
        let (mut source, sent) = live(
            Err(LinkError::Transport { reason: String::new() }),
            Ok(Done { seq: None }),
        );
        assert_eq!(source.set_work_state("p", "w", WorkState::Removed), Ok(()));
        assert_eq!(source.add_remark("p", "w", "more"), Ok(()));
        let withdraw = Action::WithdrawUnit {
            project: "p".to_owned(),
            unit: "w".to_owned(),
            reason: t("card.hint_word"),
        };
        let remark = Action::Remark {
            project: "p".to_owned(),
            version: None,
            text: "more".to_owned(),
        };
        assert_eq!(*sent.borrow(), [withdraw, remark]);
    }

    #[test]
    fn a_postponed_work_and_a_refused_act_are_unavailable_or_invalid() {
        let (mut source, sent) = live(
            Err(LinkError::Transport { reason: String::new() }),
            Ok(Done { seq: None }),
        );
        assert_eq!(
            source.set_work_state("p", "w", WorkState::Postponed),
            Err(Refusal::Unavailable)
        );
        assert!(sent.borrow().is_empty());
        let refused = LinkError::Refused {
            reason: "no".to_owned(),
        };
        let (mut source, _) = live(Err(refused.clone()), Err(refused));
        assert_eq!(
            source.set_work_state("p", "w", WorkState::Removed),
            Err(Refusal::Invalid)
        );
        let down = LinkError::Transport { reason: String::new() };
        let (mut source, _) = live(Err(down.clone()), Err(down));
        assert_eq!(source.add_remark("p", "w", "x"), Err(Refusal::Unavailable));
    }
}
