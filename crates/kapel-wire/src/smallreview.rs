//! Which unit may be reviewed in a batch (R-057).

use crate::diffcheck::diff_lines;
use crate::unitdiff::UnitDiffError;
use kapel_code::diff::parse_diff_bytes;
use kapel_gate::batch::{BatchRefusal, BatchUnit, check_batch};
use kapel_journal::Recorded;
use kapel_plan::PlanFile;

/// Why a unit gets no batch review.
#[derive(Debug, thiserror::Error)]
pub enum BatchUnitError {
    #[error("unit {0} is not in the plan")]
    UnknownUnit(String),
    #[error("the unit may not be reviewed in a batch: {0:?}")]
    Refused(BatchRefusal),
    #[error(transparent)]
    Read(#[from] UnitDiffError),
}

/// The common parent folder of the files.
fn module(files: &[String]) -> String {
    let parents = files
        .iter()
        .map(|f| f.rsplit_once('/').map_or("", |(parent, _)| parent));
    let common = parents
        .map(|p| p.split('/').collect::<Vec<_>>())
        .reduce(|mut common, parts| {
            let same = common.iter().zip(&parts).take_while(|(a, b)| a == b).count();
            common.truncate(same);
            common
        });
    common.unwrap_or_default().join("/")
}

/// The `unit` of the viewed plan at `commit` as the batch check sees it, refused when it is above the
/// setting small_review_lines or neither tests only nor from a review finding. `diff` reads the real
/// diff of a unit's commit; its size and touched files count, not the planned ones.
pub fn batch_unit(
    plan: &PlanFile,
    events: &[Recorded],
    project: &str,
    unit: &str,
    commit: &str,
    diff: &dyn Fn(&str, &str) -> Result<String, UnitDiffError>,
) -> Result<BatchUnit, BatchUnitError> {
    let planned = plan.units.iter().find(|u| u.id == unit);
    let planned = planned.ok_or_else(|| BatchUnitError::UnknownUnit(unit.to_string()))?;
    let text = diff(unit, commit)?;
    let files = parse_diff_bytes(text.as_bytes()).map_err(UnitDiffError::Diff)?;
    let touched: Vec<String> = files
        .into_iter()
        .flat_map(|f| [f.old_path, f.new_path])
        .flatten()
        .collect();
    let under_tests = |f: &String| f.rsplit('/').skip(1).any(|folder| folder == "tests");
    let from_finding = events
        .iter()
        .map(Recorded::event)
        .any(|e| e.kind == "edit_unit_added" && e.project == project && e.unit.as_deref() == Some(unit));
    let offered = BatchUnit {
        id: unit.to_string(),
        module: module(&planned.files),
        lines: diff_lines(&text),
        tests_only: !touched.is_empty() && touched.iter().all(under_tests),
        from_finding,
    };
    check_batch(std::slice::from_ref(&offered), plan.settings.small_review_lines).map_err(BatchUnitError::Refused)?;
    Ok(offered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// The answer for unit A, planned in two folders of `m`, whose commit adds `lines` code lines to `path`.
    fn ask(core: &Core, path: &str, lines: usize) -> Result<BatchUnit, String> {
        let text =
            "wave = 1\n[[unit]]\nid='A'\nitem='P'\ntitle='t'\nfiles=['m/tests/a.rs','m/src/b.rs']\nsize=9\nwhat='w'\n";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let diff = |_: &str, _: &str| {
            let added = "+fn f() {}\n".repeat(lines);
            Ok(format!("--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n{added}"))
        };
        batch_unit(&plan, core.events_after(0), "p", "A", "c", &diff).map_err(|e| e.to_string())
    }

    #[test]
    fn a_tests_only_unit_up_to_the_setting_is_offered() -> R {
        let dir = TestDir::new("smallreview", "tests")?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let expected = BatchUnit {
            id: "A".into(),
            module: "m".into(),
            lines: 40,
            tests_only: true,
            from_finding: false,
        };
        assert_eq!(ask(&core, "m/tests/a.rs", 40)?, expected);
        let above = ask(&core, "m/tests/a.rs", 41);
        assert!(above.is_err_and(|why| why.contains("TooLarge { unit: \"A\", lines: 41 }")));
        Ok(())
    }

    #[test]
    fn a_unit_outside_tests_is_offered_only_when_it_comes_from_a_finding() -> R {
        let dir = TestDir::new("smallreview", "finding")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        // A file merely named tests is not under a tests folder.
        let neither = ask(&core, "m/src/tests", 1);
        assert!(neither.is_err_and(|why| why.contains("NotSmallKind")));
        core.record(draft_in("p", "edit_unit_added", Role::Program, Some("A"), json!({})))?;
        let offered = ask(&core, "m/src/b.rs", 1)?;
        assert!(offered.from_finding && !offered.tests_only);
        Ok(())
    }
}
