//! The live work area: the conversation with a session and the message sent to it (R-125).

use std::collections::{BTreeMap, BTreeSet};

use kapel_link::{Action, Ask, Conversation, ConversationEntry, OpenAsk, Page, Query, Reply, SessionNode};

use super::Live;
use crate::data::Refusal;
use crate::data::work::{Message, SessionDraft, WorkSource};
use crate::text::{fill, t};

/// The labels chosen so far for the questions of one ask, by question text.
pub(super) type Answers = BTreeMap<String, Vec<String>>;

/// The first question of an ask that has no chosen label yet.
pub(super) fn unanswered<'a>(questions: &'a [Ask], given: Option<&Answers>) -> Option<&'a Ask> {
    let open = |ask: &&Ask| given.is_none_or(|given| !given.contains_key(&ask.question));
    questions.iter().find(open)
}

/// An entry of the link as a message of the work area.
fn message(entry: ConversationEntry) -> Message {
    match entry {
        ConversationEntry::Owner { text } => Message::User(text),
        ConversationEntry::Model { text } => Message::Agent(text),
        ConversationEntry::Tool { name, line } => Message::Tool {
            name,
            arg: line,
            result: String::new(),
        },
        ConversationEntry::Note { text } => Message::Note(text),
    }
}

/// The open ask as a question box: its first unanswered question, or the permission request.
pub(super) fn question(ask: OpenAsk, given: Option<&Answers>) -> Message {
    let (text, options) = match unanswered(&ask.questions, given) {
        Some(open) => (open.question.clone(), open.options.clone()),
        None => (
            format!("{} {}", ask.tool, ask.line),
            vec![t("work.allow"), t("work.deny")],
        ),
    };
    Message::Question {
        text,
        options,
        answered: None,
    }
}

/// Adds the numbers of these sessions and of all under them.
fn add_numbers(nodes: Vec<SessionNode>, out: &mut BTreeSet<String>) {
    for node in nodes {
        out.insert(node.number);
        add_numbers(node.children, out);
    }
}

impl Live {
    /// The numbers of all sessions of the project, active and finished; `None` when the query fails.
    fn session_numbers(&self, project: &str) -> Option<BTreeSet<String>> {
        let query = Query::ProjectSessions {
            project: project.to_owned(),
        };
        let Some(Page::ProjectSessions(page)) = self.page(&query) else {
            return None;
        };
        let mut numbers: BTreeSet<String> = page.finished.into_iter().map(|entry| entry.number).collect();
        add_numbers(page.active, &mut numbers);
        Some(numbers)
    }

    /// The end of the conversation of the session; `None` when the query fails.
    pub(super) fn conversation_page(&self, id: &str) -> Option<Conversation> {
        let query = Query::Conversation {
            session: id.to_owned(),
            before: None,
            limit: 500,
        };
        match self.page(&query) {
            Some(Page::Conversation(page)) => Some(page),
            _ => None,
        }
    }
}

impl Live {
    /// Takes the label for the first open question of the ask; the last one sends all of them.
    fn take_label(&mut self, ask: &OpenAsk, label: String) -> Result<(), Refusal> {
        let notification = ask.notification.clone();
        // A copy: a refused send leaves the last question open for another try.
        let mut answers = self.answers.get(&notification).cloned().unwrap_or_default();
        let open = unanswered(&ask.questions, Some(&answers)).ok_or(Refusal::Already)?;
        answers.insert(open.question.clone(), vec![label]);
        if unanswered(&ask.questions, Some(&answers)).is_some() {
            self.answers.insert(notification, answers);
            return Ok(());
        }
        self.act_saying(&Action::Answer {
            notification: notification.clone(),
            reply: Reply::Answers { answers },
        })?;
        self.answers.remove(&notification);
        Ok(())
    }
}

impl WorkSource for Live {
    fn conversation(&self, id: &str) -> Vec<Message> {
        let Some(page) = self.conversation_page(id) else {
            return Vec::new();
        };
        let count = page.first.to_string();
        let earlier = (page.first > 0).then(|| Message::Note(fill("work.earlier", &[("count", &count)])));
        let entries = page.entries.into_iter().map(message);
        earlier
            .into_iter()
            .chain(entries)
            .chain(page.ask.map(|ask| {
                let given = self.answers.get(&ask.notification);
                question(ask, given)
            }))
            .collect()
    }

    fn journal_fault(&self) -> Option<String> {
        match self.page(&Query::Health) {
            Some(Page::Health(health)) => health.journal_fault,
            _ => None,
        }
    }

    fn send(&mut self, id: &str, text: &str) -> Result<(), Refusal> {
        let page = self.conversation_page(id);
        let open = page.as_ref().is_none_or(|page| page.open);
        let asked = page.and_then(|page| page.ask).filter(|ask| !ask.questions.is_empty());
        let text = text.to_owned();
        let done = match asked {
            // The core takes one text for one question only.
            Some(ask) if ask.questions.len() > 1 => self.take_label(&ask, text),
            Some(ask) => self.act_saying(&Action::Answer {
                notification: ask.notification,
                reply: Reply::Text { text },
            }),
            None => self.act_saying(&Action::SendMessage {
                session: id.to_owned(),
                text,
            }),
        };
        match done {
            Err(Refusal::Said(_)) if !open => Err(Refusal::Finished),
            done => done,
        }
    }

    fn give_word(&mut self, project: &str, kind: &str, target: &str, yes: bool, text: &str) -> Result<(), Refusal> {
        // The core takes no empty word: without a text the word is the verdict itself.
        let said = |verdict: &str| if text.is_empty() { verdict } else { text }.to_owned();
        let reply = if yes {
            Reply::Yes { text: said("yes") }
        } else {
            Reply::No { reason: said("no") }
        };
        self.act_saying(&Action::GiveWord {
            project: project.to_owned(),
            kind: kind.to_owned(),
            target: target.to_owned(),
            reply,
        })
    }

    fn interrupt_session(&mut self, id: &str) -> Result<(), Refusal> {
        self.act_saying(&Action::InterruptSession { session: id.to_owned() })
    }

    fn close_session(&mut self, id: &str) -> Result<(), Refusal> {
        self.act_saying(&Action::CloseSession { session: id.to_owned() })
    }

    fn session_command(&mut self, id: &str, command: &str, args: &str) -> Result<(), Refusal> {
        let open = self.conversation_page(id).is_none_or(|page| page.open);
        let action = Action::SessionCommand {
            session: id.to_owned(),
            command: command.to_owned(),
            args: args.split_whitespace().map(str::to_owned).collect(),
        };
        match self.act(&action) {
            Err(Refusal::Invalid) if !open => Err(Refusal::Finished),
            done => done,
        }
    }

    fn continue_session(&mut self, id: &str, text: &str) -> Result<String, Refusal> {
        self.act(&Action::ContinueSession {
            number: id.to_owned(),
            message: text.to_owned(),
        })?;
        let page = self.conversation_page(id);
        page.and_then(|page| page.continued_as).ok_or(Refusal::NotFound)
    }

    fn session_defaults(&self, project: &str) -> Option<SessionDraft> {
        let query = Query::NewSessionDefaults {
            project: project.to_owned(),
        };
        let Some(Page::NewSessionDefaults(defaults)) = self.page(&query) else {
            return None;
        };
        Some(SessionDraft {
            project: project.to_owned(),
            device: defaults.device,
            folder: defaults.folder,
            role: defaults.role,
            model: defaults.model,
            effort: defaults.effort,
            permissions: defaults.permissions,
            message: t("work.first_message"),
        })
    }

    fn start_session(&mut self, draft: &SessionDraft) -> Result<String, Refusal> {
        let known = self.session_numbers(&draft.project).ok_or(Refusal::Unavailable)?;
        let sent = draft.clone();
        self.act(&Action::NewSession {
            project: sent.project,
            device: sent.device,
            folder: sent.folder,
            role: sent.role,
            model: sent.model,
            effort: sent.effort,
            permissions: sent.permissions,
            message: sent.message,
        })?;
        let now = self.session_numbers(&draft.project).ok_or(Refusal::NotFound)?;
        let mut new = now.difference(&known);
        let started = new.find(|number| number.starts_with("owner-"));
        started.cloned().ok_or(Refusal::NotFound)
    }

    fn answer(&mut self, id: &str, option: usize) -> Result<(), Refusal> {
        let page = self.conversation_page(id).ok_or(Refusal::Unavailable)?;
        let ask = page.ask.ok_or(Refusal::Already)?;
        if ask.questions.is_empty() {
            let reply = match option {
                0 => Reply::Allow,
                1 => Reply::Deny {
                    reason: "denied by the owner".to_owned(),
                },
                _ => return Err(Refusal::Invalid),
            };
            let notification = ask.notification;
            return self.act_saying(&Action::Answer { notification, reply });
        }
        let given = self.answers.get(&ask.notification);
        let open = unanswered(&ask.questions, given).ok_or(Refusal::Already)?;
        let label = open.options.get(option).ok_or(Refusal::Invalid)?.clone();
        self.take_label(&ask, label)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use kapel_link::projects::SessionDetails;
    use kapel_link::{Done, FinishedSession, Link, LinkError, ProjectSessions, SessionDefaults};

    use super::super::tests::live;
    use super::*;

    /// A stand-in link whose sessions page gains the given numbers once an action is done.
    struct Starting {
        gained: Vec<&'static str>,
        refused: bool,
        sent: Rc<RefCell<Vec<Action>>>,
    }

    /// A journal entry of a session with this number.
    fn ended(number: &str) -> FinishedSession {
        let text = |text: &str| text.to_owned();
        FinishedSession {
            number: text(number),
            name: text("n"),
            at_ms: 1,
            details: SessionDetails {
                device: text("d"),
                folder: text("f"),
                model: text("m"),
                effort: text("e"),
                role: text("r"),
                permissions: text("a"),
                parent: None,
            },
            ended: text("finished"),
        }
    }

    impl Link for Starting {
        fn page(&mut self, query: &Query) -> Result<Page, LinkError> {
            let project = "p".to_owned();
            assert_eq!(
                *query,
                Query::ProjectSessions {
                    project: project.clone()
                }
            );
            let mut numbers = vec!["owner-1"];
            if !self.sent.borrow().is_empty() {
                numbers.extend(&self.gained);
            }
            Ok(Page::ProjectSessions(ProjectSessions {
                project,
                active: Vec::new(),
                finished: numbers.into_iter().map(ended).collect(),
                outside: Vec::new(),
            }))
        }

        fn act(&mut self, action: &Action) -> Result<Done, LinkError> {
            self.sent.borrow_mut().push(action.clone());
            if self.refused {
                let reason = "no".to_owned();
                return Err(LinkError::Refused { reason });
            }
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn a_started_session_is_sent_as_drafted_and_its_new_number_is_given() {
        let text = |text: &str| text.to_owned();
        let draft = SessionDraft {
            project: text("p"),
            device: text("d"),
            folder: text("f"),
            role: text("r"),
            model: text("m"),
            effort: text("e"),
            permissions: text("a"),
            message: text("go"),
        };
        let expected = Action::NewSession {
            project: text("p"),
            device: text("d"),
            folder: text("f"),
            role: text("r"),
            model: text("m"),
            effort: text("e"),
            permissions: text("a"),
            message: text("go"),
        };
        let cases = [
            (vec!["creation-2", "owner-3"], false, Ok(text("owner-3"))),
            (vec!["creation-2"], false, Err(Refusal::NotFound)),
            (Vec::new(), true, Err(Refusal::Invalid)),
        ];
        for (gained, refused, result) in cases {
            let sent = Rc::default();
            let link = Starting {
                gained,
                refused,
                sent: Rc::clone(&sent),
            };
            assert_eq!(Live::new(Box::new(link)).start_session(&draft), result);
            assert_eq!(*sent.borrow(), std::slice::from_ref(&expected));
        }
    }

    #[test]
    fn the_defaults_of_a_session_come_with_the_first_message() {
        let text = |text: &str| text.to_owned();
        let page = Page::NewSessionDefaults(SessionDefaults {
            device: text("d"),
            folder: text("f"),
            role: text("r"),
            model: text("m"),
            effort: text("e"),
            permissions: text("a"),
        });
        let expected = SessionDraft {
            project: text("p"),
            device: text("d"),
            folder: text("f"),
            role: text("r"),
            model: text("m"),
            effort: text("e"),
            permissions: text("a"),
            message: t("work.first_message"),
        };
        let (source, _) = live(Ok(page), Ok(Done { seq: None }));
        assert_eq!(source.session_defaults("p"), Some(expected));
    }

    fn page(first: u64) -> Page {
        let text = |text: &str| text.to_owned();
        Page::Conversation(Conversation {
            session: text("1"),
            entries: vec![
                ConversationEntry::Owner { text: text("o") },
                ConversationEntry::Model { text: text("m") },
                ConversationEntry::Tool {
                    name: text("n"),
                    line: text("l"),
                },
                ConversationEntry::Note { text: text("x") },
            ],
            first,
            total: first + 4,
            open: true,
            busy: false,
            ask: None,
            continued_as: None,
        })
    }

    #[test]
    fn both_kinds_of_ask_are_mapped_as_the_last_message() {
        let asked = Ask {
            question: "which?".to_owned(),
            options: vec!["c".to_owned()],
            multi: false,
        };
        let permission = ("run ls", vec![t("work.allow"), t("work.deny")]);
        let cases = [
            (Vec::new(), permission),
            (vec![asked], ("which?", vec!["c".to_owned()])),
        ];
        for (questions, (text, options)) in cases {
            let Page::Conversation(mut conversation) = page(0) else {
                unreachable!()
            };
            conversation.ask = Some(OpenAsk {
                notification: "i".to_owned(),
                tool: "run".to_owned(),
                line: "ls".to_owned(),
                questions,
            });
            let (source, _) = live(Ok(Page::Conversation(conversation)), Ok(Done { seq: None }));
            let got = source.conversation("1");
            let expected = Message::Question {
                text: text.to_owned(),
                options,
                answered: None,
            };
            assert_eq!(got.len(), 5);
            assert_eq!(got.last(), Some(&expected));
        }
    }

    #[test]
    fn entries_are_mapped_after_a_note_on_the_earlier_ones() {
        let tool = Message::Tool {
            name: "n".to_owned(),
            arg: "l".to_owned(),
            result: String::new(),
        };
        let entries = [
            Message::User("o".to_owned()),
            Message::Agent("m".to_owned()),
            tool,
            Message::Note("x".to_owned()),
        ];
        let (source, _) = live(Ok(page(0)), Ok(Done { seq: None }));
        assert_eq!(source.conversation("1"), entries);
        let (source, _) = live(Ok(page(3)), Ok(Done { seq: None }));
        let got = source.conversation("1");
        let earlier = Message::Note(fill("work.earlier", &[("count", "3")]));
        assert_eq!(got.first(), Some(&earlier));
        assert_eq!(got.get(1..), Some(&entries[..]));
    }

    #[test]
    fn send_gives_a_message_or_the_answer_to_a_question() {
        let message = Action::SendMessage {
            session: "1".to_owned(),
            text: "go".to_owned(),
        };
        let answer = Action::Answer {
            notification: "i".to_owned(),
            reply: Reply::Text { text: "go".to_owned() },
        };
        let asked = Ask {
            question: "which?".to_owned(),
            options: vec!["c".to_owned()],
            multi: false,
        };
        let cases = [
            (None, &message),
            (Some(Vec::new()), &message),
            (Some(vec![asked]), &answer),
        ];
        for (questions, expected) in cases {
            let Page::Conversation(mut conversation) = page(0) else {
                unreachable!()
            };
            conversation.ask = questions.map(|questions| OpenAsk {
                notification: "i".to_owned(),
                tool: "run".to_owned(),
                line: "ls".to_owned(),
                questions,
            });
            let (mut source, sent) = live(Ok(Page::Conversation(conversation)), Ok(Done { seq: None }));
            assert_eq!(source.send("1", "go"), Ok(()));
            assert_eq!(*sent.borrow(), std::slice::from_ref(expected));
        }
    }

    #[test]
    fn a_permission_request_is_allowed_or_denied() {
        let Page::Conversation(mut conversation) = page(0) else {
            unreachable!()
        };
        conversation.ask = Some(OpenAsk {
            notification: "i".to_owned(),
            tool: "run".to_owned(),
            line: "ls".to_owned(),
            questions: Vec::new(),
        });
        let (mut source, sent) = live(Ok(Page::Conversation(conversation)), Ok(Done { seq: None }));
        assert_eq!(source.answer("1", 0), Ok(()));
        assert_eq!(source.answer("1", 1), Ok(()));
        assert_eq!(source.answer("1", 2), Err(Refusal::Invalid));
        let reason = "denied by the owner".to_owned();
        let expected = [Reply::Allow, Reply::Deny { reason }].map(|reply| Action::Answer {
            notification: "i".to_owned(),
            reply,
        });
        assert_eq!(*sent.borrow(), expected);
        let (mut source, sent) = live(Ok(page(0)), Ok(Done { seq: None }));
        assert_eq!(source.answer("1", 0), Err(Refusal::Already));
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn two_questions_are_answered_one_by_one_and_sent_together() {
        let asked = |question: &str, option: &str| Ask {
            question: question.to_owned(),
            options: vec![option.to_owned()],
            multi: false,
        };
        let Page::Conversation(mut conversation) = page(0) else {
            unreachable!()
        };
        conversation.ask = Some(OpenAsk {
            notification: "i".to_owned(),
            tool: "run".to_owned(),
            line: "ls".to_owned(),
            questions: vec![asked("one?", "a"), asked("two?", "b")],
        });
        let (mut source, sent) = live(Ok(Page::Conversation(conversation)), Ok(Done { seq: None }));
        assert_eq!(source.answer("1", 1), Err(Refusal::Invalid));
        assert_eq!(source.answer("1", 0), Ok(()));
        assert!(sent.borrow().is_empty());
        let shown = source.conversation("1").pop();
        assert!(matches!(shown, Some(Message::Question { text, .. }) if text == "two?"));
        assert_eq!(source.answer("1", 0), Ok(()));
        let labels = [("one?", "a"), ("two?", "b")];
        let answers = labels.map(|(question, label)| (question.to_owned(), vec![label.to_owned()]));
        let expected = Action::Answer {
            notification: "i".to_owned(),
            reply: Reply::Answers {
                answers: answers.into(),
            },
        };
        assert_eq!(*sent.borrow(), [expected]);
        let shown = source.conversation("1").pop();
        assert!(matches!(shown, Some(Message::Question { text, .. }) if text == "one?"));
    }

    #[test]
    fn a_typed_message_answers_the_open_one_of_two_questions() {
        let asked = |question: &str| Ask {
            question: question.to_owned(),
            options: vec!["a".to_owned()],
            multi: false,
        };
        let Page::Conversation(mut conversation) = page(0) else {
            unreachable!()
        };
        conversation.ask = Some(OpenAsk {
            notification: "i".to_owned(),
            tool: "run".to_owned(),
            line: "ls".to_owned(),
            questions: vec![asked("one?"), asked("two?")],
        });
        let (mut source, sent) = live(Ok(Page::Conversation(conversation)), Ok(Done { seq: None }));
        assert_eq!(source.send("1", "first"), Ok(()));
        assert!(sent.borrow().is_empty());
        let shown = source.conversation("1").pop();
        assert!(matches!(shown, Some(Message::Question { text, .. }) if text == "two?"));
        assert_eq!(source.send("1", "second"), Ok(()));
        let words = [("one?", "first"), ("two?", "second")];
        let answers = words.map(|(question, word)| (question.to_owned(), vec![word.to_owned()]));
        let expected = Action::Answer {
            notification: "i".to_owned(),
            reply: Reply::Answers {
                answers: answers.into(),
            },
        };
        assert_eq!(*sent.borrow(), [expected]);
    }

    #[test]
    fn a_refused_send_gives_finished_when_the_session_is_not_open() {
        for (open, refusal) in [(false, Refusal::Finished), (true, Refusal::Said("no".to_owned()))] {
            let Page::Conversation(mut conversation) = page(0) else {
                unreachable!()
            };
            conversation.open = open;
            let reason = "no".to_owned();
            let refused = Err(LinkError::Refused { reason });
            let (mut source, _) = live(Ok(Page::Conversation(conversation)), refused);
            assert_eq!(source.send("1", "go"), Err(refusal));
        }
    }

    #[test]
    fn a_refused_answer_gives_the_reason_of_the_core() {
        let Page::Conversation(mut conversation) = page(0) else {
            unreachable!()
        };
        conversation.ask = Some(OpenAsk {
            notification: "i".to_owned(),
            tool: "run".to_owned(),
            line: "ls".to_owned(),
            questions: Vec::new(),
        });
        let reason = "no such question".to_owned();
        let refused = Err(LinkError::Refused { reason: reason.clone() });
        let (mut source, _) = live(Ok(Page::Conversation(conversation)), refused);
        assert_eq!(source.answer("1", 0), Err(Refusal::Said(reason)));
    }

    #[test]
    fn a_refused_final_answer_gives_the_reason_and_keeps_the_question() {
        let Page::Conversation(mut conversation) = page(0) else {
            unreachable!()
        };
        conversation.ask = Some(OpenAsk {
            notification: "i".to_owned(),
            tool: "run".to_owned(),
            line: "ls".to_owned(),
            questions: vec![Ask {
                question: "one?".to_owned(),
                options: vec!["a".to_owned()],
                multi: false,
            }],
        });
        let reason = "no such question".to_owned();
        let refused = Err(LinkError::Refused { reason: reason.clone() });
        let (mut source, _) = live(Ok(Page::Conversation(conversation)), refused);
        assert_eq!(source.answer("1", 0), Err(Refusal::Said(reason)));
        let shown = source.conversation("1").pop();
        assert!(matches!(shown, Some(Message::Question { text, .. }) if text == "one?"));
    }

    #[test]
    fn a_word_is_sent_and_a_refusal_gives_the_reason() {
        let (mut source, sent) = live(Ok(page(0)), Ok(Done { seq: None }));
        assert_eq!(source.give_word("p", "security_ban", "net", true, ""), Ok(()));
        assert_eq!(source.give_word("p", "security_ban", "net", false, "wide"), Ok(()));
        let replies = [
            Reply::Yes { text: "yes".to_owned() },
            Reply::No {
                reason: "wide".to_owned(),
            },
        ];
        let expected = replies.map(|reply| Action::GiveWord {
            project: "p".to_owned(),
            kind: "security_ban".to_owned(),
            target: "net".to_owned(),
            reply,
        });
        assert_eq!(*sent.borrow(), expected);
        let reason = "no project p".to_owned();
        let refused = Err(LinkError::Refused { reason: reason.clone() });
        let (mut source, _) = live(Ok(page(0)), refused);
        let done = source.give_word("p", "security_ban", "net", true, "");
        assert_eq!(done, Err(Refusal::Said(reason)));
    }

    #[test]
    fn an_interrupt_and_a_close_are_sent_and_a_refusal_gives_the_reason() {
        let (mut source, sent) = live(Ok(page(0)), Ok(Done { seq: None }));
        assert_eq!(source.interrupt_session("1"), Ok(()));
        assert_eq!(source.close_session("1"), Ok(()));
        let session = "1".to_owned();
        let expected = [
            Action::InterruptSession {
                session: session.clone(),
            },
            Action::CloseSession { session },
        ];
        assert_eq!(*sent.borrow(), expected);
        let reason = "no".to_owned();
        let refused = Err(LinkError::Refused { reason: reason.clone() });
        let (mut source, _) = live(Ok(page(0)), refused);
        assert_eq!(source.close_session("1"), Err(Refusal::Said(reason)));
    }

    #[test]
    fn a_session_command_is_sent_and_a_refusal_on_a_finished_session_gives_finished() {
        let (mut source, sent) = live(Ok(page(0)), Ok(Done { seq: None }));
        assert_eq!(source.session_command("1", "model", "opus  fast"), Ok(()));
        let expected = Action::SessionCommand {
            session: "1".to_owned(),
            command: "model".to_owned(),
            args: vec!["opus".to_owned(), "fast".to_owned()],
        };
        assert_eq!(*sent.borrow(), [expected]);
        for (open, refusal) in [(false, Refusal::Finished), (true, Refusal::Invalid)] {
            let Page::Conversation(mut conversation) = page(0) else {
                unreachable!()
            };
            conversation.open = open;
            let reason = "no".to_owned();
            let refused = Err(LinkError::Refused { reason });
            let (mut source, _) = live(Ok(Page::Conversation(conversation)), refused);
            assert_eq!(source.session_command("1", "compact", ""), Err(refusal));
        }
    }
}
