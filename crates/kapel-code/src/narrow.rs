//! Narrow code reading: the skeleton of a file and a window of its lines (R-093).

/// The words that declare an item: Rust ones, then `def`, `class`, `function` of other languages.
const ITEMS: [&str; 13] = [
    "fn",
    "struct",
    "enum",
    "trait",
    "impl",
    "mod",
    "const",
    "static",
    "type",
    "macro_rules",
    "def",
    "class",
    "function",
];

/// Words that may stand between the start of a line and the item word.
const MODIFIERS: [&str; 6] = ["pub", "async", "unsafe", "extern", "default", "export"];

/// The most lines one window returns.
const MAX_WINDOW: usize = 200;

/// The module header line and the lines that declare items, each as `number: line`.
/// The line is kept as in the file, with its indentation; doc lines are left out.
pub fn skeleton(text: &str) -> String {
    text.lines()
        .enumerate()
        .filter(|&(at, line)| (at == 0 && line.starts_with("//!")) || declares_item(line))
        .map(|(at, line)| numbered(at + 1, line))
        .collect()
}

/// Lines `start..start + count - 1` as `number: line`, cut off at the end of the file.
pub fn window(text: &str, start: usize, count: usize) -> Result<String, String> {
    let length = text.lines().count();
    if !(1..=MAX_WINDOW).contains(&count) {
        return Err(format!(
            "count {count} is not in 1..={MAX_WINDOW}; the file has {length} lines"
        ));
    }
    if !(1..=length).contains(&start) {
        return Err(format!(
            "start {start} is outside the file; the file has {length} lines"
        ));
    }
    Ok(text
        .lines()
        .enumerate()
        .skip(start - 1)
        .take(count)
        .map(|(at, line)| numbered(at + 1, line))
        .collect())
}

fn numbered(number: usize, line: &str) -> String {
    format!("{number}: {line}\n")
}

/// Whether the first word of the line, after visibility and modifiers, declares an item.
fn declares_item(line: &str) -> bool {
    let mut rest = line.trim_start();
    loop {
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let (word, tail) = rest.split_at(end);
        if ITEMS.contains(&word) {
            // `type: x` or `class.name` is a use of the word, not a declaration.
            return tail.starts_with(|c: char| c.is_whitespace() || c == '<' || c == '!');
        }
        if !MODIFIERS.contains(&word) {
            return false;
        }
        rest = after_modifier(word, tail.trim_start());
    }
}

/// The text after what belongs to a modifier: the scope of `pub(...)`, the ABI of `extern`.
fn after_modifier<'a>(word: &str, tail: &'a str) -> &'a str {
    let argument = match word {
        "pub" => tail.strip_prefix('(').and_then(|t| t.split_once(')')),
        "extern" => tail.strip_prefix('"').and_then(|t| t.split_once('"')),
        _ => None,
    };
    argument.map_or(tail, |(_, after)| after.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skeleton_lists_the_header_and_items_with_numbers_and_indentation() {
        let source = "//! Purpose.\n\
                      //! More doc.\n\
                      use std::fmt;\n\
                      /// fn in a doc line\n\
                      pub struct A {\n\
                      \x20   b: u8,\n\
                      }\n\
                      impl<T> A {\n\
                      \x20   pub(in crate::a) const fn c() {\n\
                      \x20       let d = 1;\n\
                      \x20   }\n\
                      }\n\
                      macro_rules! e {}\n";
        let expected = "1: //! Purpose.\n\
                        5: pub struct A {\n\
                        8: impl<T> A {\n\
                        9:     pub(in crate::a) const fn c() {\n\
                        13: macro_rules! e {}\n";
        assert_eq!(skeleton(source), expected);
    }

    #[test]
    fn skeleton_knows_every_item_word_and_modifier() {
        let source = "enum A {}\ntrait B {}\npub mod c;\npub(crate) static D: u8 = 0;\n\
                      type E = u8;\npub unsafe extern \"C\" fn f() {}\ndefault fn g() {}\n\
                      def h():\n    async def i():\nclass J:\nexport default function k() {}\n";
        assert_eq!(skeleton(source).lines().count(), source.lines().count());
    }

    #[test]
    fn skeleton_leaves_out_lines_that_only_resemble_items() {
        let source = "\n//! late doc\n// fn a\ntype: 1,\nfnord();\npublic fn\nlet f = fn_b();\n";
        assert_eq!(skeleton(source), "");
    }

    #[test]
    fn window_returns_numbered_lines_and_stops_at_the_end() {
        assert_eq!(window("a\n  b\nc\nd\n", 2, 2), Ok("2:   b\n3: c\n".to_string()));
        assert_eq!(window("a\nb\n", 2, 200), Ok("2: b\n".to_string()));
    }

    #[test]
    fn window_refuses_a_bad_range_and_names_the_file_length() {
        for (start, count) in [(0, 1), (4, 1), (1, 0), (1, 201)] {
            let refused = window("a\nb\nc\n", start, count);
            assert!(refused.is_err_and(|error| error.contains("the file has 3 lines")));
        }
    }
}
