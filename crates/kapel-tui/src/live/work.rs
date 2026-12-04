//! The live work area: the conversation with a session and the message sent to it (R-125).

use kapel_link::{Action, Conversation, ConversationEntry, OpenAsk, Page, Query, Reply};

use super::Live;
use crate::data::Refusal;
use crate::data::work::{Message, WorkSource};
use crate::text::{fill, t};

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

/// The open ask as a question box: its first question, or the permission request.
fn question(ask: OpenAsk) -> Message {
    let (text, options) = match ask.questions.into_iter().next() {
        Some(first) => (first.question, first.options),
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

impl Live {
    /// The end of the conversation of the session; `None` when the query fails.
    fn conversation_page(&self, id: &str) -> Option<Conversation> {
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
            .chain(page.ask.map(question))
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
        let action = match asked {
            Some(ask) => Action::Answer {
                notification: ask.notification,
                reply: Reply::Text { text },
            },
            None => Action::SendMessage {
                session: id.to_owned(),
                text,
            },
        };
        match self.act(&action) {
            Err(Refusal::Invalid) if !open => Err(Refusal::Finished),
            done => done,
        }
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Ask, Done, LinkError};

    use super::super::tests::live;
    use super::*;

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
    fn a_refused_send_gives_finished_when_the_session_is_not_open() {
        for (open, refusal) in [(false, Refusal::Finished), (true, Refusal::Invalid)] {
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
}
