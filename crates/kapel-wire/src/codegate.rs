//! The weakened-test and weakened-type checks of a unit as gate steps and journal records (R-052, R-054).

use crate::base::draft;
use crate::unitdiff::UnitChange;
use kapel_code::types::{TypeWeakening, default_signs, type_check_exit, weakened_types};
use kapel_core::core::{Core, CoreError};
use kapel_gate::steps::StepResult;
use kapel_gate::weaken::{Weakening, weaken_gate};
use kapel_model::Role;
use serde_json::json;

const TESTS_STEP: &str = "weakened tests";
const TYPES_STEP: &str = "weakened types";

/// What the two checks found in the change of a unit.
pub struct CodeFindings {
    pub tests: Vec<Weakening>,
    pub types: Vec<TypeWeakening>,
}

/// Runs both checks on the change of a unit.
pub fn find_weakenings(change: &UnitChange) -> CodeFindings {
    CodeFindings {
        tests: kapel_code::testchange::weakened_tests(&change.old, &change.new),
        types: weakened_types(&change.diff, &default_signs()),
    }
}

/// The two gate steps; the review mark opens only the tests check, never the type check.
pub fn code_steps(findings: &CodeFindings, tests_review_marked: bool) -> Vec<StepResult> {
    let tests = weaken_gate(&findings.tests, tests_review_marked).step_exit();
    let types = Some(type_check_exit(&findings.types));
    [(TESTS_STEP, tests), (TYPES_STEP, types)]
        .map(|(name, exit)| StepResult {
            name: name.to_string(),
            exit,
        })
        .into()
}

/// Appends one code_check event per step, with what its check found in the commit.
pub fn record_code_checks(
    core: &mut Core,
    unit: &str,
    commit: &str,
    findings: &CodeFindings,
    steps: &[StepResult],
) -> Result<(), CoreError> {
    for step in steps {
        let found: Vec<String> = match step.name.as_str() {
            TESTS_STEP => findings.tests.iter().map(|w| format!("{w:?}")).collect(),
            TYPES_STEP => findings
                .types
                .iter()
                .map(|t| format!("{}:{} {}", t.path, t.line, t.pattern))
                .collect(),
            _ => Vec::new(),
        };
        let data = json!({"step": step.name, "exit": step.exit, "findings": found});
        let mut event = draft("code_check", Role::Program, Some(unit), data);
        event.commit = Some(commit.to_string());
        core.record(event)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_code::codemap::SourceFile;
    use kapel_code::diff::parse_diff;
    use serde_json::Value;
    use std::error::Error;

    type Outcome = Result<(), Box<dyn Error>>;

    fn change(old: &str, new: &str, diff: &str) -> Result<UnitChange, Box<dyn Error>> {
        let files = |text: &str| {
            vec![SourceFile {
                path: "a.rs".into(),
                text: text.into(),
            }]
        };
        Ok(UnitChange {
            diff: parse_diff(diff)?,
            old: files(old),
            new: files(new),
        })
    }

    fn exits(steps: &[StepResult]) -> Vec<(&str, Option<i32>)> {
        steps.iter().map(|s| (s.name.as_str(), s.exit)).collect()
    }

    /// Records the steps of the change, reopens the journal and returns the data of the events.
    fn journal(name: &str, change: &UnitChange) -> Result<Vec<Value>, Box<dyn Error>> {
        let dir = TestDir::new("codegate", name)?;
        let path = dir.join("j.jsonl");
        let findings = find_weakenings(change);
        let steps = code_steps(&findings, false);
        record_code_checks(&mut Core::open(&path)?, "U-1", "abc", &findings, &steps)?;
        let core = Core::open(&path)?;
        let events = core.events_after(0);
        let checks = events.iter().map(|r| r.event()).filter(|e| e.kind == "code_check");
        let mut data = Vec::new();
        for event in checks {
            assert_eq!(event.who.role, Role::Program);
            assert_eq!(
                (event.unit.as_deref(), event.commit.as_deref()),
                (Some("U-1"), Some("abc"))
            );
            data.extend(event.data.clone());
        }
        Ok(data)
    }

    #[test]
    fn deleted_and_lowered_tests_are_red_and_named_until_marked() -> Outcome {
        let old = "#[test] fn a() { assert!(x); } #[test] fn b() { assert!(n >= 90); }";
        let change = change(old, "#[test] fn b() { assert!(n >= 80); }", "")?;
        let findings = find_weakenings(&change);
        let red = [(TESTS_STEP, Some(1)), (TYPES_STEP, Some(0))];
        assert_eq!(exits(&code_steps(&findings, false)), red);
        let marked = [(TESTS_STEP, Some(0)), (TYPES_STEP, Some(0))];
        assert_eq!(exits(&code_steps(&findings, true)), marked);
        let names = [
            r#"Deleted("a.rs::a")"#,
            r#"LowerThreshold { test: "a.rs::b", from: 90, to: 80 }"#,
        ];
        let tests = json!({"step": TESTS_STEP, "exit": 1, "findings": names});
        assert_eq!(journal("tests", &change)?.first(), Some(&tests));
        Ok(())
    }

    #[test]
    fn any_type_is_red_even_with_the_mark() -> Outcome {
        let diff = "--- a/a.ts\n+++ b/a.ts\n@@ -3 +7 @@\n-let x: number;\n+let x: any;\n";
        let change = change("", "", diff)?;
        let steps = code_steps(&find_weakenings(&change), true);
        assert_eq!(exits(&steps), [(TESTS_STEP, Some(0)), (TYPES_STEP, Some(1))]);
        let types = json!({"step": TYPES_STEP, "exit": 1, "findings": ["a.ts:7 : any"]});
        assert_eq!(journal("types", &change)?.get(1), Some(&types));
        Ok(())
    }

    #[test]
    fn clean_change_gives_two_green_steps_in_the_journal() -> Outcome {
        let text = "#[test] fn a() { assert!(x); }";
        let change = change(text, text, "")?;
        let steps = code_steps(&find_weakenings(&change), false);
        assert_eq!(exits(&steps), [(TESTS_STEP, Some(0)), (TYPES_STEP, Some(0))]);
        let green = [TESTS_STEP, TYPES_STEP].map(|step| json!({"step": step, "exit": 0, "findings": []}));
        assert_eq!(journal("clean", &change)?, green);
        Ok(())
    }
}
