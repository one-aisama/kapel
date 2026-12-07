//! The owner's acts on a work of the structure page: withdraw a unit, add a remark (R-047, R-033).

use kapel_link::Action;

use crate::data::Refusal;
use crate::data::card::WorkState;
use crate::live::Live;
use crate::text::t;

impl Live {
    /// Withdraws or defers the unit with the owner's word as the reason.
    pub(super) fn set_work_state(&mut self, project: &str, work: &str, state: WorkState) -> Result<(), Refusal> {
        match state {
            WorkState::Removed => self.act(&Action::WithdrawUnit {
                project: project.to_owned(),
                unit: work.to_owned(),
                reason: t("card.hint_word"),
            }),
            WorkState::Postponed => self.act(&Action::PlanItemOutcome {
                project: project.to_owned(),
                unit: work.to_owned(),
                outcome: "defer".to_owned(),
                reason: t("card.hint_word"),
                title: None,
            }),
            _ => Err(Refusal::Unavailable),
        }
    }

    /// Overrides the work with the owner's typed word as both the reason and the new title.
    pub(super) fn set_owner_word(&mut self, project: &str, work: &str, text: &str) -> Result<(), Refusal> {
        self.act(&Action::PlanItemOutcome {
            project: project.to_owned(),
            unit: work.to_owned(),
            outcome: "override".to_owned(),
            reason: text.to_owned(),
            title: Some(text.to_owned()),
        })
    }

    /// Sends the owner's "did not help" mark on a check.
    pub(super) fn mark_not_helped(&mut self, project: &str, check: &str, reason: &str) -> Result<(), Refusal> {
        self.act(&Action::MarkNotHelped {
            project: project.to_owned(),
            check: check.to_owned(),
            reason: reason.to_owned(),
        })
    }

    /// Sends the owner's report of a broken rule; a refusal keeps the words of the core.
    pub(super) fn report_violation(
        &mut self,
        project: &str,
        rule: &str,
        place: &str,
        text: &str,
    ) -> Result<(), Refusal> {
        self.act_saying(&Action::ReportViolation {
            project: project.to_owned(),
            rule: rule.to_owned(),
            place: place.to_owned(),
            text: text.to_owned(),
        })
    }

    /// Sends the new view the owner asks for.
    pub(super) fn change_view(&mut self, project: &str, text: &str) -> Result<(), Refusal> {
        self.act(&Action::ChangeView {
            project: project.to_owned(),
            text: text.to_owned(),
        })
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

    use ratatui::crossterm::event::KeyCode;

    use super::*;
    use crate::app::App;
    use crate::live::tests::live;
    use crate::pages::Page;
    use crate::shot::press;

    #[test]
    fn the_keys_of_the_structure_tab_send_the_view_change_and_a_blank_text_does_not() {
        let (source, sent) = live(
            Err(LinkError::Transport { reason: String::new() }),
            Ok(Done { seq: None }),
        );
        let mut app = App::new(Box::new(source));
        app.open(Page::Project("p".to_owned()));
        if let Some(win) = app.win_mut() {
            win.tab = 2;
        }
        let enter = [KeyCode::Char('v'), KeyCode::Char(' '), KeyCode::Enter];
        press(&mut app, &enter);
        assert!(sent.borrow().is_empty() && app.toast.is_none());
        let typed = [KeyCode::Char('v'), KeyCode::Char('x'), KeyCode::Enter];
        press(&mut app, &typed);
        let change = Action::ChangeView {
            project: "p".to_owned(),
            text: "x".to_owned(),
        };
        assert_eq!(*sent.borrow(), [change]);
        assert_eq!(app.toast, Some(t("card.view_sent")));
    }

    #[test]
    fn the_keys_of_a_unit_page_send_the_violation_and_a_missing_part_does_not() {
        let (source, sent) = live(
            Err(LinkError::Transport { reason: String::new() }),
            Ok(Done { seq: None }),
        );
        let mut app = App::new(Box::new(source));
        app.open(Page::Work {
            project: "p".to_owned(),
            work: "U-1".to_owned(),
        });
        let typed = |app: &mut App, text: &str| {
            press(app, &[KeyCode::Char('x')]);
            press(app, &text.chars().map(KeyCode::Char).collect::<Vec<_>>());
            press(app, &[KeyCode::Enter]);
        };
        for missing in ["", "size", "size  "] {
            typed(&mut app, missing);
            assert_eq!(app.toast.take(), Some(t("card.detail_violation_usage")));
        }
        assert!(sent.borrow().is_empty());
        typed(&mut app, "size too long");
        let report = Action::ReportViolation {
            project: "p".to_owned(),
            rule: "size".to_owned(),
            place: "U-1".to_owned(),
            text: "too long".to_owned(),
        };
        assert_eq!(*sent.borrow(), [report]);
        assert_eq!(app.toast, Some(t("card.detail_violation_sent")));
        let refused = LinkError::Refused {
            reason: "known: size".to_owned(),
        };
        let (source, _) = live(Err(refused.clone()), Err(refused));
        let mut app = App::new(Box::new(source));
        app.open(Page::Work {
            project: "p".to_owned(),
            work: "U-1".to_owned(),
        });
        typed(&mut app, "nope broke");
        assert_eq!(app.toast, Some("known: size".to_owned()));
    }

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
        assert_eq!(source.set_work_state("p", "w", WorkState::Postponed), Ok(()));
        let defer = Action::PlanItemOutcome {
            project: "p".to_owned(),
            unit: "w".to_owned(),
            outcome: "defer".to_owned(),
            reason: t("card.hint_word"),
            title: None,
        };
        assert_eq!(*sent.borrow(), [defer]);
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

    #[test]
    fn a_did_not_help_mark_is_sent_with_its_check_and_reason() {
        let (mut source, sent) = live(
            Err(LinkError::Transport { reason: String::new() }),
            Ok(Done { seq: None }),
        );
        assert_eq!(source.mark_not_helped("p", "fmt", "noise"), Ok(()));
        let mark = Action::MarkNotHelped {
            project: "p".to_owned(),
            check: "fmt".to_owned(),
            reason: "noise".to_owned(),
        };
        assert_eq!(*sent.borrow(), [mark]);
    }

    #[test]
    fn an_override_sends_the_word_and_refusals_map() {
        let (mut source, sent) = live(
            Err(LinkError::Transport { reason: String::new() }),
            Ok(Done { seq: None }),
        );
        assert_eq!(source.set_owner_word("p", "w", "keep"), Ok(()));
        let over = Action::PlanItemOutcome {
            project: "p".to_owned(),
            unit: "w".to_owned(),
            outcome: "override".to_owned(),
            reason: "keep".to_owned(),
            title: Some("keep".to_owned()),
        };
        assert_eq!(*sent.borrow(), [over]);
        let refused = LinkError::Refused {
            reason: "no".to_owned(),
        };
        let (mut source, _) = live(Err(refused.clone()), Err(refused));
        assert_eq!(source.set_owner_word("p", "w", "x"), Err(Refusal::Invalid));
        let down = LinkError::Transport { reason: String::new() };
        let (mut source, _) = live(Err(down.clone()), Err(down));
        assert_eq!(source.set_owner_word("p", "w", "x"), Err(Refusal::Unavailable));
    }
}
