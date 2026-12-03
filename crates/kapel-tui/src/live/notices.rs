//! The live Notifications window: the items of the link as items of the window (R-124).

use kapel_link::{Notification, NotificationKind, Page, Query};

use super::Live;
use crate::data::notices::{Notice, NoticeKind, NoticeSource, Target};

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

impl NoticeSource for Live {
    fn notices(&self) -> Vec<Notice> {
        match self.page(&Query::Notifications) {
            Some(Page::Notifications(items)) => items.into_iter().map(notice).collect(),
            _ => Vec::new(),
        }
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
    fn a_failed_query_gives_no_notices() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error), Ok(Done { seq: None }));
        assert!(source.notices().is_empty());
    }
}
