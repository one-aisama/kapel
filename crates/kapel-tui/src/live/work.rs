//! The live work area: the conversation with a session (R-125).

use kapel_link::{ConversationEntry, Page, Query};

use super::Live;
use crate::data::work::{Message, WorkSource};
use crate::text::fill;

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

impl WorkSource for Live {
    fn conversation(&self, id: &str) -> Vec<Message> {
        let query = Query::Conversation {
            session: id.to_owned(),
            before: None,
            limit: 500,
        };
        let Some(Page::Conversation(page)) = self.page(&query) else {
            return Vec::new();
        };
        let count = page.first.to_string();
        let earlier = (page.first > 0).then(|| Message::Note(fill("work.earlier", &[("count", &count)])));
        let entries = page.entries.into_iter().map(message);
        earlier.into_iter().chain(entries).collect()
    }

    fn journal_fault(&self) -> Option<String> {
        match self.page(&Query::Health) {
            Some(Page::Health(health)) => health.journal_fault,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Conversation, Done};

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
}
