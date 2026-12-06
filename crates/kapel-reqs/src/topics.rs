//! Topics the requirements must cover, and which of them a requirements file covers (R-148).

use crate::doc::{Heading, parse};

/// A topic with the other words that name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic {
    pub name: String,
    pub aliases: Vec<String>,
}

/// How a requirements file treats one topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Coverage {
    /// Numbers of the requirements that name the topic.
    Named(Vec<u32>),
    /// A line outside the blocks says the topic is not relevant, with this reason.
    NotRelevant(String),
    Missing,
}

/// The coverage of every topic, in the order of `topics`.
pub fn coverage(document: &str, topics: &[Topic]) -> Vec<(String, Coverage)> {
    let blocks = parse(document);
    let loose = loose_lines(document);
    topics
        .iter()
        .map(|topic| {
            let numbers: Vec<u32> = blocks
                .iter()
                .filter_map(|block| {
                    let Heading::Requirement { number, name } = &block.heading else {
                        return None;
                    };
                    let text = format!("{name} {}", block.what.as_deref().unwrap_or_default());
                    names(&text, topic).then_some(u32::from(*number))
                })
                .collect();
            let reason = loose.iter().find_map(|line| {
                let (name, reason) = line.strip_prefix("Not relevant:")?.split_once(':')?;
                let reason = reason.trim();
                (name.trim().eq_ignore_ascii_case(&topic.name) && !reason.is_empty()).then(|| reason.to_owned())
            });
            let result = match (numbers.is_empty(), reason) {
                (false, _) => Coverage::Named(numbers),
                (true, Some(reason)) => Coverage::NotRelevant(reason),
                (true, None) => Coverage::Missing,
            };
            (topic.name.clone(), result)
        })
        .collect()
}

/// The names of the topics that are neither named nor marked not relevant.
pub fn missing(document: &str, topics: &[Topic]) -> Vec<String> {
    coverage(document, topics)
        .into_iter()
        .filter_map(|(name, found)| (found == Coverage::Missing).then_some(name))
        .collect()
}

/// The lines that stand outside every requirement block.
fn loose_lines(document: &str) -> Vec<&str> {
    let mut open = false;
    let mut lines = Vec::new();
    for line in document.lines() {
        if line.starts_with("### ") {
            open = true;
        } else if line.starts_with("## ") {
            open = false;
        } else if !open {
            lines.push(line.trim());
        }
    }
    lines
}

fn names(text: &str, topic: &Topic) -> bool {
    let text = text.to_lowercase();
    std::iter::once(&topic.name)
        .chain(&topic.aliases)
        .any(|word| whole_word(&text, &word.to_lowercase()))
}

fn whole_word(text: &str, word: &str) -> bool {
    !word.is_empty()
        && text.match_indices(word).any(|(start, found)| {
            let before = text[..start].chars().next_back();
            let after = text[start + found.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic(name: &str, aliases: &[&str]) -> Topic {
        Topic {
            name: name.to_owned(),
            aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
        }
    }

    const BASE: &str = "## Section\n\n### R-001 Speed\n- What: the tool is quick\n";

    #[test]
    fn neither_requirement_nor_line_is_missing() {
        let topics = [topic("Security", &[])];
        assert_eq!(missing(BASE, &topics), vec!["Security".to_owned()]);
    }

    #[test]
    fn a_line_with_a_reason_is_not_relevant() {
        let document = format!("Not relevant: security: no network\n\n{BASE}");
        let found = coverage(&document, &[topic("Security", &[])]);
        assert_eq!(found[0].1, Coverage::NotRelevant("no network".to_owned()));
    }

    #[test]
    fn a_requirement_naming_the_topic_is_named() {
        let document = format!("{BASE}\n### R-002 Safety\n- What: keeps data Secure.\n");
        let found = coverage(&document, &[topic("Speed", &[]), topic("x", &["secure"])]);
        assert_eq!(found[0].1, Coverage::Named(vec![1]));
        assert_eq!(found[1].1, Coverage::Named(vec![2]));
    }

    #[test]
    fn only_a_whole_word_counts() {
        let found = coverage(BASE, &[topic("Spee", &[]), topic("quick", &[])]);
        assert_eq!(found[0].1, Coverage::Missing);
        assert_eq!(found[1].1, Coverage::Named(vec![1]));
    }

    #[test]
    fn a_blank_reason_does_not_count() {
        let document = format!("Not relevant: Security:   \n{BASE}");
        assert_eq!(missing(&document, &[topic("Security", &[])]).len(), 1);
    }
}
