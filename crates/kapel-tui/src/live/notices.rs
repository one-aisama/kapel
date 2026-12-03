//! The live Notifications window: the items of the link as items of the window (R-124).

use std::collections::BTreeMap;

use kapel_link::{Action, Notification, NotificationKind, Page, Query, Reply};

use super::Live;
use crate::data::Refusal;
use crate::data::notices::{Notice, NoticeKind, NoticeSource, Target};
use crate::text::t;

/// The options that one choice can answer: those of the only single-choice question of a
/// session, or those of the item itself when it carries no questions.
fn options(item: &Notification) -> &[String] {
    match item.questions.as_slice() {
        [] => &item.options,
        [ask] if !ask.multi => &ask.options,
        _ => &[],
    }
}

/// The kind as the window knows it: a permission request is a security one, and an item of
/// another kind is shown as a question.
fn kind(item: &Notification) -> NoticeKind {
    match item.kind {
        NotificationKind::Question | NotificationKind::Other => NoticeKind::Question,
        NotificationKind::VersionRelease => NoticeKind::Release,
        NotificationKind::Permission | NotificationKind::Security => NoticeKind::Security,
    }
}

/// An item of the link as an item of the window.
fn notice(item: Notification) -> Notice {
    let kind = kind(&item);
    let options = match kind {
        NoticeKind::Question => options(&item).to_vec(),
        NoticeKind::Release | NoticeKind::Security => Vec::new(),
    };
    let project = || Target::Project(item.project.clone());
    Notice {
        target: item.session.clone().map_or_else(project, Target::Session),
        id: item.id,
        source: item.project,
        text: item.title,
        kind,
        options,
    }
}

/// The reply of the link to an option of the item, counted as `answer_notice` counts it: a
/// choice for a question, yes or no for the others. A session takes only its own replies:
/// answers to its question, allow or deny to its permission request.
fn reply(item: &Notification, option: usize) -> Option<Reply> {
    if kind(item) == NoticeKind::Question {
        let text = options(item).get(option)?.clone();
        return match item.questions.first() {
            Some(ask) => Some(Reply::Answers {
                answers: BTreeMap::from([(ask.question.clone(), vec![text])]),
            }),
            None => u32::try_from(option).ok().map(|index| Reply::Choice { index, text }),
        };
    }
    let permission = item.kind == NotificationKind::Permission;
    match option {
        0 if permission => Some(Reply::Allow),
        0 => Some(Reply::Yes { text: t("notices.yes") }),
        1 if permission => Some(Reply::Deny {
            reason: t("notices.no"),
        }),
        1 => Some(Reply::No {
            reason: t("notices.no"),
        }),
        _ => None,
    }
}

impl NoticeSource for Live {
    fn notices(&self) -> Vec<Notice> {
        match self.page(&Query::Notifications) {
            Some(Page::Notifications(items)) => items.into_iter().map(notice).collect(),
            _ => Vec::new(),
        }
    }

    fn answer_notice(&mut self, id: &str, option: usize) -> Result<(), Refusal> {
        let Some(Page::Notifications(items)) = self.page(&Query::Notifications) else {
            return Err(Refusal::Unavailable);
        };
        let item = items.iter().find(|item| item.id == id).ok_or(Refusal::NotFound)?;
        let reply = reply(item, option).ok_or(Refusal::Invalid)?;
        self.act(&Action::Answer {
            notification: id.to_owned(),
            reply,
        })
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Ask, Done, LinkError};

    use super::super::tests::live;
    use super::*;

    fn item(id: &str, kind: NotificationKind, session: Option<&str>, options: &[&str]) -> Notification {
        Notification {
            id: id.to_owned(),
            project: "p".to_owned(),
            kind,
            title: "title".to_owned(),
            session: session.map(str::to_owned),
            options: options.iter().map(|&o| o.to_owned()).collect(),
            recommended: None,
            questions: Vec::new(),
        }
    }

    fn items() -> Vec<Notification> {
        let mut asked = item("asked", NotificationKind::Question, Some("2"), &[]);
        asked.questions = vec![Ask {
            question: "which?".to_owned(),
            options: vec!["c".to_owned()],
            multi: false,
        }];
        vec![
            item("choice", NotificationKind::Question, None, &["a", "b"]),
            asked,
            item("release", NotificationKind::VersionRelease, None, &["a"]),
            item("permission", NotificationKind::Permission, Some("3"), &[]),
        ]
    }

    #[test]
    fn items_are_mapped_to_notices() {
        let (source, _) = live(Ok(Page::Notifications(items())), Ok(Done { seq: None }));
        let got = source.notices();
        let ids: Vec<&str> = got.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["choice", "asked", "release", "permission"]);
        let kinds: Vec<NoticeKind> = got.iter().map(|n| n.kind).collect();
        let (question, release) = (NoticeKind::Question, NoticeKind::Release);
        assert_eq!(kinds, [question, question, release, NoticeKind::Security]);
        let options: Vec<String> = got.iter().map(|n| n.options.join(",")).collect();
        assert_eq!(options, ["a,b", "c", "", ""]);
        assert_eq!(got[0].target, Target::Project("p".to_owned()));
        assert_eq!(got[1].target, Target::Session("2".to_owned()));
        assert_eq!((got[0].source.as_str(), got[0].text.as_str()), ("p", "title"));
    }

    #[test]
    fn each_kind_sends_its_reply() {
        let (mut source, sent) = live(Ok(Page::Notifications(items())), Ok(Done { seq: None }));
        let answers = [("choice", 1), ("asked", 0), ("release", 0), ("release", 1)];
        for (id, option) in answers.into_iter().chain([("permission", 0), ("permission", 1)]) {
            assert_eq!(source.answer_notice(id, option), Ok(()));
        }
        assert_eq!(source.answer_notice("choice", 2), Err(Refusal::Invalid));
        assert_eq!(source.answer_notice("release", 2), Err(Refusal::Invalid));
        assert_eq!(source.answer_notice("gone", 0), Err(Refusal::NotFound));
        let answer = |id: &str, reply| Action::Answer {
            notification: id.to_owned(),
            reply,
        };
        let choice = Reply::Choice {
            index: 1,
            text: "b".to_owned(),
        };
        let asked = Reply::Answers {
            answers: BTreeMap::from([("which?".to_owned(), vec!["c".to_owned()])]),
        };
        let expected = [
            answer("choice", choice),
            answer("asked", asked),
            answer("release", Reply::Yes { text: t("notices.yes") }),
            answer(
                "release",
                Reply::No {
                    reason: t("notices.no"),
                },
            ),
            answer("permission", Reply::Allow),
            answer(
                "permission",
                Reply::Deny {
                    reason: t("notices.no"),
                },
            ),
        ];
        assert_eq!(*sent.borrow(), expected);
    }

    #[test]
    fn a_refused_or_failed_answer_gives_a_refusal() {
        let reason = "no".to_owned();
        let refused = Err(LinkError::Refused { reason });
        let (mut source, _) = live(Ok(Page::Notifications(items())), refused);
        assert_eq!(source.answer_notice("release", 0), Err(Refusal::Invalid));
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, sent) = live(Err(error.clone()), Err(error));
        assert_eq!(source.answer_notice("release", 0), Err(Refusal::Unavailable));
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn a_failed_query_gives_no_notices() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error), Ok(Done { seq: None }));
        assert!(source.notices().is_empty());
    }
}
