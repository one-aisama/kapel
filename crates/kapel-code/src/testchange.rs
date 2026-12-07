//! The weakened tests of a change, from its touched files before and after (R-054).

use crate::codemap::SourceFile;
use crate::linesigns::add_line_signs;
use crate::signsdata::{LanguageSigns, Method, for_extension};
use crate::testsigns::add_signs;
use kapel_gate::weaken::{TestSigns, Weakening, detect_weakening};

/// Every weakening between the touched files before (`old`) and after (`new`) a change;
/// a deleted file is absent from `new`; each file is judged by the signs of its extension and a
/// file of an extension without signs is ignored. Sorted by test name then kind.
/// A deleted skeleton placeholder is left out when the change adds a new test with a check.
pub fn weakened_tests(old: &[SourceFile], new: &[SourceFile], signs: &[LanguageSigns]) -> Vec<Weakening> {
    let (before, after) = (signs_of(old, signs), signs_of(new, signs));
    let mut found = detect_weakening(&before, &after);
    // The detector compares only thresholds present on both sides.
    for (test, &from) in &before.thresholds {
        let kept = after.checks.get(test) >= before.checks.get(test);
        if kept && !after.thresholds.contains_key(test) {
            let test = test.clone();
            found.push(Weakening::LowerThreshold { test, from, to: 0 });
        }
    }
    let added = |(test, &checks): (&String, &u32)| checks > 0 && !before.checks.contains_key(test);
    if after.checks.iter().any(added) {
        found.retain(|weakening| !matches!(weakening, Weakening::Deleted(test) if placeholder(test)));
    }
    found.sort_by_cached_key(|weakening| (name(weakening).to_string(), weakening.clone()));
    found
}

/// Whether the key `path::name` has `skeleton` in the file name or the test name.
fn placeholder(key: &str) -> bool {
    key.rsplit('/').next().is_some_and(|tail| tail.contains("skeleton"))
}

fn signs_of(files: &[SourceFile], languages: &[LanguageSigns]) -> TestSigns {
    let mut signs = TestSigns::default();
    for file in files {
        let extension = std::path::Path::new(&file.path).extension().and_then(|e| e.to_str());
        let Some(language) = extension.and_then(|e| for_extension(languages, e)) else {
            continue;
        };
        match language.method {
            Method::RustAttributes => add_signs(&mut signs, &file.path, &file.text),
            Method::Lines => add_line_signs(&mut signs, &file.path, &file.text, language),
        }
    }
    signs
}

fn name(weakening: &Weakening) -> &str {
    match weakening {
        Weakening::Deleted(test) | Weakening::Skipped(test) => test,
        Weakening::FewerChecks { test, .. } | Weakening::LowerThreshold { test, .. } => test,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signsdata::{SignsError, builtin_rust, parse_signs};
    use kapel_gate::weaken::{WeakenGate, weaken_gate};

    const PYTHON: &str = "language = \"python\"\nextensions = [\"py\"]\n\
        test_start = [\"def test_\"]\nskip = [\"@skip\"]\nchecks = [\"assert \"]\n";

    fn at(path: &str, text: &str) -> [SourceFile; 1] {
        [SourceFile {
            path: path.into(),
            text: text.into(),
        }]
    }

    fn files(text: &str) -> [SourceFile; 1] {
        [SourceFile {
            path: "a.rs".into(),
            text: text.into(),
        }]
    }

    fn lower(test: &str, from: u64, to: u64) -> Weakening {
        let test = test.into();
        Weakening::LowerThreshold { test, from, to }
    }

    #[test]
    fn deleted_and_lowered_close_the_gate_until_reviewed() {
        let old = files("#[test] fn a() { assert!(x); } #[test] fn b() { assert!(n >= 90); }");
        let new = files("#[test] fn b() { assert!(n >= 80); }");
        let found = weakened_tests(&old, &new, &[builtin_rust()]);
        let deleted = Weakening::Deleted("a.rs::a".into());
        assert_eq!(found, [deleted, lower("a.rs::b", 90, 80)]);
        let names = vec!["a.rs::a".into(), "a.rs::b".into()];
        assert_eq!(weaken_gate(&found, false), WeakenGate::Closed(names));
        assert_eq!(weaken_gate(&found, true), WeakenGate::Open);
    }

    #[test]
    fn removed_bound_is_reported_in_name_order() {
        let old = files("#[test] fn a() { assert!(n > 5); } #[test] fn b() { assert!(x); }");
        let new = files("#[test] fn a() { assert!(n != 5); }");
        let deleted = Weakening::Deleted("a.rs::b".into());
        assert_eq!(
            weakened_tests(&old, &new, &[builtin_rust()]),
            [lower("a.rs::a", 5, 0), deleted]
        );
    }

    #[test]
    fn bound_lost_with_its_assert_is_reported_as_fewer_checks_only() {
        let old = files("#[test] fn a() { assert!(n > 5); assert!(x); }");
        let new = files("#[test] fn a() { assert!(x); }");
        let test = "a.rs::a".into();
        let fewer = Weakening::FewerChecks { test, from: 2, to: 1 };
        assert_eq!(weakened_tests(&old, &new, &[builtin_rust()]), [fewer]);
    }

    #[test]
    fn lines_language_gives_deleted_and_skipped_and_unknown_extension_none() -> Result<(), SignsError> {
        let signs = [parse_signs(PYTHON)?, builtin_rust()];
        let old = "def test_a():\n    assert x\n\ndef test_b():\n    assert y\n";
        let new = "@skip\ndef test_b():\n    assert y\n";
        let found = weakened_tests(&at("t.py", old), &at("t.py", new), &signs);
        let deleted = Weakening::Deleted("t.py::a".into());
        assert_eq!(found, [deleted, Weakening::Skipped("t.py::b".into())]);
        assert!(weakened_tests(&at("t.go", old), &at("t.go", new), &signs).is_empty());
        Ok(())
    }

    const PLACEHOLDER: &str = "def test_starts():\n    assert run()\n";
    const REAL: &str = "def test_adds():\n    assert add(1, 2) == 3\n";

    fn python_change(old: &[SourceFile], new: &[SourceFile]) -> Result<Vec<Weakening>, SignsError> {
        Ok(weakened_tests(old, new, &[parse_signs(PYTHON)?]))
    }

    #[test]
    fn placeholder_replaced_by_a_real_test_is_not_weakening() -> Result<(), SignsError> {
        let old = at("tests/test_skeleton.py", PLACEHOLDER);
        assert!(python_change(&old, &at("tests/test_add.py", REAL))?.is_empty());
        Ok(())
    }

    #[test]
    fn deleted_ordinary_test_is_reported_despite_a_new_test() -> Result<(), SignsError> {
        let old = at("tests/test_run.py", PLACEHOLDER);
        let found = python_change(&old, &at("tests/test_add.py", REAL))?;
        assert_eq!(found, [Weakening::Deleted("tests/test_run.py::starts".into())]);
        Ok(())
    }

    #[test]
    fn deleted_placeholder_without_a_new_checked_test_is_reported() -> Result<(), SignsError> {
        let old = at("tests/test_skeleton.py", PLACEHOLDER);
        let deleted = Weakening::Deleted("tests/test_skeleton.py::starts".into());
        let unchecked = at("tests/test_add.py", "def test_adds():\n    add(1, 2)\n");
        assert_eq!(python_change(&old, &unchecked)?, [deleted]);
        Ok(())
    }

    #[test]
    fn skipped_placeholder_is_reported() -> Result<(), SignsError> {
        let old = at("t.py", "def test_skeleton():\n    assert run()\n");
        let new = format!("@skip\ndef test_skeleton():\n    assert run()\n\n{REAL}");
        let found = python_change(&old, &at("t.py", &new))?;
        assert_eq!(found, [Weakening::Skipped("t.py::skeleton".into())]);
        Ok(())
    }

    #[test]
    fn deleted_placeholder_replaced_by_an_existing_test_is_reported() -> Result<(), SignsError> {
        let [placeholder] = at("tests/test_skeleton.py", PLACEHOLDER);
        let [real] = at("tests/test_add.py", REAL);
        let found = python_change(&[placeholder, real], &at("tests/test_add.py", REAL))?;
        let deleted = Weakening::Deleted("tests/test_skeleton.py::starts".into());
        assert_eq!(found, [deleted]);
        Ok(())
    }

    #[test]
    fn placeholder_named_by_the_test_only_is_not_weakening() -> Result<(), SignsError> {
        let old = at("tests/test_run.py", "def test_skeleton():\n    assert run()\n");
        assert!(python_change(&old, &at("tests/test_run.py", REAL))?.is_empty());
        Ok(())
    }
}
