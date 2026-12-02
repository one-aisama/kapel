//! Recorded signs of the tests in Rust source: checks and lower thresholds per test, skipped tests (R-054).

use crate::mask::mask_rust;
use kapel_gate::weaken::TestSigns;

/// How many nested `cfg_attr` levels are followed; the limit keeps the stack bounded.
const MAX_CFG_ATTR_DEPTH: usize = 32;

/// Adds the signs of every test in `source` under the key `<path>::<fn name>`. Tests that
/// share a name in one file share the key, and their checks and thresholds are summed.
/// A test named by a macro variable is keyed `<path>::<macro>$<variable>`.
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
                ignored |= applies_ignore(attr, MAX_CFG_ATTR_DEPTH);
                at = end;
            }
            ("fn", Some(name)) if test => {
                let open = (at..tokens.len()).find(|&i| tokens[i] == "{");
                let open = open.unwrap_or(tokens.len());
                let end = closing(&tokens, open, "{", "}");
                let key = format!("{path}::{}", test_name(&tokens, at + 1, name));
                if ignored {
                    signs.skipped.insert(key.clone());
                }
                let body = &tokens[open..end];
                if let Some(bound) = lower_bounds(body) {
                    let sum = signs.thresholds.entry(key.clone()).or_default();
                    *sum = sum.saturating_add(bound);
                }
                *signs.checks.entry(key).or_default() += assert_calls(body).map(|_| 1).sum::<u32>();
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

/// The name at `at`; for a `$` variable, the nearest preceding macro and the variable.
fn test_name(tokens: &[&str], at: usize, name: &str) -> String {
    let variable = tokens.get(at + 1).filter(|word| word.starts_with(is_word));
    let Some(variable) = variable.filter(|_| name == "$") else {
        return name.to_string();
    };
    let mut before = tokens[..at].windows(3).rev();
    let rules = before.find(|w| w[0] == "macro_rules" && w[1] == "!");
    format!("{}${variable}", rules.map_or("", |w| w[2]))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Words (a raw identifier such as `r#match` is one) and single punctuation characters,
/// without whitespace.
fn tokenize(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let raw = rest.strip_prefix("r#");
        let prefix = if raw.is_some_and(|name| name.starts_with(is_word)) {
            2
        } else {
            0
        };
        let len = if is_word(first) {
            let end = rest[prefix..].find(|c| !is_word(c));
            end.map_or(rest.len(), |end| prefix + end)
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
/// A `cfg_attr` below the last of the `levels` to follow counts if `ignore` is anywhere in it,
/// so that a hidden skip is reported rather than missed.
fn applies_ignore(attr: &[&str], levels: usize) -> bool {
    match attr {
        ["ignore", ..] => true,
        ["cfg_attr", ..] if levels == 0 => attr.contains(&"ignore"),
        ["cfg_attr", "(", args @ .., ")"] => {
            let mut depth = 0i32;
            let parts = args.split(|&t| {
                depth += i32::from(t == "(") - i32::from(t == ")");
                depth == 0 && t == ","
            });
            parts.skip(1).any(|part| applies_ignore(part, levels - 1))
        }
        _ => false,
    }
}

/// Calls of macros whose name starts with `assert` or `debug_assert`: where each one opens.
fn assert_calls(body: &[&str]) -> impl Iterator<Item = usize> {
    let calls = body.windows(3).enumerate().filter(|(_, w)| {
        (w[0].starts_with("assert") || w[0].starts_with("debug_assert"))
            && w[1] == "!"
            && matches!(w[2], "(" | "[" | "{")
    });
    calls.map(|(at, _)| at + 2)
}

/// The sum of the integers in `x >= N`, `x > N`, `N <= x` and `N < x` inside the assert
/// calls, or `None` when there is no such bound.
fn lower_bounds(body: &[&str]) -> Option<u64> {
    let mut bounds = Vec::new();
    for open in assert_calls(body) {
        let close = match body[open] {
            "(" => ")",
            "[" => "]",
            _ => "}",
        };
        let call = &body[open..closing(body, open, body[open], close)];
        let token = |i: usize| call.get(i).copied().unwrap_or_default();
        // A call starts with its delimiter, so an operator is never the first token.
        for i in 1..call.len() {
            let (before, after) = (token(i - 1), token(i + 1));
            // The neighbours rule out `=>`, `->`, `<<` and `>>`.
            let (number, outer) = match token(i) {
                ">" if !matches!(before, "=" | "-" | ">") && after != ">" => {
                    let at = i + 1 + usize::from(after == "=");
                    (token(at), token(at + 1))
                }
                "<" if before != "<" && after != "<" => {
                    let outer = token(i.saturating_sub(2));
                    // A negated number is not a lower bound, as in `x > -5`.
                    if outer == "-" {
                        continue;
                    }
                    (before, outer)
                }
                _ => continue,
            };
            // A dot next to the number makes it a part of a float or a tuple field.
            if outer != "." {
                bounds.extend(integer(number));
            }
        }
    }
    let sum = bounds.iter().fold(0, |sum: u64, &n| sum.saturating_add(n));
    (!bounds.is_empty()).then_some(sum)
}

/// The value of an integer literal, with or without underscores, a radix and a type.
fn integer(token: &str) -> Option<u64> {
    let plain = token.replace('_', "");
    let (radix, digits) = match plain.get(..2) {
        Some("0x") => (16, &plain[2..]),
        Some("0o") => (8, &plain[2..]),
        Some("0b") => (2, &plain[2..]),
        _ => (10, plain.as_str()),
    };
    let end = digits.find(|c: char| !c.is_digit(radix));
    let (value, suffix) = digits.split_at(end.unwrap_or(digits.len()));
    let typed = suffix.is_empty() || suffix.starts_with(['u', 'i']);
    u64::from_str_radix(value, radix).ok().filter(|_| typed)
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
    fn raw_test_names_are_recorded_whole() {
        let source = r#"
            #[test]
            fn r#match() { assert!(a); }
            #[test]
            fn r#type() { assert!(b); assert!(c); }
        "#;
        let expected = [("a.rs::r#match".into(), 1), ("a.rs::r#type".into(), 2)];
        assert_eq!(checks(source), expected);
    }

    #[test]
    fn macro_tests_are_keyed_by_macro_and_variable() {
        let source = r#"
            #[test]
            fn $bare() {}
            macro_rules! first {
                ($name:ident) => { #[test] fn $name() { assert!(a > 2); } };
            }
            macro_rules! second {
                ($name:ident) => { #[test] #[ignore] fn $name() { assert!(b); assert!(c); } };
            }
        "#;
        let expected = [
            ("a.rs::$bare".into(), 0),
            ("a.rs::first$name".into(), 1),
            ("a.rs::second$name".into(), 2),
        ];
        assert_eq!(checks(source), expected);
        let signs = signs(source);
        let thresholds = [("a.rs::first$name".to_string(), 2)];
        assert_eq!(signs.thresholds, thresholds.into());
        assert!(signs.skipped.iter().eq(["a.rs::second$name"]));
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
    fn deeply_nested_cfg_attr_is_followed_without_overflow() {
        let nested = |levels: usize, inner: &str| {
            let open = "cfg_attr(unix, ".repeat(levels);
            let close = ")".repeat(levels);
            signs(&format!("#[test] #[{open}{inner}{close}] fn t() {{}}")).skipped
        };
        for levels in [3, 100_000] {
            assert!(nested(levels, "ignore").iter().eq(["a.rs::t"]));
            assert!(nested(levels, "allow(unused)").is_empty());
        }
    }

    #[test]
    fn cfg_attr_is_followed_to_exactly_32_levels() {
        let skipped = |levels: usize| {
            let open = "cfg_attr(unix, ".repeat(levels);
            let close = ")".repeat(levels);
            signs(&format!("#[test] #[{open}allow(ignore){close}] fn t() {{}}")).skipped
        };
        assert!(skipped(32).is_empty());
        assert!(skipped(33).iter().eq(["a.rs::t"]));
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

    #[test]
    fn sums_the_lower_bounds_inside_asserts() {
        let source = r#"
            #[test]
            fn t() { assert!(a >= 1_000 && b > 20u64); assert!(3 <= c, "d > 500"); assert![4 < e]; if f > 9 {} }
            #[test]
            fn none() {
                assert!(a < 1 && 2 >= b && c > 0.5 && 0.5 < c && t.1 < d && e << 3 > f && g >> 4 == 0);
                assert!(matches!(h, X { .. } if i == Vec::<u8>::new()));
                assert!(match j { _ => 5 } == k(|| -> 6 { 6 }));
            }
        "#;
        let expected = [("a.rs::t".to_string(), 1027)];
        assert_eq!(signs(source).thresholds, expected.into());
    }

    #[test]
    fn negated_number_is_not_a_lower_bound() {
        let negated = "#[test] fn t() { assert!(-5 < x && -3 <= y); }";
        assert!(signs(negated).thresholds.is_empty());
        let plain = "#[test] fn t() { assert!(3 < x); }";
        let expected = [("a.rs::t".to_string(), 3)];
        assert_eq!(signs(plain).thresholds, expected.into());
    }

    #[test]
    fn shifted_number_is_not_a_threshold() {
        let source = "#[test] fn t() { assert!(3 << x != y); assert!(a != 1 << b); }";
        assert!(signs(source).thresholds.is_empty());
    }
}
