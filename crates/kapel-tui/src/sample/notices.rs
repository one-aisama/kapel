//! Sample data of the Notifications window.

use super::Sample;
use crate::data::Refusal;
use crate::data::notices::{Notice, NoticeKind, NoticeSource, Target};
use crate::data::sessions::SessionsSource;
use crate::data::work::WorkSource;

/// Sample state of the Notifications window.
pub struct State {
    /// The open yes or no items; questions are read from the sessions.
    pub(crate) pending: Vec<Notice>,
    /// Whether the core is slow, so that the items shown are the last ones received.
    pub(crate) waiting: bool,
    /// The stall fact the core tells; set in tests.
    pub(crate) stall: Option<kapel_link::Stall>,
}

impl Default for State {
    fn default() -> Self {
        let project = Target::Project("shop-bot".to_owned());
        let system = Target::System("Standard build".to_owned());
        let release = "release v0.4.2: cart and payment fixes";
        let security = "change the rule for writing files";
        Self {
            pending: vec![
                yes_no("release-shop-bot", NoticeKind::Release, release, project),
                yes_no("security-standard-build", NoticeKind::Security, security, system),
            ],
            waiting: false,
            stall: None,
        }
    }
}

/// A yes or no item; its source is the name of its target.
fn yes_no(id: &str, kind: NoticeKind, text: &str, target: Target) -> Notice {
    let (Target::Session(source) | Target::Project(source) | Target::System(source)) = &target;
    Notice {
        id: id.to_owned(),
        source: source.clone(),
        text: text.to_owned(),
        kind,
        options: Vec::new(),
        target,
    }
}

impl NoticeSource for Sample {
    fn notices(&self) -> Vec<Notice> {
        let questions = self.sessions().into_iter().filter_map(|s| {
            let question = self.peek(&s.id).question?;
            Some(Notice {
                id: format!("question-{}", s.id),
                source: s.name,
                text: question.text,
                kind: NoticeKind::Question,
                options: question.options,
                target: Target::Session(s.id),
            })
        });
        questions.chain(self.notices.pending.clone()).collect()
    }

    fn waiting(&self) -> bool {
        self.notices.waiting
    }

    fn stall(&self) -> Option<kapel_link::Stall> {
        self.notices.stall.clone()
    }

    fn answer_notice(&mut self, id: &str, option: usize) -> Result<(), Refusal> {
        let found = self.notices().into_iter().find(|n| n.id == id);
        let notice = found.ok_or(Refusal::NotFound)?;
        match (notice.kind, notice.target) {
            (NoticeKind::Question, Target::Session(session)) => self.answer(&session, option),
            _ if option > 1 => Err(Refusal::Invalid),
            _ => {
                self.notices.pending.retain(|n| n.id != id);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_items_wait_for_the_owner() {
        let notices = Sample::default().notices();
        let kinds: Vec<NoticeKind> = notices.iter().map(|n| n.kind).collect();
        let expected = [NoticeKind::Question, NoticeKind::Release, NoticeKind::Security];
        assert_eq!(kinds, expected);
        assert_eq!(notices[0].target, Target::Session("shop-bot".to_owned()));
        assert_eq!(notices[1].target, Target::Project("shop-bot".to_owned()));
        assert!(matches!(notices[2].target, Target::System(_)));
        let options: Vec<usize> = notices.iter().map(|n| n.options.len()).collect();
        assert_eq!(options, [3, 0, 0]);
    }

    #[test]
    fn the_stall_fact_is_the_one_set() {
        let mut sample = Sample::default();
        assert_eq!(sample.stall(), None);
        let fact = kapel_link::Stall {
            held: Vec::new(),
            waits_owner: 1,
            stuck: 0,
            waits_slot: 0,
            slot_reasons: Vec::new(),
        };
        sample.notices.stall = Some(fact.clone());
        assert_eq!(sample.stall(), Some(fact));
    }

    #[test]
    fn each_item_is_answered_and_gone() {
        let mut sample = Sample::default();
        for notice in sample.notices() {
            assert_eq!(sample.answer_notice(&notice.id, 3), Err(Refusal::Invalid));
            assert_eq!(sample.answer_notice(&notice.id, 1), Ok(()));
            assert!(sample.notices().iter().all(|n| n.id != notice.id));
            assert_eq!(sample.answer_notice(&notice.id, 0), Err(Refusal::NotFound));
        }
        assert!(sample.notices().is_empty());
        // The answer to the question reached the session.
        assert_eq!(sample.peek("shop-bot").question, None);
        assert_eq!(sample.answer("shop-bot", 0), Err(Refusal::Already));
    }
}
