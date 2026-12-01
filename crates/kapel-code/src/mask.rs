//! Blanks comments and literals of Rust source, so later scans see only code (R-054).

/// `source` with the contents of comments, string literals and char literals replaced by
/// spaces. Delimiters and newlines stay; an unterminated one is blanked to the end.
pub fn mask_rust(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = chars.clone();
    let mut at = 0;
    while at < chars.len() {
        let (from, to, next) = token(&chars, at);
        for c in &mut out[from..to] {
            if *c != '\n' {
                *c = ' ';
            }
        }
        at = next;
    }
    out.into_iter().collect()
}

/// For the token at `at`: the range to blank (may be empty) and where the next one starts.
fn token(chars: &[char], at: usize) -> (usize, usize, usize) {
    let peek = |i: usize| chars.get(i).copied();
    match (chars[at], peek(at + 1)) {
        ('/', Some('/')) => {
            let end = find(chars, at + 2, |i| chars[i] == '\n');
            (at + 2, end, end)
        }
        ('/', Some('*')) => block_comment(chars, at + 2),
        ('"', _) => quoted(chars, at + 1, '"'),
        ('\'', Some('\\')) => quoted(chars, at + 1, '\''),
        // Without the closing quote right after one char this is a lifetime or a label.
        ('\'', Some(_)) if peek(at + 2) == Some('\'') => (at + 1, at + 2, at + 3),
        (c, _) if is_word(c) => {
            // A whole word at once, so that only a real prefix opens a raw string.
            let end = find(chars, at, |i| !is_word(chars[i]));
            let word: String = chars[at..end].iter().collect();
            let quote = find(chars, end, |i| chars[i] != '#');
            if matches!(word.as_str(), "r" | "br" | "cr") && peek(quote) == Some('"') {
                raw_string(chars, quote + 1, quote - end)
            } else {
                (end, end, end)
            }
        }
        _ => (at, at, at + 1),
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The first index from `from` that satisfies `stop`, or the length of the text.
fn find(chars: &[char], from: usize, stop: impl Fn(usize) -> bool) -> usize {
    (from..chars.len()).find(|&i| stop(i)).unwrap_or(chars.len())
}

/// A block comment whose content starts at `from`; block comments nest.
fn block_comment(chars: &[char], from: usize) -> (usize, usize, usize) {
    let (mut at, mut depth) = (from, 1);
    while at < chars.len() {
        match (chars[at], chars.get(at + 1)) {
            ('/', Some('*')) => (at, depth) = (at + 2, depth + 1),
            ('*', Some('/')) if depth == 1 => return (from, at, at + 2),
            ('*', Some('/')) => (at, depth) = (at + 2, depth - 1),
            _ => at += 1,
        }
    }
    (from, chars.len(), chars.len())
}

/// A literal with backslash escapes, closed by `close`.
fn quoted(chars: &[char], from: usize, close: char) -> (usize, usize, usize) {
    let mut at = from;
    while at < chars.len() && chars[at] != close {
        at += if chars[at] == '\\' { 2 } else { 1 };
    }
    let end = at.min(chars.len());
    (from, end, (end + 1).min(chars.len()))
}

/// A raw string: no escapes, closed by a quote followed by `hashes` times `#`.
fn raw_string(chars: &[char], from: usize, hashes: usize) -> (usize, usize, usize) {
    let closes = |i: usize| {
        let tail = chars.get(i + 1..i + 1 + hashes);
        chars[i] == '"' && tail.is_some_and(|tail| tail.iter().all(|&c| c == '#'))
    };
    let end = find(chars, from, closes);
    (from, end, (end + 1 + hashes).min(chars.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assert_in_a_string_and_in_a_comment_disappears() {
        let source = r#"f("a \" assert!", b"assert", c"assert"); // assert!(x)"#;
        let masked = mask_rust(source);
        assert!(!masked.contains("assert"));
        assert!(masked.starts_with("f(\""));
        assert!(masked.contains(r#"", b"      ", c"      "); //"#));
    }

    #[test]
    fn brace_char_literals_disappear() {
        let masked = mask_rust(r"['{', b'}', '\'', '\u{7b}', '\\'] {}");
        assert_eq!(masked, "[' ', b' ', '  ', '      ', '  '] {}");
    }

    #[test]
    fn escaped_quote_char_literal_does_not_open_a_string() {
        let source = r#"['\"', b'\"']; assert!(x); f("assert!(y)");"#;
        let expected = r#"['  ', b'  ']; assert!(x); f("          ");"#;
        assert_eq!(mask_rust(source), expected);
    }

    #[test]
    fn lifetimes_survive() {
        let source = "fn f<'a,'b>(x: &'a str, y: &'static str) -> &'b u8 { 'l: loop {} }";
        assert_eq!(mask_rust(source), source);
    }

    #[test]
    fn nested_block_comment() {
        assert_eq!(mask_rust("a /* { /* } */ { */ b"), "a /*             */ b");
    }

    #[test]
    fn raw_string_with_a_quote_inside() {
        let masked = mask_rust(r####"(r#"a " {"#, br##"b "# }"##, r"\", r#type) {}"####);
        let expected = r####"(r#"     "#, br##"      "##, r" ", r#type) {}"####;
        assert_eq!(masked, expected);
    }

    #[test]
    fn line_count_is_unchanged() {
        let source = "/* one\ntwo */\nlet s = \"three\\\nfour\"; // five\nr\"six\nseven\n";
        let masked = mask_rust(source);
        assert_eq!(masked.matches('\n').count(), 6);
        assert_eq!(
            masked,
            "/*    \n    */\nlet s = \"      \n    \"; //     \nr\"   \n     \n"
        );
    }
}
