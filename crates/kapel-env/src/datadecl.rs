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
    BlankLanguage,
    BlankMarker,
    NoExtension,
    BadExtension(String),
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
            Self::BlankLanguage => write!(f, "the language name is blank"),
            Self::BlankMarker => write!(f, "the test marker is blank"),
            Self::NoExtension => write!(f, "no file extension is listed"),
            Self::BadExtension(e) => write!(f, "the extension \"{e}\" must be written without a dot"),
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

/// A wording list: vague words and words that say how, for one language and stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordingSpec {
    pub language: String,
    pub stack: Option<String>,
    pub vague: Vec<String>,
    pub how: Vec<String>,
}

/// The mark that tells a test of one language, with its file extensions (no dot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestMarkSpec {
    pub language: String,
    pub extensions: Vec<String>,
    pub marker: String,
}

#[derive(Deserialize)]
struct Data {
    kind: Option<String>,
    #[serde(default)]
    topic: Vec<TopicSpec>,
    #[serde(default)]
    language: String,
    stack: Option<String>,
    #[serde(default)]
    vague: Vec<String>,
    #[serde(default)]
    how: Vec<String>,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    marker: String,
}

fn read(text: &str) -> Result<Data, DataError> {
    toml::from_str(text).map_err(|e| DataError::Syntax(e.to_string()))
}

fn read_kind(text: &str, asked: &str) -> Result<Data, DataError> {
    let data = read(text)?;
    let found = data.kind.clone().ok_or(DataError::NoKind)?;
    if found != asked {
        return Err(DataError::WrongKind {
            asked: asked.to_string(),
            found,
        });
    }
    Ok(data)
}

/// The value of the key kind.
pub fn data_kind(text: &str) -> Result<String, DataError> {
    read(text)?.kind.ok_or(DataError::NoKind)
}

/// The topics of a Data element of kind topics.
pub fn parse_topics(text: &str) -> Result<Vec<TopicSpec>, DataError> {
    let data = read_kind(text, "topics")?;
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

/// The wording lists of a Data element of kind wording.
pub fn parse_wording(text: &str) -> Result<WordingSpec, DataError> {
    let data = read_kind(text, "wording")?;
    let language = data.language.trim().to_lowercase();
    if language.is_empty() {
        return Err(DataError::BlankLanguage);
    }
    let stack = data.stack.map(|s| s.trim().to_lowercase());
    Ok(WordingSpec {
        language,
        stack,
        vague: data.vague,
        how: data.how,
    })
}

/// The test mark and file extensions of a Data element of kind test_mark.
pub fn parse_test_mark(text: &str) -> Result<TestMarkSpec, DataError> {
    let data = read_kind(text, "test_mark")?;
    let language = data.language.trim().to_lowercase();
    if language.is_empty() {
        return Err(DataError::BlankLanguage);
    }
    if data.marker.trim().is_empty() {
        return Err(DataError::BlankMarker);
    }
    if data.extensions.is_empty() {
        return Err(DataError::NoExtension);
    }
    for ext in &data.extensions {
        if ext.trim().is_empty() || ext.starts_with('.') {
            return Err(DataError::BadExtension(ext.clone()));
        }
    }
    Ok(TestMarkSpec {
        language,
        extensions: data.extensions,
        marker: data.marker,
    })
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

    #[test]
    fn wording_lowercases_names() {
        let text =
            "kind = \"wording\"\nlanguage = \"English\"\nstack = \"Rust\"\nvague = [\"fast\"]\nhow = [\"serde\"]\n";
        let spec = parse_wording(text).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(spec.language, "english");
        assert_eq!(spec.stack, Some("rust".to_string()));
        assert_eq!(spec.vague, vec!["fast".to_string()]);
        assert_eq!(spec.how, vec!["serde".to_string()]);
        let plain = parse_wording("kind = \"wording\"\nlanguage = \"ru\"\n");
        assert_eq!(plain.map(|w| w.stack), Ok(None));
        let wrong = parse_wording("kind = \"topics\"\nlanguage = \"ru\"\n");
        assert!(matches!(wrong, Err(DataError::WrongKind { .. })));
        let blank = parse_wording("kind = \"wording\"\nlanguage = \" \"\n");
        assert_eq!(blank, Err(DataError::BlankLanguage));
    }

    #[test]
    fn test_mark_good_and_refused() {
        let head = "kind = \"test_mark\"\nlanguage = \"Rust\"\n";
        let good = format!("{head}extensions = [\"rs\"]\nmarker = \"#[test]\"\n");
        let spec = parse_test_mark(&good).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(spec.language, "rust");
        assert_eq!(spec.extensions, vec!["rs".to_string()]);
        assert_eq!(spec.marker, "#[test]");
        let blank = format!("{head}extensions = [\"rs\"]\nmarker = \"  \"\n");
        assert_eq!(parse_test_mark(&blank), Err(DataError::BlankMarker));
        let none = format!("{head}extensions = []\nmarker = \"x\"\n");
        assert_eq!(parse_test_mark(&none), Err(DataError::NoExtension));
        let dot = format!("{head}extensions = [\".rs\"]\nmarker = \"x\"\n");
        assert_eq!(parse_test_mark(&dot), Err(DataError::BadExtension(".rs".into())));
        let wrong = parse_test_mark("kind = \"wording\"");
        assert!(matches!(wrong, Err(DataError::WrongKind { .. })));
    }
}
