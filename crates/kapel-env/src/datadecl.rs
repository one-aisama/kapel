//! Read the kind and the topic list of a Data element text (R-148).

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;

/// Why a Data element text was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataError {
    Syntax(String),
    NoKind,
    WrongKind { asked: String, found: String },
    BlankTopic,
    DuplicateTopic(String),
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(e) => write!(f, "the data text is not valid TOML: {e}"),
            Self::NoKind => write!(f, "the data text has no key kind"),
            Self::WrongKind { asked, found } => {
                write!(f, "the data kind is \"{found}\", not \"{asked}\"")
            }
            Self::BlankTopic => write!(f, "a topic has a blank name"),
            Self::DuplicateTopic(name) => write!(f, "the topic \"{name}\" is listed twice"),
        }
    }
}

impl std::error::Error for DataError {}

/// One topic with the other names that cover it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TopicSpec {
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

#[derive(Deserialize)]
struct Data {
    kind: Option<String>,
    #[serde(default)]
    topic: Vec<TopicSpec>,
}

fn read(text: &str) -> Result<Data, DataError> {
    toml::from_str(text).map_err(|e| DataError::Syntax(e.to_string()))
}

/// The value of the key kind.
pub fn data_kind(text: &str) -> Result<String, DataError> {
    read(text)?.kind.ok_or(DataError::NoKind)
}

/// The topics of a Data element of kind topics.
pub fn parse_topics(text: &str) -> Result<Vec<TopicSpec>, DataError> {
    let data = read(text)?;
    let found = data.kind.ok_or(DataError::NoKind)?;
    if found != "topics" {
        return Err(DataError::WrongKind {
            asked: "topics".to_string(),
            found,
        });
    }
    let mut seen = BTreeSet::new();
    for topic in &data.topic {
        let name = topic.name.trim().to_lowercase();
        if name.is_empty() {
            return Err(DataError::BlankTopic);
        }
        if !seen.insert(name) {
            return Err(DataError::DuplicateTopic(topic.name.clone()));
        }
    }
    Ok(data.topic)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_text_gives_topics_and_kind() {
        let text =
            "kind = \"topics\"\n[[topic]]\nname = \"Security\"\naliases = [\"safety\"]\n[[topic]]\nname = \"Speed\"\n";
        assert_eq!(data_kind(text), Ok("topics".to_string()));
        let topics = parse_topics(text).unwrap_or_default();
        assert_eq!(topics.len(), 2);
        assert_eq!(topics[0].aliases, vec!["safety".to_string()]);
        assert!(topics[1].aliases.is_empty());
    }

    #[test]
    fn refuses_missing_and_wrong_kind() {
        assert_eq!(data_kind("[[topic]]\nname = \"a\"\n"), Err(DataError::NoKind));
        assert_eq!(parse_topics("x = 1"), Err(DataError::NoKind));
        let err = parse_topics("kind = \"wording\"");
        assert_eq!(
            err,
            Err(DataError::WrongKind {
                asked: "topics".into(),
                found: "wording".into()
            })
        );
        assert!(matches!(data_kind("kind = ["), Err(DataError::Syntax(_))));
    }

    #[test]
    fn refuses_blank_and_duplicate_names() {
        let blank = "kind = \"topics\"\n[[topic]]\nname = \"  \"\n";
        assert_eq!(parse_topics(blank), Err(DataError::BlankTopic));
        let dup = "kind = \"topics\"\n[[topic]]\nname = \"Speed\"\n[[topic]]\nname = \"speed\"\n";
        let err = parse_topics(dup);
        assert_eq!(err, Err(DataError::DuplicateTopic("speed".to_string())));
        assert!(err.unwrap_err().to_string().contains("twice"));
    }
}
