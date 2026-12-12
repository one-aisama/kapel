//! Marks of a multi-answer question and the taking of an answer to the open question (R-124, R-139).

use std::collections::{BTreeMap, BTreeSet};

use kapel_link::{Action, Ask, Reply};

use super::Live;
use super::work::unanswered;
use crate::data::Refusal;

/// The marked labels of the open question, by notification.
#[derive(Default)]
pub(super) struct Marks(BTreeMap<String, BTreeSet<(String, String)>>);

impl Marks {
    fn has(&self, notification: &str, ask: &Ask, label: &str) -> bool {
        let key = (ask.question.clone(), label.to_owned());
        self.0.get(notification).is_some_and(|marked| marked.contains(&key))
    }

    /// The indexes of the marked options; `None` for a question with one answer.
    pub(super) fn of(&self, notification: &str, ask: &Ask) -> Option<Vec<usize>> {
        let marked = |(k, label): (usize, &String)| self.has(notification, ask, label).then_some(k);
        ask.multi
            .then(|| ask.options.iter().enumerate().filter_map(marked).collect())
    }

    fn labels(&self, notification: &str, ask: &Ask) -> Vec<String> {
        let marked = ask.options.iter().filter(|label| self.has(notification, ask, label));
        marked.cloned().collect()
    }

    fn toggle(&mut self, notification: &str, ask: &Ask, option: usize) -> Result<(), Refusal> {
        let label = ask.options.get(option).ok_or(Refusal::Invalid)?;
        let key = (ask.question.clone(), label.clone());
        let marked = self.0.entry(notification.to_owned()).or_default();
        if !marked.remove(&key) {
            marked.insert(key);
        }
        Ok(())
    }

    pub(super) fn forget(&mut self, notification: &str) {
        self.0.remove(notification);
    }
}

impl Live {
    /// Takes an option of the open question: a mark in a multi-answer one, else the answer.
    pub(super) fn choose(&mut self, notification: &str, questions: &[Ask], option: usize) -> Result<(), Refusal> {
        let given = self.answers.get(notification);
        let open = unanswered(questions, given).ok_or(Refusal::Already)?;
        if open.multi {
            return self.marks.get_mut().toggle(notification, open, option);
        }
        let label = open.options.get(option).ok_or(Refusal::Invalid)?.clone();
        self.give(notification, questions, vec![label])
    }

    /// Answers the open multi-answer question with its marked labels.
    pub(super) fn give_marked(&mut self, notification: &str, questions: &[Ask]) -> Result<(), Refusal> {
        let given = self.answers.get(notification);
        let open = unanswered(questions, given).ok_or(Refusal::Already)?;
        let labels = self.marks.get_mut().labels(notification, open);
        if labels.is_empty() {
            return Err(Refusal::Invalid);
        }
        self.give(notification, questions, labels)
    }

    /// Takes the labels for the first open question; the last one sends all of them.
    pub(super) fn give(&mut self, notification: &str, questions: &[Ask], labels: Vec<String>) -> Result<(), Refusal> {
        // A copy: a refused send leaves the last question open for another try.
        let mut answers = self.answers.get(notification).cloned().unwrap_or_default();
        let open = unanswered(questions, Some(&answers)).ok_or(Refusal::Already)?;
        answers.insert(open.question.clone(), labels);
        if unanswered(questions, Some(&answers)).is_some() {
            self.answers.insert(notification.to_owned(), answers);
        } else {
            self.act_saying(&Action::Answer {
                notification: notification.to_owned(),
                reply: Reply::Answers { answers },
            })?;
            self.answers.remove(notification);
        }
        self.marks.get_mut().forget(notification);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use kapel_link::projects::SessionDetails;
    use kapel_link::{
        Conversation, Done, Link, LinkError, Notification, NotificationKind, OpenAsk, Page, ProjectSessions, Query,
        SessionNode, SessionState,
    };
    use ratatui::crossterm::event::KeyCode;

    use super::*;
    use crate::app::App;
    use crate::shot::{ctrl, press, render_text, typed};
    use crate::text::t;

    const OPTIONS: [(&str, &str); 4] = [
        ("Supported 3.x only", "3.9 and later"),
        (
            "All 3.x",
            "3.0 and later, the releases that receive no fixes of any kind among them",
        ),
        ("Both", "2.7 together with every 3.x release"),
        ("Latest", ""),
    ];
    const QUESTIONS: [&str; 4] = ["Which Python?", "Which tests?", "Which packages?", "Which documents?"];

    fn asked(question: &str, multi: bool) -> Ask {
        Ask {
            question: question.to_owned(),
            options: OPTIONS.map(|(label, _)| label.to_owned()).to_vec(),
            multi,
            descriptions: OPTIONS.map(|(_, description)| description.to_owned()).to_vec(),
        }
    }

    /// A stand-in link with one session that waits on its questions.
    #[derive(Clone)]
    struct Asking {
        questions: Vec<Ask>,
        gone: Rc<RefCell<bool>>,
        sent: Rc<RefCell<Vec<Action>>>,
    }

    impl Link for Asking {
        fn page(&mut self, query: &Query) -> Result<Page, LinkError> {
            let item = Notification {
                id: "session/1".to_owned(),
                project: "p".to_owned(),
                kind: NotificationKind::Question,
                title: "a session asks".to_owned(),
                session: Some("1".to_owned()),
                options: Vec::new(),
                recommended: None,
                questions: self.questions.clone(),
            };
            let node = SessionNode {
                number: "1".to_owned(),
                name: "asker".to_owned(),
                state: SessionState::NeedsOwner,
                context: None,
                age_ms: 0,
                notification: None,
                children: Vec::new(),
                details: SessionDetails {
                    device: String::new(),
                    folder: String::new(),
                    model: String::new(),
                    effort: String::new(),
                    role: String::new(),
                    permissions: String::new(),
                    parent: None,
                },
            };
            Ok(match query {
                Query::Notifications if *self.gone.borrow() => Page::Notifications(Vec::new()),
                Query::Notifications => Page::Notifications(vec![item]),
                Query::Conversation { .. } => Page::Conversation(Conversation {
                    session: "1".to_owned(),
                    entries: Vec::new(),
                    first: 0,
                    total: 0,
                    open: true,
                    busy: false,
                    ask: Some(OpenAsk {
                        notification: item.id,
                        tool: "AskUserQuestion".to_owned(),
                        line: String::new(),
                        questions: item.questions,
                    }),
                    continued_as: None,
                }),
                Query::Sessions => Page::Sessions(vec![ProjectSessions {
                    project: "p".to_owned(),
                    active: vec![node],
                    finished: Vec::new(),
                    outside: Vec::new(),
                }]),
                Query::Projects => Page::Projects(vec![kapel_link::ProjectRow {
                    name: "p".to_owned(),
                    number: 1,
                    system: None,
                    archived: false,
                    active_sessions: 1,
                    needs_owner: 1,
                    running_units: 0,
                }]),
                _ => {
                    let reason = "down".to_owned();
                    return Err(LinkError::Transport { reason });
                }
            })
        }

        fn act(&mut self, action: &Action) -> Result<Done, LinkError> {
            self.sent.borrow_mut().push(action.clone());
            Ok(Done { seq: None })
        }
    }

    fn asking(questions: Vec<Ask>) -> (App, Asking) {
        let link = Asking {
            questions,
            gone: Rc::default(),
            sent: Rc::default(),
        };
        (App::new(Box::new(Live::new(Box::new(link.clone())))), link)
    }

    fn four() -> Vec<Ask> {
        QUESTIONS.map(|question| asked(question, true)).to_vec()
    }

    /// The screen as one run of words, without the borders that wrapped lines stand between.
    fn words(app: &mut App) -> String {
        let shown = render_text(app, 160, 60).replace('│', " ");
        shown.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn assert_described(shown: &str) {
        for (label, description) in OPTIONS {
            assert!(shown.contains(label) && shown.contains(description), "{shown}");
        }
        assert!(!shown.contains('…'), "{shown}");
    }

    fn answers_to(questions: &[&str]) -> Action {
        let chosen = || vec![OPTIONS[0].0.to_owned(), OPTIONS[2].0.to_owned()];
        let answers = questions.iter().map(|&q| (q.to_owned(), chosen())).collect();
        Action::Answer {
            notification: "session/1".to_owned(),
            reply: Reply::Answers { answers },
        }
    }

    #[test]
    fn four_multi_answer_questions_are_marked_and_sent_together_from_the_window() {
        let (mut app, link) = asking(four());
        ctrl(&mut app, 'w');
        for question in QUESTIONS {
            let shown = words(&mut app);
            assert!(shown.contains(question), "{shown}");
            assert_described(&shown);
            typed(&mut app, "13");
            assert!(link.sent.borrow().is_empty());
            let shown = words(&mut app);
            assert!(shown.contains("[x] Supported 3.x only — 3.9 and later"), "{shown}");
            assert!(shown.contains("[ ] All 3.x") && shown.contains("[x] Both"), "{shown}");
            assert!(shown.contains(&t("common.send_marked")), "{shown}");
            typed(&mut app, "s");
        }
        assert_eq!(*link.sent.borrow(), [answers_to(&QUESTIONS)]);
    }

    #[test]
    fn a_second_digit_unmarks_and_nothing_marked_is_not_sent() {
        let (mut app, link) = asking(vec![asked("q", true)]);
        ctrl(&mut app, 'w');
        render_text(&mut app, 160, 60);
        typed(&mut app, "11");
        assert!(!words(&mut app).contains("[x]"));
        typed(&mut app, "s");
        assert_eq!(app.toast, Some(t("common.need_mark")));
        assert!(link.sent.borrow().is_empty());
    }

    #[test]
    fn a_single_answer_question_is_sent_on_the_first_digit() {
        let (mut app, link) = asking(vec![asked("q", false)]);
        ctrl(&mut app, 'w');
        assert_described(&words(&mut app));
        typed(&mut app, "3");
        let answers = [("q".to_owned(), vec!["Both".to_owned()])].into();
        let expected = Action::Answer {
            notification: "session/1".to_owned(),
            reply: Reply::Answers { answers },
        };
        assert_eq!(*link.sent.borrow(), [expected]);
    }

    #[test]
    fn the_marks_of_an_item_that_left_are_dropped() {
        let (mut app, link) = asking(vec![asked("q", true)]);
        assert_eq!(app.source.notices().len(), 1);
        assert_eq!(app.source.answer_notice("session/1", 0), Ok(()));
        assert_eq!(app.source.marks("session/1"), Some(vec![0]));
        link.gone.replace(true);
        assert!(app.source.notices().is_empty());
        link.gone.replace(false);
        assert_eq!(app.source.notices().len(), 1);
        assert_eq!(app.source.marks("session/1"), Some(Vec::new()));
    }

    #[test]
    fn the_conversation_box_lists_the_options_and_enter_sends_the_marked() {
        let (mut app, link) = asking(vec![asked("q", true)]);
        app.open_session("1");
        let shown = words(&mut app);
        assert_described(&shown);
        assert!(
            shown.contains("1 [ ] Supported 3.x only — 3.9 and later 2 [ ] All 3.x"),
            "{shown}"
        );
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.toast, Some(t("common.need_mark")));
        typed(&mut app, "13");
        assert!(words(&mut app).contains("3 [x] Both"));
        assert!(link.sent.borrow().is_empty() && app.input.is_empty());
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(*link.sent.borrow(), [answers_to(&["q"])]);
    }

    #[test]
    fn the_peek_shows_the_descriptions_and_s_sends_the_marked() {
        let (mut app, link) = asking(vec![asked("q", true)]);
        app.go(crate::pages::Page::Sessions);
        typed(&mut app, " ");
        assert_described(&words(&mut app));
        typed(&mut app, "s");
        assert_eq!(app.toast, Some(t("common.need_mark")));
        typed(&mut app, "13");
        assert!(words(&mut app).contains("[x] Both"));
        assert!(link.sent.borrow().is_empty() && app.toast.is_none());
        typed(&mut app, "s");
        assert_eq!(*link.sent.borrow(), [answers_to(&["q"])]);
    }
}
