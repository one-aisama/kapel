//! The live Sessions page: the sessions of the link as session rows (R-126).

use kapel_link::projects::SessionDetails;
use kapel_link::{ContextUse, ConversationEntry, FinishedSession, Page, ProjectSessions, Query, SessionNode};

use super::Live;
use super::work::question;
use crate::data::sessions::{Peek, Place, Question, SessionInfo, SessionState, SessionsSource};
use crate::data::work::Message;
use crate::text::{fill, t};

/// A session as its record tells it; the link carries no connection, and the age only for an
/// active session. The empty project name is that of a session writing a system: it belongs to
/// no project.
fn row(id: String, name: String, project: &str, state: SessionState, details: SessionDetails) -> SessionInfo {
    let system = project.is_empty();
    let place = if system {
        Place::System
    } else if details.parent.is_some() {
        Place::Sub
    } else {
        Place::Central
    };
    SessionInfo {
        id,
        name,
        project: (!system).then(|| project.to_owned()),
        place,
        parent: details.parent,
        device: details.device,
        dir: details.folder,
        age: String::new(),
        state,
        model: details.model,
        effort: details.effort,
        role: details.role,
        permissions: details.permissions,
        connection: String::new(),
        context: None,
        ended: None,
    }
}

/// The context in thousands of tokens.
fn thousands(context: ContextUse) -> Option<(u32, u32)> {
    let part = |tokens: u64| u32::try_from(tokens / 1000).ok();
    Some((part(context.used)?, part(context.available)?))
}

/// An age as a short text in its largest whole unit: minutes, hours or days.
fn age(age_ms: u64) -> String {
    let minutes = age_ms / 60_000;
    let (key, count) = match minutes {
        0..60 => ("sessions.age_minutes", minutes),
        60..1440 => ("sessions.age_hours", minutes / 60),
        _ => ("sessions.age_days", minutes / 1440),
    };
    fill(key, &[("count", &count.to_string())])
}

/// Adds an active session and all under it. The parent is the node above in the tree: a root
/// is central and has none, even when its record names a finished one.
fn add_node(mut node: SessionNode, project: &str, parent: Option<&str>, out: &mut Vec<SessionInfo>) {
    let state = match node.state {
        kapel_link::SessionState::NeedsOwner => SessionState::Approval,
        kapel_link::SessionState::Working => SessionState::Active,
        kapel_link::SessionState::Waiting => SessionState::Waiting,
        kapel_link::SessionState::Finished => SessionState::Done,
    };
    node.details.parent = parent.map(str::to_owned);
    let id = node.number.clone();
    out.push(SessionInfo {
        age: age(node.age_ms),
        context: node.context.and_then(thousands),
        ..row(node.number, node.name, project, state, node.details)
    });
    for child in node.children {
        add_node(child, project, Some(&id), out);
    }
}

/// How a session ended: a known word of the link as its text, another word as it is.
fn ending(word: String) -> String {
    match word.as_str() {
        "finished" => t("sessions.ended_finished"),
        "error" => t("sessions.ended_error"),
        "dropped" => t("sessions.ended_dropped"),
        _ => word,
    }
}

/// An entry of the journal as a session.
fn finished(entry: FinishedSession, project: &str) -> SessionInfo {
    SessionInfo {
        ended: Some(ending(entry.ended)),
        ..row(entry.number, entry.name, project, SessionState::Done, entry.details)
    }
}

/// An outside session is only a line of text for an open session: its id is made from its
/// position, and nothing else is known of it.
fn outside(index: usize, line: String, project: &str) -> SessionInfo {
    let unknown = SessionDetails {
        device: String::new(),
        folder: String::new(),
        model: String::new(),
        effort: String::new(),
        role: String::new(),
        permissions: String::new(),
        parent: None,
    };
    let id = format!("outside/{project}/{index}");
    SessionInfo {
        place: Place::Outside,
        ..row(id, line, project, SessionState::Active, unknown)
    }
}

/// Adds the sessions of one project: the active trees, the journal, then the outside ones.
fn add_project(sessions: ProjectSessions, out: &mut Vec<SessionInfo>) {
    let project = sessions.project;
    for node in sessions.active {
        add_node(node, &project, None, out);
    }
    out.extend(sessions.finished.into_iter().map(|entry| finished(entry, &project)));
    add_outside(sessions.outside, &project, out);
}

/// Adds the outside sessions of one project.
fn add_outside(lines: Vec<String>, project: &str, out: &mut Vec<SessionInfo>) {
    let lines = lines.into_iter().enumerate();
    out.extend(lines.map(|(index, line)| outside(index, line, project)));
}

impl SessionsSource for Live {
    fn sessions(&self) -> Vec<SessionInfo> {
        let mut out = Vec::new();
        if let Some(Page::Sessions(projects)) = self.page(&Query::Sessions) {
            for sessions in projects {
                add_project(sessions, &mut out);
            }
        }
        out
    }

    fn all_sessions(&self) -> Vec<SessionInfo> {
        let mut out = self.sessions();
        if let Some(Page::Sessions(projects)) = self.page(&Query::OutsideSessions) {
            for sessions in projects {
                add_outside(sessions.outside, &sessions.project, &mut out);
            }
        }
        out
    }

    fn peek(&self, id: &str) -> Peek {
        let Some(page) = self.conversation_page(id) else {
            return Peek::default();
        };
        let mut newest_first = page.entries.into_iter().rev();
        let last_answer = newest_first.find_map(|entry| match entry {
            // The panel gives the answer one line.
            ConversationEntry::Model { text } => Some(text.split_whitespace().collect::<Vec<_>>().join(" ")),
            _ => None,
        });
        // The same box as in the work area, so the option numbers are those `answer` reads.
        let asked = page.ask.map(|ask| {
            let given = self.answers.get(&ask.notification);
            question(ask, given, &self.marks.borrow())
        });
        let question = match asked {
            Some(Message::Question {
                text, options, marked, ..
            }) => Some(Question { text, options, marked }),
            _ => None,
        };
        Peek { last_answer, question }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use kapel_link::{Action, Ask, Conversation, Done, Link, LinkError, OpenAsk, Reply};

    use super::super::tests::live;
    use super::*;
    use crate::app::App;
    use crate::draw::rows::Kind;
    use crate::pages::sessions::Sessions;
    use crate::pages::{PageImpl, Win};
    use crate::shot::{render_text, typed};
    use crate::tree::tree;

    fn node(number: &str, context: Option<(u64, u64)>, children: Vec<SessionNode>) -> SessionNode {
        SessionNode {
            number: number.to_owned(),
            name: "n".to_owned(),
            state: kapel_link::SessionState::NeedsOwner,
            context: context.map(|(used, available)| ContextUse { used, available }),
            age_ms: 5,
            notification: None,
            children,
            details: SessionDetails {
                device: "d".to_owned(),
                folder: "f".to_owned(),
                model: "m".to_owned(),
                effort: "e".to_owned(),
                role: "r".to_owned(),
                permissions: "p".to_owned(),
                parent: Some("0".to_owned()),
            },
        }
    }

    #[test]
    fn active_sessions_form_a_tree_with_parents() {
        let below = node("2", None, vec![node("3", None, Vec::new())]);
        let page = Page::Sessions(vec![ProjectSessions {
            project: "p".to_owned(),
            active: vec![node("1", Some((42_900, 200_000)), vec![below])],
            finished: Vec::new(),
            outside: Vec::new(),
        }]);
        let rows = live(Ok(page), Ok(Done { seq: None })).0.sessions();
        let shown: Vec<_> = tree(&rows, "p")
            .into_iter()
            .map(|(index, prefix)| prefix + &rows[index].id)
            .collect();
        assert_eq!(shown, ["1", "└─ 2", "   └─ 3"]);
        let parents: Vec<_> = rows.iter().map(|s| s.parent.as_deref()).collect();
        assert_eq!(parents, [None, Some("1"), Some("2")]);
        let places: Vec<_> = rows.iter().map(|s| s.place).collect();
        assert_eq!(places, [Place::Central, Place::Sub, Place::Sub]);
        assert_eq!(rows[0].context, Some((42, 200)));
        assert_eq!(rows[1].context, None);
        assert_eq!(rows[0].state, SessionState::Approval);
        let record = [&rows[0].device, &rows[0].dir, &rows[0].model, &rows[0].effort];
        assert_eq!(record, ["d", "f", "m", "e"]);
        assert_eq!([&rows[0].role, &rows[0].permissions], ["r", "p"]);
        assert_eq!(rows[0].age, age(5));
    }

    #[test]
    fn the_other_states_are_mapped() {
        use kapel_link::SessionState as Link;
        let states = [Link::Working, Link::Waiting, Link::Finished];
        let active = states.map(|state| SessionNode {
            state,
            ..node("1", None, Vec::new())
        });
        let page = Page::Sessions(vec![ProjectSessions {
            project: "p".to_owned(),
            active: active.to_vec(),
            finished: Vec::new(),
            outside: Vec::new(),
        }]);
        let rows = live(Ok(page), Ok(Done { seq: None })).0.sessions();
        let shown: Vec<_> = rows.iter().map(|s| s.state).collect();
        let expected = [SessionState::Active, SessionState::Waiting, SessionState::Done];
        assert_eq!(shown, expected);
    }

    #[test]
    fn an_age_is_a_text_in_its_largest_whole_unit() {
        let minute = 60_000;
        let hour = 60 * minute;
        let day = 24 * hour;
        let cases = [
            (0, "sessions.age_minutes", "0"),
            (minute - 1, "sessions.age_minutes", "0"),
            (hour - 1, "sessions.age_minutes", "59"),
            (hour, "sessions.age_hours", "1"),
            (day - 1, "sessions.age_hours", "23"),
            (day, "sessions.age_days", "1"),
            (40 * day, "sessions.age_days", "40"),
        ];
        for (age_ms, key, count) in cases {
            let text = age(age_ms);
            assert_eq!(text, fill(key, &[("count", count)]), "{age_ms}");
            assert!(text.contains(count) && text != key, "{age_ms}");
        }
    }

    fn entry(number: &str, ended: &str) -> FinishedSession {
        FinishedSession {
            number: number.to_owned(),
            name: "old".to_owned(),
            at_ms: 5,
            details: node(number, None, Vec::new()).details,
            ended: ended.to_owned(),
        }
    }

    #[test]
    fn finished_and_outside_sessions_are_mapped() {
        let words = ["finished", "error", "dropped", "other word"];
        let page = Page::Sessions(vec![ProjectSessions {
            project: "p".to_owned(),
            active: Vec::new(),
            finished: words.iter().map(|word| entry(word, word)).collect(),
            outside: vec!["fix in f".to_owned()],
        }]);
        let rows = live(Ok(page), Ok(Done { seq: None })).0.sessions();
        assert_eq!(rows.len(), 5);
        let ended: Vec<_> = rows[..4].iter().filter_map(|s| s.ended.clone()).collect();
        let keys = [
            "sessions.ended_finished",
            "sessions.ended_error",
            "sessions.ended_dropped",
        ];
        let mut expected = keys.map(t).to_vec();
        assert!(keys.iter().zip(&expected).all(|(key, text)| key != text));
        expected.push("other word".to_owned());
        assert_eq!(ended, expected);
        let old = &rows[0];
        assert_eq!((old.id.as_str(), old.name.as_str()), ("finished", "old"));
        assert_eq!((old.state, old.parent.as_deref()), (SessionState::Done, Some("0")));
        assert_eq!((old.age.as_str(), old.context), ("", None));
        let outside = &rows[4];
        let named = (outside.id.as_str(), outside.name.as_str());
        assert_eq!(named, ("outside/p/0", "fix in f"));
        assert_eq!((outside.place, outside.project.as_deref()), (Place::Outside, Some("p")));
        assert_eq!((outside.device.as_str(), outside.context), ("", None));
        assert_eq!(outside.ended, None);
    }

    #[test]
    fn sessions_of_no_project_are_listed_as_system_sessions() {
        let page = Page::Sessions(vec![ProjectSessions {
            project: String::new(),
            active: vec![node("1", None, vec![node("2", None, Vec::new())])],
            finished: vec![entry("3", "finished")],
            outside: Vec::new(),
        }]);
        let app = App::new(Box::new(live(Ok(page), Ok(Done { seq: None })).0));
        let rows = app.source.sessions();
        assert!(rows.iter().all(|s| s.place == Place::System && s.project.is_none()));
        let view = Sessions.view(&app, &Win::new(crate::pages::Page::Sessions));
        let shown: Vec<_> = view
            .rows
            .iter()
            .filter(|r| matches!(r.kind, Kind::Head | Kind::Item))
            .map(|r| r.cells.iter().take(2).map(|c| c.text.clone()).collect::<Vec<_>>())
            .collect();
        let system = t("sessions.system_project");
        let live_row = vec!["n".to_owned(), system.clone()];
        let expected = [
            vec![t("sessions.head_projects")],
            vec![t("sessions.head_systems")],
            live_row.clone(),
            live_row,
            vec![t("sessions.head_journal")],
            vec!["old".to_owned(), system],
        ];
        assert_eq!(shown, expected);
    }

    /// A link that notes its queries and knows one outside session.
    struct Noting(Rc<RefCell<Vec<Query>>>);

    impl Link for Noting {
        fn page(&mut self, query: &Query) -> Result<kapel_link::Page, LinkError> {
            self.0.borrow_mut().push(query.clone());
            let reason = "down".to_owned();
            if *query != Query::OutsideSessions {
                return Err(LinkError::Transport { reason });
            }
            Ok(Page::Sessions(vec![ProjectSessions {
                project: "p".to_owned(),
                active: Vec::new(),
                finished: Vec::new(),
                outside: vec!["fix in f".to_owned()],
            }]))
        }

        fn act(&mut self, _action: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn only_the_pages_that_show_outside_sessions_ask_for_them() {
        use crate::pages::Page as Shown;
        let asked: Rc<RefCell<Vec<Query>>> = Rc::default();
        let mut app = App::new(Box::new(Live::new(Box::new(Noting(Rc::clone(&asked))))));
        let outside = || asked.borrow().contains(&Query::OutsideSessions);
        render_text(&mut app, 160, 48);
        for page in [Shown::Projects, Shown::Processes, Shown::Settings] {
            app.go(page);
            render_text(&mut app, 160, 48);
        }
        assert!(!outside());
        for page in [Shown::Sessions, Shown::Switch] {
            asked.borrow_mut().clear();
            app.go(page);
            render_text(&mut app, 160, 48);
            assert!(outside());
        }
        app.open_session("outside/p/0");
        assert_eq!(app.cur_session().map(|s| s.name), Some("fix in f".to_owned()));
    }

    #[test]
    fn a_failed_query_gives_no_sessions() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert!(source.sessions().is_empty());
    }

    /// A link with one system session, its conversation and its open ask.
    struct Asking {
        questions: Vec<Ask>,
        sent: Rc<RefCell<Vec<Action>>>,
    }

    impl Link for Asking {
        fn page(&mut self, query: &Query) -> Result<Page, LinkError> {
            let text = |text: &str| text.to_owned();
            match query {
                Query::Sessions => Ok(Page::Sessions(vec![ProjectSessions {
                    project: String::new(),
                    active: vec![node("1", None, Vec::new())],
                    finished: Vec::new(),
                    outside: Vec::new(),
                }])),
                Query::Conversation { session, .. } if session == "1" => Ok(Page::Conversation(Conversation {
                    session: text("1"),
                    entries: vec![
                        ConversationEntry::Model { text: text("old") },
                        ConversationEntry::Model {
                            text: text("two\nlines"),
                        },
                        ConversationEntry::Owner { text: text("o") },
                    ],
                    first: 0,
                    total: 3,
                    open: true,
                    busy: false,
                    ask: Some(OpenAsk {
                        notification: text("i"),
                        tool: text("run"),
                        line: text("ls"),
                        questions: self.questions.clone(),
                    }),
                    continued_as: None,
                })),
                _ => Err(LinkError::Transport { reason: text("down") }),
            }
        }

        fn act(&mut self, action: &Action) -> Result<Done, LinkError> {
            self.sent.borrow_mut().push(action.clone());
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn an_answer_key_on_the_peek_panel_answers_the_open_ask() {
        let asked = |question: &str, option: &str| Ask {
            question: question.to_owned(),
            options: vec![option.to_owned()],
            multi: false,
            descriptions: Vec::new(),
        };
        let answers =
            [("one?", "a"), ("two?", "b")].map(|(question, label)| (question.to_owned(), vec![label.to_owned()]));
        let permission = Question {
            text: "run ls".to_owned(),
            options: vec![t("work.allow"), t("work.deny")],
            marked: None,
        };
        let first = Question {
            text: "one?".to_owned(),
            options: vec!["a".to_owned()],
            marked: None,
        };
        let cases = [
            (Vec::new(), permission, "1", Reply::Allow),
            (
                vec![asked("one?", "a"), asked("two?", "b")],
                first,
                "11",
                Reply::Answers {
                    answers: answers.into(),
                },
            ),
        ];
        for (questions, shown, keys, reply) in cases {
            let sent: Rc<RefCell<Vec<Action>>> = Rc::default();
            let link = Asking {
                questions,
                sent: Rc::clone(&sent),
            };
            let mut app = App::new(Box::new(Live::new(Box::new(link))));
            let expected = Peek {
                last_answer: Some("two lines".to_owned()),
                question: Some(shown),
            };
            assert_eq!(app.source.peek("1"), expected);
            app.go(crate::pages::Page::Sessions);
            typed(&mut app, " ");
            typed(&mut app, keys);
            let notification = "i".to_owned();
            assert_eq!(*sent.borrow(), [Action::Answer { notification, reply }]);
        }
    }
}
