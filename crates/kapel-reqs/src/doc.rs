//! Parse the text of a requirements document into its requirement blocks (R-025).

/// The heading of a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heading {
    /// `### R-NNN <name>`: exactly three digits, one space and a non-empty name.
    Requirement { number: u16, name: String },
    /// Any other `### ` heading, with its text.
    Malformed(String),
}

/// One `### ` block. A field that is absent or empty is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub heading: Heading,
    pub what: Option<String>,
    pub check: Option<String>,
    pub source: Option<String>,
    pub origin: Option<String>,
    pub topics: Vec<String>,
    /// The whole block, heading line included, kept for later wording checks.
    pub text: String,
}

/// Every block of the document, in order. A block ends before the next `### ` or `## ` line.
pub fn parse(document: &str) -> Vec<Block> {
    let mut texts: Vec<String> = Vec::new();
    let mut open = false;
    for line in document.split_inclusive('\n') {
        if line.starts_with("### ") {
            texts.push(line.to_owned());
            open = true;
        } else if line.starts_with("## ") {
            open = false;
        } else if open && let Some(text) = texts.last_mut() {
            text.push_str(line);
        }
    }
    texts.into_iter().map(block).collect()
}

fn block(text: String) -> Block {
    let title = text.lines().next().unwrap_or_default();
    let field = |prefix: &str| {
        let rest = text.lines().find_map(|line| line.strip_prefix(prefix))?;
        Some(rest.trim().to_owned()).filter(|value| !value.is_empty())
    };
    Block {
        heading: heading(title.strip_prefix("### ").unwrap_or(title).trim()),
        what: field("- What:"),
        check: field("- Check:"),
        source: field("- Source:"),
        origin: field("- Origin:"),
        topics: (text.lines())
            .filter_map(|line| line.strip_prefix("- Topic:"))
            .map(|value| value.trim().to_owned())
            .collect(),
        text,
    }
}

fn heading(title: &str) -> Heading {
    let requirement = || {
        let (digits, name) = title.strip_prefix("R-")?.split_once(' ')?;
        if digits.len() != 3
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || name.chars().next().is_none_or(char::is_whitespace)
        {
            return None;
        }
        Some(Heading::Requirement {
            number: digits.parse().ok()?,
            name: name.to_owned(),
        })
    };
    requirement().unwrap_or_else(|| Heading::Malformed(title.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENT: &str = "\
# Title

## First section

### R-001 First name
- What: the first thing
- Check:   test: run it  
- Source: notes
- Origin: derived

### R-002 Second name
- What: the second thing
- Source:

### R-03 Short number
- What: kept anyway

## Next section
- Origin: not part of any block
";

    #[test]
    fn all_fields_are_read_and_trimmed() {
        let first = &parse(DOCUMENT)[0];
        assert_eq!(first.what.as_deref(), Some("the first thing"));
        assert_eq!(first.check.as_deref(), Some("test: run it"));
        assert_eq!(first.source.as_deref(), Some("notes"));
        assert_eq!(first.origin.as_deref(), Some("derived"));
        assert!(first.text.starts_with("### R-001 First name\n- What:"));
        assert!(first.text.ends_with("- Origin: derived\n\n"));
    }

    #[test]
    fn every_topic_line_of_a_block_is_read() {
        let blocks = parse("### R-001 x\n- Topic: speed \n- What: y\n- Topic: size\n");
        assert_eq!(blocks[0].topics, ["speed", "size"]);
    }

    #[test]
    fn missing_and_empty_fields_are_none() {
        let second = &parse(DOCUMENT)[1];
        assert_eq!(second.check, None);
        assert_eq!(second.source, None);
    }

    #[test]
    fn blocks_keep_their_order_and_a_malformed_one_stays() {
        let headings: Vec<Heading> = parse(DOCUMENT).into_iter().map(|b| b.heading).collect();
        let named = |number, name: &str| Heading::Requirement {
            number,
            name: name.to_owned(),
        };
        let expected = [
            named(1, "First name"),
            named(2, "Second name"),
            Heading::Malformed("R-03 Short number".to_owned()),
        ];
        assert_eq!(headings, expected);
    }

    #[test]
    fn a_repeated_prefix_or_a_second_space_is_malformed() {
        let blocks = parse("### ### R-001 x\n### R-002  y\n");
        let headings: Vec<Heading> = blocks.into_iter().map(|b| b.heading).collect();
        let expected = [
            Heading::Malformed("### R-001 x".to_owned()),
            Heading::Malformed("R-002  y".to_owned()),
        ];
        assert_eq!(headings, expected);
    }

    #[test]
    fn a_section_heading_ends_a_block() {
        let last = &parse(DOCUMENT)[2];
        assert_eq!(last.origin, None);
        assert_eq!(last.text, "### R-03 Short number\n- What: kept anyway\n\n");
    }
}
