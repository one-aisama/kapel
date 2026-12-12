//! Types of the conversation page of a session in the client link (R-125, R-139).

use serde::{Deserialize, Serialize};

use crate::Ask;

/// One entry of the conversation of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConversationEntry {
    Owner { text: String },
    Model { text: String },
    Tool { name: String, line: String },
    Note { text: String },
}

/// The oldest open permission request or question of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAsk {
    pub notification: String,
    pub tool: String,
    pub line: String,
    /// Empty for a permission request.
    pub questions: Vec<Ask>,
}

/// A window of the conversation of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conversation {
    pub session: String,
    /// Oldest first.
    pub entries: Vec<ConversationEntry>,
    /// Position, from 0, of `entries[0]` in the whole conversation.
    pub first: u64,
    pub total: u64,
    /// The session takes a message now.
    pub open: bool,
    /// A turn is running.
    pub busy: bool,
    pub ask: Option<OpenAsk>,
    /// Number of the session that continues this one.
    pub continued_as: Option<String>,
}

/// What a new session of a project starts with, so that one confirmation is enough (R-004); `role`, `effort` and
/// `permissions` are their serde names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionDefaults {
    pub device: String,
    pub folder: String,
    pub role: String,
    pub model: String,
    pub effort: String,
    pub permissions: String,
}

#[cfg(test)]
mod tests {
    use super::{Conversation, ConversationEntry, OpenAsk, SessionDefaults};
    use crate::{Ask, Page};

    #[test]
    fn a_page_with_every_entry_kind_and_an_open_question_round_trips_through_one_json_line()
    -> Result<(), serde_json::Error> {
        let text = || "a\nb".to_string();
        let page = Page::Conversation(Conversation {
            session: "1".to_string(),
            entries: vec![
                ConversationEntry::Owner { text: text() },
                ConversationEntry::Model { text: text() },
                ConversationEntry::Tool {
                    name: "n".to_string(),
                    line: "l".to_string(),
                },
                ConversationEntry::Note { text: text() },
            ],
            first: 3,
            total: 7,
            open: true,
            busy: false,
            ask: Some(OpenAsk {
                notification: "i".to_string(),
                tool: "t".to_string(),
                line: "l".to_string(),
                questions: vec![Ask {
                    question: text(),
                    options: vec!["o".to_string()],
                    multi: false,
                    descriptions: Vec::new(),
                }],
            }),
            continued_as: Some("2".to_string()),
        });
        let line = serde_json::to_string(&page)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        Ok(())
    }

    #[test]
    fn the_new_session_defaults_page_round_trips_through_one_json_line() -> Result<(), serde_json::Error> {
        let text = || "a\nb".to_string();
        let page = Page::NewSessionDefaults(SessionDefaults {
            device: text(),
            folder: text(),
            role: text(),
            model: text(),
            effort: text(),
            permissions: text(),
        });
        let line = serde_json::to_string(&page)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        Ok(())
    }
}
