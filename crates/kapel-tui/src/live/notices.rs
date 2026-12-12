//! The live Notifications window: the items of the link as items of the window (R-124).

use kapel_link::{Action, Ask, Notification, NotificationKind, Page, Query, Reply, Stall};

use super::Live;
use super::work::{Answers, unanswered};
use crate::data::Refusal;
use crate::data::notices::{Notice, NoticeKind, NoticeSource, Target};

/// The options that one choice can answer: those of the first question not yet answered, or
/// those of the item itself when it carries no questions.
fn options<'a>(item: &'a Notification, given: Option<&Answers>) -> &'a [String] {
    match item.questions.as_slice() {
        [] => &item.options,
        asks => unanswered(asks, given).map_or(&[], |ask| &ask.options),
    }
}

/// The same options as the owner is shown them.
fn shown(item: &Notification, given: Option<&Answers>) -> Vec<String> {
    match item.questions.as_slice() {
        [] => item.options.clone(),
        asks => unanswered(asks, given).map_or_else(Vec::new, Ask::shown_options),
    }
}

/// The kind as the window knows it: a permission request is a security one, and an item of
/// another kind is a question when it has options, else a yes or no item of the neutral kind.
fn kind(item: &Notification, given: Option<&Answers>) -> NoticeKind {
    match item.kind {
        NotificationKind::Other if options(item, given).is_empty() => NoticeKind::Other,
        NotificationKind::Question | NotificationKind::Other => NoticeKind::Question,
        NotificationKind::VersionRelease => NoticeKind::Release,
        NotificationKind::Usage => NoticeKind::Usage,
        NotificationKind::Permission | NotificationKind::Security => NoticeKind::Security,
    }
}

/// The text of an item: its title, and for a question with parts a line for every part, numbered,
/// with the word chosen for it so far.
fn parts(item: &Notification, given: Option<&Answers>) -> String {
    let numbered = item.questions.iter().enumerate().map(|(k, ask)| {
        let chosen = given.and_then(|given| given.get(&ask.question));
        let word = chosen.map_or_else(String::new, |words| format!(" = {}", words.join(", ")));
        format!("{}. {}{word}", k + 1, ask.question)
    });
    let all: Vec<String> = numbered.collect();
    if all.len() < 2 {
        return item.title.clone();
    }
    format!("{}\n{}", item.title, all.join("\n"))
}

/// An item of the link as an item of the window.
fn notice(item: Notification, given: Option<&Answers>) -> Notice {
    let kind = kind(&item, given);
    let options = match kind {
        NoticeKind::Question | NoticeKind::Usage => shown(&item, given),
        NoticeKind::Release | NoticeKind::Security | NoticeKind::Other => Vec::new(),
    };
    let project = || Target::Project(item.project.clone());
    let text = parts(&item, given);
    Notice {
        target: item.session.clone().map_or_else(project, Target::Session),
        id: item.id,
        source: item.project,
        text,
        kind,
        options,
    }
}

/// The reply of the link to an option of the item, counted as `answer_notice` counts it: a
/// choice for a question, yes or no for the others. A session takes only its own replies:
/// answers to its question, allow or deny to its permission request. The words of a yes, a no
/// and a deny are fixed English ones: the record does not depend on the interface language.
fn reply(item: &Notification, option: usize) -> Option<Reply> {
    if kind(item, None).by_digit() {
        let text = options(item, None).get(option)?.clone();
        return u32::try_from(option).ok().map(|index| Reply::Choice { index, text });
    }
    let permission = item.kind == NotificationKind::Permission;
    match option {
        0 if permission => Some(Reply::Allow),
        0 => Some(Reply::Yes { text: "yes".to_owned() }),
        1 if permission => Some(Reply::Deny {
            reason: "no".to_owned(),
        }),
        1 => Some(Reply::No {
            reason: "no".to_owned(),
        }),
        _ => None,
    }
}

impl Live {
    /// The items of the link: those not seen before first, in the core's order, then the seen ones
    /// in the order this window first saw them; when the query fails, the last list that was read.
    fn current(&self) -> Vec<Notification> {
        let Some(Page::Notifications(mut items)) = self.page(&Query::Notifications) else {
            self.waiting.set(true);
            return self.kept.borrow().clone();
        };
        self.waiting.set(false);
        let mut seen = self.seen.borrow_mut();
        seen.retain(|id| {
            let stays = items.iter().any(|item| item.id == *id);
            if !stays {
                self.marks.borrow_mut().forget(id);
            }
            stays
        });
        let fresh: Vec<String> = items
            .iter()
            .filter(|i| !seen.contains(&i.id))
            .map(|i| i.id.clone())
            .collect();
        seen.splice(0..0, fresh);
        items.sort_by_key(|item| seen.iter().position(|id| *id == item.id));
        self.kept.replace(items.clone());
        items
    }

    /// The item with this id among the current ones; without one, the failure is told when the
    /// query failed.
    fn find(&self, id: &str) -> Result<Notification, Refusal> {
        let found = self.current().into_iter().find(|item| item.id == id);
        found.ok_or(if self.waiting.get() {
            Refusal::Unavailable
        } else {
            Refusal::NotFound
        })
    }
}

impl NoticeSource for Live {
    fn notices(&self) -> Vec<Notice> {
        let items = self.current();
        items
            .into_iter()
            .map(|item| {
                let given = self.answers.get(&item.id);
                notice(item, given)
            })
            .collect()
    }

    fn waiting(&self) -> bool {
        self.waiting.get()
    }

    fn stall(&self) -> Option<Stall> {
        match self.page(&Query::Stall) {
            Some(Page::Stall(stall)) => stall,
            _ => None,
        }
    }

    fn marks(&self, id: &str) -> Option<Vec<usize>> {
        let kept = self.kept.borrow();
        let item = kept.iter().find(|item| item.id == id)?;
        let open = unanswered(&item.questions, self.answers.get(id))?;
        self.marks.borrow().of(id, open)
    }

    fn send_marked_notice(&mut self, id: &str) -> Result<(), Refusal> {
        let item = self.find(id)?;
        self.give_marked(&item.id, &item.questions)
    }

    fn answer_notice(&mut self, id: &str, option: usize) -> Result<(), Refusal> {
        let item = self.find(id)?;
        if !item.questions.is_empty() {
            return self.choose(&item.id, &item.questions, option);
        }
        let reply = reply(&item, option).ok_or(Refusal::Invalid)?;
        self.act_saying(&Action::Answer {
            notification: id.to_owned(),
            reply,
        })
    }

    fn answer_with_reason(&mut self, id: &str, option: usize, reason: &str) -> Result<(), Refusal> {
        let item = self.find(id)?;
        let reason = reason.to_owned();
        let free = options(&item, None).is_empty() && item.questions.is_empty();
        let reply = if kind(&item, None).by_digit() && free {
            Reply::Text { text: reason }
        } else if kind(&item, None).by_digit() {
            let index = u32::try_from(option).map_err(|_| Refusal::Invalid)?;
            Reply::Choice { index, text: reason }
        } else {
            Reply::No { reason }
        };
        self.act_saying(&Action::Answer {
            notification: id.to_owned(),
            reply,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use kapel_link::{Ask, Done, LinkError};
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::live;
    use super::*;
    use crate::app::App;
    use crate::shot::{ctrl, press, render_text, typed};
    use crate::text::{fill, t};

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
            descriptions: Vec::new(),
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
    fn the_stall_fact_is_read_from_the_link() {
        let fact = Stall {
            held: Vec::new(),
            waits_owner: 2,
            stuck: 1,
            waits_slot: 3,
            slot_reasons: Vec::new(),
        };
        let (source, _) = live(Ok(Page::Stall(Some(fact.clone()))), Ok(Done { seq: None }));
        assert_eq!(source.stall(), Some(fact));
        let (source, _) = live(Ok(Page::Stall(None)), Ok(Done { seq: None }));
        assert_eq!(source.stall(), None);
    }

    #[test]
    fn a_failed_stall_query_gives_none() {
        let (source, _) = live(
            Err(LinkError::Transport {
                reason: "down".to_owned(),
            }),
            Ok(Done { seq: None }),
        );
        assert_eq!(source.stall(), None);
    }

    #[test]
    fn a_held_question_of_a_session_targets_that_session() {
        let id = "inbox/owner-request/5/2";
        let held = item(id, NotificationKind::Question, Some("5"), &["a"]);
        let (source, _) = live(Ok(Page::Notifications(vec![held])), Ok(Done { seq: None }));
        assert_eq!(source.notices()[0].target, Target::Session("5".to_owned()));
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
            answer("release", Reply::Yes { text: "yes".to_owned() }),
            answer(
                "release",
                Reply::No {
                    reason: "no".to_owned(),
                },
            ),
            answer("permission", Reply::Allow),
            answer(
                "permission",
                Reply::Deny {
                    reason: "no".to_owned(),
                },
            ),
        ];
        assert_eq!(*sent.borrow(), expected);
    }

    #[test]
    fn a_three_part_question_is_answered_part_by_part_in_one_action() {
        let mut asked = item("session/7", NotificationKind::Question, Some("7"), &[]);
        let ask = |question: &str, options: &[&str]| Ask {
            question: question.to_owned(),
            options: options.iter().map(|&o| o.to_owned()).collect(),
            multi: false,
            descriptions: Vec::new(),
        };
        asked.questions = vec![ask("a?", &["x", "y"]), ask("b?", &["z"]), ask("c?", &["u", "v"])];
        let (source, sent) = live(Ok(Page::Notifications(vec![asked])), Ok(Done { seq: None }));
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        let shown = render_text(&mut app, 200, 48);
        assert!(shown.contains("1. a?") && shown.contains("2. b?") && shown.contains("3. c?"));
        typed(&mut app, "2");
        assert!(sent.borrow().is_empty());
        let shown = render_text(&mut app, 200, 48);
        assert!(shown.contains("1. a? = y") && shown.contains("1 z"));
        typed(&mut app, "1");
        assert!(sent.borrow().is_empty());
        typed(&mut app, "2");
        let answers = [("a?", "y"), ("b?", "z"), ("c?", "v")];
        let answers = answers.map(|(q, a)| (q.to_owned(), vec![a.to_owned()]));
        let expected = Action::Answer {
            notification: "session/7".to_owned(),
            reply: Reply::Answers {
                answers: answers.into(),
            },
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn long_parts_of_a_question_are_all_visible_at_a_normal_width() {
        let mut asked = item("session/7", NotificationKind::Question, Some("7"), &[]);
        let long = |question: &str| Ask {
            question: format!("{question} and then the rest of a long question about the greeting program"),
            options: vec!["x".to_owned()],
            multi: false,
            descriptions: Vec::new(),
        };
        asked.questions = vec![long("Which names"), long("What if missing"), long("Which output")];
        let (source, _) = live(Ok(Page::Notifications(vec![asked])), Ok(Done { seq: None }));
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        let shown = render_text(&mut app, 120, 48);
        for part in ["1. Which names", "2. What if missing", "3. Which output"] {
            assert!(
                shown.contains(&format!("{part} and then the rest of a long question")),
                "{shown}"
            );
        }
    }

    #[test]
    fn another_item_without_options_is_answered_yes_or_no() {
        let others = vec![
            item("bare", NotificationKind::Other, None, &[]),
            item("listed", NotificationKind::Other, None, &["a"]),
        ];
        let (mut source, sent) = live(Ok(Page::Notifications(others)), Ok(Done { seq: None }));
        let got = source.notices();
        let kinds: Vec<NoticeKind> = got.iter().map(|n| n.kind).collect();
        assert_eq!(kinds, [NoticeKind::Other, NoticeKind::Question]);
        assert_eq!(source.answer_notice("bare", 0), Ok(()));
        assert_eq!(source.answer_notice("bare", 1), Ok(()));
        assert_eq!(source.answer_notice("bare", 2), Err(Refusal::Invalid));
        let answer = |reply| Action::Answer {
            notification: "bare".to_owned(),
            reply,
        };
        let expected = [
            answer(Reply::Yes { text: "yes".to_owned() }),
            answer(Reply::No {
                reason: "no".to_owned(),
            }),
        ];
        assert_eq!(*sent.borrow(), expected);
    }

    #[test]
    fn another_item_has_a_neutral_label_and_done_message() {
        let bare = vec![item("bare", NotificationKind::Other, None, &[])];
        let (source, sent) = live(Ok(Page::Notifications(bare)), Ok(Done { seq: None }));
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        let shown = render_text(&mut app, 160, 48);
        assert!(shown.contains(&t("notices.kind_other")));
        assert!(!shown.contains(&t("notices.kind_security")));
        typed(&mut app, "y");
        let yes = t("notices.yes");
        let done = fill("notices.done_other", &[("source", "p"), ("answer", &yes)]);
        assert!(render_text(&mut app, 160, 48).contains(&done));
        let expected = Action::Answer {
            notification: "bare".to_owned(),
            reply: Reply::Yes { text: "yes".to_owned() },
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn a_usage_item_has_its_own_label_and_is_answered_by_digit() {
        let usage = vec![item("usage", NotificationKind::Usage, None, &["Seen"])];
        let (source, sent) = live(Ok(Page::Notifications(usage)), Ok(Done { seq: None }));
        assert_eq!(source.notices()[0].kind, NoticeKind::Usage);
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        let shown = render_text(&mut app, 160, 48);
        assert!(shown.contains(&t("notices.kind_usage")));
        assert!(!shown.contains(&t("notices.kind_question")));
        typed(&mut app, "1");
        let done = fill("notices.done_question", &[("answer", "Seen")]);
        assert!(render_text(&mut app, 160, 48).contains(&done));
        let expected = Action::Answer {
            notification: "usage".to_owned(),
            reply: Reply::Choice {
                index: 0,
                text: "Seen".to_owned(),
            },
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn switching_a_check_off_asks_the_reason() {
        let id = "inbox/tool/p/bandit";
        let options = ["Install the tool", "Switch the check off"];
        let tool = item(id, NotificationKind::Question, None, &options);
        let (source, sent) = live(Ok(Page::Notifications(vec![tool])), Ok(Done { seq: None }));
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        typed(&mut app, "2");
        assert!(render_text(&mut app, 160, 48).contains(&t("notices.reason_entry")));
        typed(&mut app, "  ");
        press(&mut app, &[KeyCode::Enter]);
        assert!(sent.borrow().is_empty());
        typed(&mut app, "2no analyser here");
        press(&mut app, &[KeyCode::Enter]);
        let expected = Action::Answer {
            notification: id.to_owned(),
            reply: Reply::Choice {
                index: 1,
                text: "no analyser here".to_owned(),
            },
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn building_without_safety_nets_sends_the_typed_reason() {
        let options = ["read the history again", "build without safety nets"];
        let item = item("inbox/hot-spots-p-1", NotificationKind::Question, None, &options);
        let (source, sent) = live(Ok(Page::Notifications(vec![item])), Ok(Done { seq: None }));
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        typed(&mut app, "2");
        typed(&mut app, "no history here");
        press(&mut app, &[KeyCode::Enter]);
        let reply = Reply::Choice {
            index: 1,
            text: "no history here".to_owned(),
        };
        let expected = Action::Answer {
            notification: "inbox/hot-spots-p-1".to_owned(),
            reply,
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    fn asks_then_sends(id: &str, kind: NotificationKind, options: &[&str], key: &str, reply: Reply) {
        let label = "notices.reason_entry_no";
        let (source, sent) = live(
            Ok(Page::Notifications(vec![item(id, kind, None, options)])),
            Ok(Done { seq: None }),
        );
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        typed(&mut app, key);
        assert!(render_text(&mut app, 160, 48).contains(&t(label)));
        typed(&mut app, "  ");
        press(&mut app, &[KeyCode::Enter]);
        assert!(sent.borrow().is_empty());
        typed(&mut app, &format!("{key}too early"));
        press(&mut app, &[KeyCode::Enter]);
        let expected = Action::Answer {
            notification: id.to_owned(),
            reply,
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn a_no_on_a_step_item_asks_the_reason() {
        let reply = Reply::Choice {
            index: 1,
            text: "too early".to_owned(),
        };
        asks_then_sends("inbox/step/p/7", NotificationKind::Question, &["Yes", "No"], "2", reply);
    }

    #[test]
    fn a_no_on_a_release_asks_the_reason() {
        let reply = Reply::No {
            reason: "too early".to_owned(),
        };
        asks_then_sends("release", NotificationKind::VersionRelease, &[], "n", reply);
    }

    #[test]
    fn a_question_without_options_takes_the_typed_word() {
        let ask = item("creation-1/7", NotificationKind::Question, None, &[]);
        let (source, sent) = live(Ok(Page::Notifications(vec![ask])), Ok(Done { seq: None }));
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        typed(&mut app, "1");
        assert!(sent.borrow().is_empty());
        assert!(render_text(&mut app, 160, 48).contains(&t("notices.word_entry")));
        typed(&mut app, "  ");
        press(&mut app, &[KeyCode::Enter]);
        assert!(sent.borrow().is_empty());
        typed(&mut app, "1use the second plan");
        press(&mut app, &[KeyCode::Enter]);
        let reply = Reply::Text {
            text: "use the second plan".to_owned(),
        };
        let expected = Action::Answer {
            notification: "creation-1/7".to_owned(),
            reply,
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn a_yes_on_a_step_item_sends_at_once() {
        let step = item("inbox/step/p/7", NotificationKind::Question, None, &["Yes", "No"]);
        let (source, sent) = live(Ok(Page::Notifications(vec![step])), Ok(Done { seq: None }));
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        typed(&mut app, "1");
        assert_eq!(sent.borrow().len(), 1);
    }

    #[test]
    fn a_refused_or_failed_answer_gives_a_refusal() {
        let reason = "no".to_owned();
        let refused = Err(LinkError::Refused { reason });
        let (mut source, _) = live(Ok(Page::Notifications(items())), refused);
        assert_eq!(source.answer_notice("release", 0), Err(Refusal::Said("no".to_owned())));
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, sent) = live(Err(error.clone()), Err(error));
        assert_eq!(source.answer_notice("release", 0), Err(Refusal::Unavailable));
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn the_reason_of_a_refused_notice_answer_reaches_the_toast() {
        let reason = "the session moved on".to_owned();
        let (mut source, _) = live(Ok(Page::Notifications(items())), Err(LinkError::Refused { reason }));
        let refusal = source.answer_notice("release", 0).unwrap_err();
        let toast = crate::pages::notices::refused_why(&refusal, "notices.refused_why");
        assert!(toast.contains("the session moved on"));
    }

    fn ids(source: &Live) -> Vec<String> {
        source.notices().into_iter().map(|n| n.id).collect()
    }

    fn give(source: &Live, ids: &[&str]) {
        let items = ids
            .iter()
            .map(|id| item(id, NotificationKind::Question, None, &["a"]))
            .collect();
        let (next, _) = live(Ok(Page::Notifications(items)), Ok(Done { seq: None }));
        *source.link.borrow_mut() = next.link.into_inner();
    }

    #[test]
    fn a_new_item_goes_to_the_top_of_the_list() {
        let (source, _) = live(Ok(Page::Notifications(Vec::new())), Ok(Done { seq: None }));
        give(&source, &["a", "b"]);
        assert_eq!(ids(&source), ["a", "b"]);
        give(&source, &["c", "a", "b"]);
        assert_eq!(ids(&source), ["c", "a", "b"]);
    }

    #[test]
    fn an_item_that_left_and_came_back_is_new_again() {
        let (source, _) = live(Ok(Page::Notifications(Vec::new())), Ok(Done { seq: None }));
        give(&source, &["a", "b"]);
        assert_eq!(ids(&source), ["a", "b"]);
        give(&source, &["b"]);
        assert_eq!(ids(&source), ["b"]);
        give(&source, &["a", "b"]);
        assert_eq!(ids(&source), ["a", "b"]);
    }

    #[test]
    fn fifty_items_are_reachable_with_the_down_key() {
        let titled = |k: usize| Notification {
            title: format!("question number {k}"),
            ..item(&format!("n{k}"), NotificationKind::Question, None, &["a"])
        };
        let all = (1..=50).map(titled).collect();
        let (source, _) = live(Ok(Page::Notifications(all)), Ok(Done { seq: None }));
        let mut app = App::new(Box::new(source));
        ctrl(&mut app, 'w');
        for k in 1..=50 {
            let shown = render_text(&mut app, 100, 30);
            assert!(shown.contains(&format!("question number {k}")), "{k}\n{shown}");
            press(&mut app, &[KeyCode::Down]);
        }
    }

    struct Shifting {
        list: std::rc::Rc<std::cell::RefCell<Vec<Notification>>>,
        sent: std::rc::Rc<std::cell::RefCell<Vec<Action>>>,
    }

    impl kapel_link::Link for Shifting {
        fn page(&mut self, _: &Query) -> Result<Page, LinkError> {
            Ok(Page::Notifications(self.list.borrow().clone()))
        }

        fn act(&mut self, action: &Action) -> Result<Done, LinkError> {
            self.sent.borrow_mut().push(action.clone());
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn a_reopened_window_starts_on_the_new_top_item() {
        let one = |id: &str| item(id, NotificationKind::Question, None, &["a"]);
        let list = std::rc::Rc::new(std::cell::RefCell::new(vec![one("a"), one("b")]));
        let link = Shifting {
            list: std::rc::Rc::clone(&list),
            sent: std::rc::Rc::default(),
        };
        let mut app = App::new(Box::new(Live::new(Box::new(link))));
        ctrl(&mut app, 'w');
        render_text(&mut app, 100, 30);
        app.back();
        *list.borrow_mut() = vec![one("c"), one("a"), one("b")];
        ctrl(&mut app, 'w');
        render_text(&mut app, 100, 30);
        assert_eq!(app.win().map(|w| w.sel), Some(0));
    }

    #[test]
    fn seen_items_keep_their_relative_order_when_the_core_reorders() {
        let (source, _) = live(Ok(Page::Notifications(Vec::new())), Ok(Done { seq: None }));
        give(&source, &["a", "b"]);
        assert_eq!(ids(&source), ["a", "b"]);
        give(&source, &["c", "b", "a"]);
        assert_eq!(ids(&source), ["c", "a", "b"]);
    }

    #[test]
    fn the_cursor_stays_on_its_item_when_a_new_one_comes_on_top() {
        let one = |id: &str| item(id, NotificationKind::Question, None, &["a"]);
        let list = std::rc::Rc::new(std::cell::RefCell::new(vec![one("a"), one("b")]));
        let sent = std::rc::Rc::default();
        let link = Shifting {
            list: std::rc::Rc::clone(&list),
            sent: std::rc::Rc::clone(&sent),
        };
        let mut app = App::new(Box::new(Live::new(Box::new(link))));
        ctrl(&mut app, 'w');
        render_text(&mut app, 100, 30);
        press(&mut app, &[KeyCode::Down]);
        render_text(&mut app, 100, 30);
        *list.borrow_mut() = vec![one("c"), one("a"), one("b")];
        render_text(&mut app, 100, 30);
        typed(&mut app, "1");
        let reply = Reply::Choice {
            index: 0,
            text: "a".to_owned(),
        };
        let expected = Action::Answer {
            notification: "b".to_owned(),
            reply,
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn a_failed_query_keeps_the_last_list_and_waits() {
        let (source, _) = live(Ok(Page::Notifications(Vec::new())), Ok(Done { seq: None }));
        assert!(!source.waiting());
        give(&source, &["a", "b", "c"]);
        assert_eq!(ids(&source), ["a", "b", "c"]);
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (down, _) = live(Err(error), Ok(Done { seq: None }));
        *source.link.borrow_mut() = down.link.into_inner();
        assert_eq!(ids(&source), ["a", "b", "c"]);
        assert!(source.waiting());
        give(&source, &["d"]);
        assert_eq!(ids(&source), ["d"]);
        assert!(!source.waiting());
    }

    #[test]
    fn before_any_good_answer_a_failed_query_gives_no_notices() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error), Ok(Done { seq: None }));
        assert!(source.notices().is_empty());
        assert!(source.waiting());
    }
}
