//! The weakened tests of a change, from its touched files before and after (R-054).

use crate::codemap::SourceFile;
use crate::testsigns::add_signs;
use kapel_gate::weaken::{TestSigns, Weakening, detect_weakening};

/// Every weakening between the touched files before (`old`) and after (`new`) a change;
/// a deleted file is absent from `new`. Sorted by test name then kind.
pub fn weakened_tests(old: &[SourceFile], new: &[SourceFile]) -> Vec<Weakening> {
    let (before, after) = (signs_of(old), signs_of(new));
    let mut found = detect_weakening(&before, &after);
    // The detector compares only thresholds present on both sides.
    for (test, &from) in &before.thresholds {
        let kept = after.checks.get(test) >= before.checks.get(test);
        if kept && !after.thresholds.contains_key(test) {
            let test = test.clone();
            found.push(Weakening::LowerThreshold { test, from, to: 0 });
        }
    }
    found.sort_by_cached_key(|weakening| (name(weakening).to_string(), weakening.clone()));
    found
}

fn signs_of(files: &[SourceFile]) -> TestSigns {
    let mut signs = TestSigns::default();
    for file in files {
        add_signs(&mut signs, &file.path, &file.text);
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
    use kapel_gate::weaken::{WeakenGate, weaken_gate};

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
        let found = weakened_tests(&old, &new);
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
        assert_eq!(weakened_tests(&old, &new), [lower("a.rs::a", 5, 0), deleted]);
    }

    #[test]
    fn bound_lost_with_its_assert_is_reported_as_fewer_checks_only() {
        let old = files("#[test] fn a() { assert!(n > 5); assert!(x); }");
        let new = files("#[test] fn a() { assert!(x); }");
        let test = "a.rs::a".into();
        let fewer = Weakening::FewerChecks { test, from: 2, to: 1 };
        assert_eq!(weakened_tests(&old, &new), [fewer]);
    }
}
