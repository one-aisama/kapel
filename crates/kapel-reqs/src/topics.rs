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
    /// A line outside the requirement fields says the topic is not relevant, with this reason.
    NotRelevant(String),
    /// A line outside the requirement fields says nothing is known about the topic, with this note.
    Gap(String),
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
                    let what = block.what.as_deref().unwrap_or_default();
                    let text = format!("{name}\n{what}\n{}", block.topics.join("\n"));
                    names(&text, topic).then_some(u32::from(*number))
                })
                .collect();
            let reason = loose.iter().find_map(|line| {
                let (name, reason) = line.strip_prefix("Not relevant:")?.split_once(':')?;
                let reason = reason.trim();
                (name.trim().eq_ignore_ascii_case(&topic.name) && !reason.is_empty()).then(|| reason.to_owned())
            });
            let gap = loose.iter().find_map(|line| {
                let rest = line.strip_prefix("Gap:")?;
                let (name, note) = rest.split_once(':').unwrap_or((rest, ""));
                name.trim()
                    .eq_ignore_ascii_case(&topic.name)
                    .then(|| note.trim().to_owned())
            });
            let result = match (numbers.is_empty(), reason, gap) {
                (false, _, _) => Coverage::Named(numbers),
                (true, Some(reason), _) => Coverage::NotRelevant(reason),
                (true, None, Some(note)) => Coverage::Gap(note),
                (true, None, None) => Coverage::Missing,
            };
            (topic.name.clone(), result)
        })
        .collect()
}

/// The names of the topics that are neither named nor marked not relevant.
/// A gap counts as missing here.
pub fn missing(document: &str, topics: &[Topic]) -> Vec<String> {
    coverage(document, topics)
        .into_iter()
        .filter_map(|(name, found)| matches!(found, Coverage::Missing | Coverage::Gap(_)).then_some(name))
        .collect()
}

/// Like `missing`, but a topic marked as a gap is left out.
pub fn missing_without_gaps(document: &str, topics: &[Topic]) -> Vec<String> {
    coverage(document, topics)
        .into_iter()
        .filter_map(|(name, found)| (found == Coverage::Missing).then_some(name))
        .collect()
}

/// The topics marked as a gap, each with its note.
pub fn gaps(document: &str, topics: &[Topic]) -> Vec<(String, String)> {
    coverage(document, topics)
        .into_iter()
        .filter_map(|(name, found)| match found {
            Coverage::Gap(note) => Some((name, note)),
            _ => None,
        })
        .collect()
}

/// The lines that stand outside every requirement block, and every `Not relevant:`
/// or `Gap:` line that starts at column 0, wherever it stands.
fn loose_lines(document: &str) -> Vec<&str> {
    let mut open = false;
    let mut lines = Vec::new();
    for line in document.lines() {
        if line.starts_with("### ") {
            open = true;
        } else if line.starts_with("## ") {
            open = false;
        } else if !open || line.starts_with("Not relevant:") || line.starts_with("Gap:") {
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
    fn a_topic_in_the_title_brackets_or_in_a_topic_line_is_named() {
        let topics = [topic("functional suitability", &[])];
        for block in [
            "### R-001 Add [functional suitability]\n- What: a task is added\n",
            "### R-001 Add\n- What: a task is added\n- Topic: Functional suitability\n",
        ] {
            assert_eq!(coverage(block, &topics)[0].1, Coverage::Named(vec![1]), "{block}");
        }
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

    #[test]
    fn a_gap_line_is_missing_only_for_the_strict_check() {
        let document = format!("Gap: security: ask the owner\nGap: Privacy\n\n{BASE}");
        let topics = [topic("Security", &[]), topic("Privacy", &[])];
        assert_eq!(missing(&document, &topics), vec!["Security", "Privacy"]);
        assert!(missing_without_gaps(&document, &topics).is_empty());
        assert_eq!(
            gaps(&document, &topics),
            vec![
                ("Security".to_owned(), "ask the owner".to_owned()),
                ("Privacy".to_owned(), String::new()),
            ]
        );
    }

    #[test]
    fn a_requirement_and_a_not_relevant_line_win_over_a_gap() {
        let document = format!("Gap: Speed\nGap: Security\nNot relevant: Security: no network\n\n{BASE}");
        let found = coverage(&document, &[topic("Speed", &[]), topic("Security", &[])]);
        assert_eq!(found[0].1, Coverage::Named(vec![1]));
        assert_eq!(found[1].1, Coverage::NotRelevant("no network".to_owned()));
    }

    #[test]
    fn a_line_at_column_zero_counts_after_or_between_blocks() {
        let document = format!(
            "{BASE}\nGap: Privacy: ask\n\n### R-002 Size\n- What: small\n\nNot relevant: Security: no network\n"
        );
        let found = coverage(&document, &[topic("Security", &[]), topic("Privacy", &[])]);
        assert_eq!(found[0].1, Coverage::NotRelevant("no network".to_owned()));
        assert_eq!(found[1].1, Coverage::Gap("ask".to_owned()));
    }

    #[test]
    fn a_field_or_an_indented_line_in_a_block_does_not_count() {
        let document = format!("{BASE}- Not relevant: Security: no network\n  Gap: Security\n");
        let found = coverage(&document, &[topic("Security", &[])]);
        assert_eq!(found[0].1, Coverage::Missing);
    }
}
