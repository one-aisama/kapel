//! Recorded signs of the tests in Rust source: checks per test and skipped tests (R-054).

use crate::mask::mask_rust;
use kapel_gate::weaken::TestSigns;

/// Adds the signs of every test in `source` under the key `<path>::<fn name>`. Tests that
/// share a name in one file share the key, and their checks are summed.
pub fn add_signs(signs: &mut TestSigns, path: &str, source: &str) {
    let masked = mask_rust(source);
    let tokens = tokenize(&masked);
    let (mut test, mut ignored) = (false, false);
    let mut at = 0;
    while at < tokens.len() {
        match (tokens[at], tokens.get(at + 1).copied()) {
            ("#", Some("[")) => {
                let end = closing(&tokens, at + 1, "[", "]");
                let attr = &tokens[at + 2..end];
                test |= is_test(attr);
                ignored |= applies_ignore(attr);
                at = end;
            }
            ("fn", Some(name)) if test => {
                let open = (at..tokens.len()).find(|&i| tokens[i] == "{");
                let open = open.unwrap_or(tokens.len());
                let end = closing(&tokens, open, "{", "}");
                let key = format!("{path}::{name}");
                if ignored {
                    signs.skipped.insert(key.clone());
                }
                *signs.checks.entry(key).or_default() += count_asserts(&tokens[open..end]);
                (test, ignored) = (false, false);
                at = end;
            }
            // The item the attributes belonged to has ended without being a test.
            (";" | "{" | "}", _) => (test, ignored) = (false, false),
            _ => {}
        }
        at += 1;
    }
}

/// Words and single punctuation characters, without whitespace.
fn tokenize(text: &str) -> Vec<&str> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let len = if is_word(first) {
            rest.find(|c| !is_word(c)).unwrap_or(rest.len())
        } else {
            first.len_utf8()
        };
        let (token, tail) = rest.split_at(len);
        tokens.push(token);
        rest = tail.trim_start();
    }
    tokens
}

/// The index of the token that closes the one at `from`, or the number of tokens.
fn closing(tokens: &[&str], from: usize, open: &str, close: &str) -> usize {
    let mut depth = 0usize;
    for (i, &token) in tokens.iter().enumerate().skip(from) {
        if token == open {
            depth += 1;
        } else if token == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i;
            }
        }
    }
    tokens.len()
}

/// `test`, or a path ending in `::test`, with or without arguments.
fn is_test(attr: &[&str]) -> bool {
    let path_end = attr.iter().position(|&t| t == "(" || t == "=");
    attr[..path_end.unwrap_or(attr.len())].last() == Some(&"test")
}

/// `ignore` itself, or a `cfg_attr` that has it among the attributes after its condition.
fn applies_ignore(attr: &[&str]) -> bool {
    match attr {
        ["ignore", ..] => true,
        ["cfg_attr", "(", args @ .., ")"] => {
            let mut depth = 0i32;
            let parts = args.split(|&t| {
                depth += i32::from(t == "(") - i32::from(t == ")");
                depth == 0 && t == ","
            });
            parts.skip(1).any(applies_ignore)
        }
        _ => false,
    }
}

/// Calls of macros whose name starts with `assert` or `debug_assert`.
fn count_asserts(body: &[&str]) -> u32 {
    let calls = body.windows(3).filter(|w| {
        (w[0].starts_with("assert") || w[0].starts_with("debug_assert"))
            && w[1] == "!"
            && matches!(w[2], "(" | "[" | "{")
    });
    calls.map(|_| 1).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signs(source: &str) -> TestSigns {
        let mut signs = TestSigns::default();
        add_signs(&mut signs, "a.rs", source);
        signs
    }

    fn checks(source: &str) -> Vec<(String, u32)> {
        signs(source).checks.into_iter().collect()
    }

    #[test]
    fn counts_checks_per_test() {
        let source = r#"
            #[test]
            fn one() { if x != y { assert!(f("}")); } debug_assert_eq!(1, 1); }
            #[test]
            fn two() -> Result<(), E> { let c = '}'; assert_ne![1, 2]; println!("assert!"); Ok(()) }
            mod other {
                #[test]
                fn one() { assert!(true); }
            }
        "#;
        let expected = [("a.rs::one".into(), 3), ("a.rs::two".into(), 1)];
        assert_eq!(checks(source), expected);
    }

    #[test]
    fn ignored_before_and_after_the_test_attribute() {
        let source = r#"
            #[ignore]
            #[test]
            fn before() {}
            #[test]
            /// A doc comment.
            #[cfg_attr(any(windows, unix), ignore = "slow")]
            pub fn after() {}
            #[test]
            #[cfg_attr(ignore, allow(unused))]
            fn runs() {}
        "#;
        let skipped: Vec<String> = signs(source).skipped.into_iter().collect();
        assert_eq!(skipped, ["a.rs::after", "a.rs::before"]);
        assert_eq!(checks(source).len(), 3);
    }

    #[test]
    fn tokio_test_with_arguments() {
        let source = r#"#[tokio::test(flavor = "multi_thread")] async fn t() { assert!(a); }"#;
        assert_eq!(checks(source), [("a.rs::t".into(), 1)]);
    }

    #[test]
    fn helper_without_the_attribute_is_not_a_test() {
        let source = "#[cfg(test)] mod tests { fn helper() { assert!(a); } }";
        assert_eq!(signs(source), TestSigns::default());
    }

    #[test]
    fn commented_out_test_is_not_recorded() {
        let source = "// #[test]\n// fn a() {}\n/* #[test] fn b() {} */\nfn c() {}";
        assert_eq!(signs(source), TestSigns::default());
    }
}
