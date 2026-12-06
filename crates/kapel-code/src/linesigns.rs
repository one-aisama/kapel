//! Recorded signs of the tests of a language without attribute syntax, found by line patterns (R-146).

use crate::signsdata::LanguageSigns;
use kapel_gate::weaken::TestSigns;

/// Adds the signs of every test in `source` under the key `<path>::<name>`. A test starts at a
/// line that starts with a `test_start` pattern and runs to the next such line; tests with the
/// same key share it, and their checks are summed.
pub fn add_line_signs(signs: &mut TestSigns, path: &str, source: &str, language: &LanguageSigns) {
    let lines: Vec<&str> = source.lines().collect();
    let starts: Vec<(usize, String)> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| Some((at, test_name(line.trim(), &language.test_start)?)))
        .collect();
    let count =
        |text: &str, patterns: &[String]| -> usize { patterns.iter().map(|p| text.matches(p.as_str()).count()).sum() };
    // First line of the block attached to a test start: contiguous non-blank lines directly above it, at most two.
    let attached = |at: usize, floor: usize| -> usize {
        (at.saturating_sub(2).max(floor)..at)
            .rev()
            .take_while(|&l| !lines[l].trim().is_empty())
            .last()
            .unwrap_or(at)
    };
    for (i, (at, name)) in starts.iter().enumerate() {
        let floor = if i == 0 { 0 } else { starts[i - 1].0 + 1 };
        let before = lines[attached(*at, floor)..*at].join("\n");
        let next = starts.get(i + 1).map(|next| next.0);
        let end = next.unwrap_or(lines.len());
        let body = lines[*at..end].join("\n");
        let own = lines[*at..next.map_or(end, |n| attached(n, at + 1))].join("\n");
        let key = format!("{path}::{name}");
        let checks = u32::try_from(count(&body, &language.checks)).unwrap_or(u32::MAX);
        let sum = signs.checks.entry(key.clone()).or_default();
        *sum = sum.saturating_add(checks);
        if count(&own, &language.skip) + count(&before, &language.skip) > 0 {
            signs.skipped.insert(key);
        }
    }
}

/// The name a test line gives, or `None` when the line starts no test.
fn test_name(line: &str, patterns: &[String]) -> Option<String> {
    let rest = patterns.iter().find_map(|p| line.strip_prefix(p.as_str()))?;
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '"' | '\'' | '`' | ' ' | '-')))
        .unwrap_or(rest.len());
    Some(
        rest[..end]
            .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ' '))
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signsdata::Method;

    fn language(starts: &[&str], skip: &[&str], checks: &[&str]) -> LanguageSigns {
        let owned = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        LanguageSigns {
            language: "x".into(),
            extensions: vec!["x".into()],
            method: Method::Lines,
            test_start: owned(starts),
            skip: owned(skip),
            checks: owned(checks),
            type_widening: Vec::new(),
        }
    }

    fn python() -> LanguageSigns {
        language(&["def test_"], &["@pytest.mark.skip", "pytest.skip("], &["assert "])
    }

    fn typescript() -> LanguageSigns {
        language(&["it(", "test("], &[".skip", "xit("], &["expect("])
    }

    #[test]
    fn counts_checks_of_a_python_test() {
        let mut signs = TestSigns::default();
        let src = "def test_add():\n    assert add(1, 2) == 3\n    assert add(0, 0) == 0\n";
        add_line_signs(&mut signs, "t.py", src, &python());
        assert_eq!(signs.checks["t.py::add"], 2);
        assert!(signs.skipped.is_empty());
    }

    #[test]
    fn skip_on_the_line_before_and_inside() {
        let mut signs = TestSigns::default();
        let src = "@pytest.mark.skip\ndef test_a():\n    assert 1\n\ndef test_b():\n    @pytest.mark.skip\n    assert 1\n\ndef test_c():\n    assert 1\n";
        add_line_signs(&mut signs, "t.py", src, &python());
        let skipped: Vec<_> = signs.skipped.iter().cloned().collect();
        assert_eq!(skipped, ["t.py::a", "t.py::b"]);
    }

    #[test]
    fn decorator_skip_belongs_only_to_the_next_test() {
        let mut signs = TestSigns::default();
        let src = "def test_a():\n    assert 1\n\n@pytest.mark.skip\ndef test_b():\n    assert 1\n";
        add_line_signs(&mut signs, "t.py", src, &python());
        let skipped: Vec<_> = signs.skipped.iter().cloned().collect();
        assert_eq!(skipped, ["t.py::b"]);
    }

    #[test]
    fn skip_on_the_last_body_line_stays_with_its_test() {
        let mut signs = TestSigns::default();
        let src = "def test_a():\n    assert 1\n    pytest.skip(\"x\")\n\ndef test_b():\n    assert 1\n";
        add_line_signs(&mut signs, "t.py", src, &python());
        let skipped: Vec<_> = signs.skipped.iter().cloned().collect();
        assert_eq!(skipped, ["t.py::a"]);
    }

    #[test]
    fn typescript_tests_have_separate_bodies() {
        let mut signs = TestSigns::default();
        let src = "it('adds up', () => {\n  expect(1).toBe(1);\n  expect(2).toBe(2);\n});\ntest(\"zero\", () => {\n  expect(0).toBe(0);\n});\n";
        add_line_signs(&mut signs, "a.ts", src, &typescript());
        assert_eq!(signs.checks["a.ts::adds up"], 2);
        assert_eq!(signs.checks["a.ts::zero"], 1);
    }

    #[test]
    fn same_key_twice_sums_checks() {
        let mut signs = TestSigns::default();
        let src = "it('a', () => { expect(1); });\nit('a', () => { expect(2); });\n";
        add_line_signs(&mut signs, "a.ts", src, &typescript());
        assert_eq!(signs.checks["a.ts::a"], 2);
    }

    #[test]
    fn no_test_lines_gives_empty_signs() {
        let mut signs = TestSigns::default();
        add_line_signs(&mut signs, "a.ts", "const x = 1;\n", &typescript());
        assert_eq!(signs, TestSigns::default());
    }
}
