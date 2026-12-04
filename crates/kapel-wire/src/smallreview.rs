//! Which small units may be reviewed in a batch, and whether a handed-in one waits (R-057).

use crate::diffcheck::diff_lines;
use crate::unitdiff::UnitDiffError;
use kapel_code::diff::parse_diff_bytes;
use kapel_gate::batch::{BatchRefusal, BatchUnit, check_batch};
use kapel_journal::{Recorded, State, state::STATUS_KIND};
use kapel_model::{Role, UnitStatus};
use kapel_plan::PlanFile;

/// Why a unit gets no batch review.
#[derive(Debug, thiserror::Error)]
pub enum BatchUnitError {
    #[error("unit {0} is not in the plan")]
    UnknownUnit(String),
    #[error("the unit may not be reviewed in a batch: {0:?}")]
    Refused(BatchRefusal),
    #[error("unit {0} has no hand-in waiting for a reviewer")]
    NoWaitingHandIn(String),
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

/// Whether the file lies under a folder named tests.
fn under_tests(file: &str) -> bool {
    file.rsplit('/').skip(1).any(|folder| folder == "tests")
}

/// Whether the unit was added to the project from a review finding.
fn from_finding(events: &[Recorded], project: &str, unit: &str) -> bool {
    events
        .iter()
        .map(Recorded::event)
        .any(|e| e.kind == "edit_unit_added" && e.project == project && e.unit.as_deref() == Some(unit))
}

/// The `unit` of the viewed plan at `commit` as the batch check sees it, refused when it is above the
/// setting small_review_lines or neither tests only nor from a review finding. `diff` reads the real
/// diff of a unit's commit. The module comes from the planned files; the size and the tests-only mark come
/// from the touched ones.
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
    let offered = BatchUnit {
        id: unit.to_string(),
        module: module(&planned.files),
        lines: diff_lines(&text),
        tests_only: !touched.is_empty() && touched.iter().all(|f| under_tests(f)),
        from_finding: from_finding(events, project, unit),
    };
    check_batch(std::slice::from_ref(&offered), plan.settings.small_review_lines).map_err(BatchUnitError::Refused)?;
    Ok(offered)
}

/// What a handed-in small unit does about its review.
#[derive(Debug, PartialEq, Eq)]
pub enum SmallReview {
    Wait,
    Group(Vec<BatchUnit>),
}

/// The commit of the unit's hand-in that no status move follows, and whether a later reviewer session, batch
/// review or rejected batch review took it.
fn standing_hand_in<'a>(events: &'a [Recorded], project: &str, unit: &str) -> Option<(&'a str, bool)> {
    let mut found = None;
    let ours = events.iter().map(Recorded::event);
    for e in ours.filter(|e| e.project == project && e.unit.as_deref() == Some(unit)) {
        match e.kind.as_str() {
            "result_handed_in" => found = e.commit.as_deref().map(|commit| (commit, false)),
            STATUS_KIND => found = None,
            "session_created" if e.who.role == Role::Reviewer => found = found.map(|(commit, _)| (commit, true)),
            "batch_review_started" | "batch_review_rejected" => found = found.map(|(commit, _)| (commit, true)),
            _ => {}
        }
    }
    found
}

/// Whether the handed-in `unit` waits for another small unit of its module, or which units, in plan
/// order, one reviewer takes now. A running unit not yet handed in is judged by its planned size and files.
/// Another handed-in unit that is refused or whose diff cannot be read is left out of the group.
pub fn small_review(
    plan: &PlanFile,
    events: &[Recorded],
    project: &str,
    unit: &str,
    diff: &dyn Fn(&str, &str) -> Result<String, UnitDiffError>,
) -> Result<SmallReview, BatchUnitError> {
    let waiting = standing_hand_in(events, project, unit).filter(|(_, taken)| !taken);
    let (commit, _) = waiting.ok_or_else(|| BatchUnitError::NoWaitingHandIn(unit.to_string()))?;
    let own = batch_unit(plan, events, project, unit, commit, diff)?;
    let small_lines = plan.settings.small_review_lines;
    let state = State::from_events(events);
    let mut group = Vec::new();
    for other in &plan.units {
        if other.id == unit {
            group.push(own.clone());
            continue;
        }
        if module(&other.files) != own.module {
            continue;
        }
        match standing_hand_in(events, project, &other.id) {
            Some((commit, false)) => group.extend(batch_unit(plan, events, project, &other.id, commit, diff).ok()),
            Some((_, true)) => {}
            None => {
                let planned = BatchUnit {
                    id: other.id.clone(),
                    module: own.module.clone(),
                    lines: other.size,
                    tests_only: !other.files.is_empty() && other.files.iter().all(|f| under_tests(f)),
                    from_finding: from_finding(events, project, &other.id),
                };
                let running = state.status_in(project, &other.id) == Some(UnitStatus::Running);
                if running && check_batch(&[planned], small_lines).is_ok() {
                    return Ok(SmallReview::Wait);
                }
            }
        }
    }
    check_batch(&group, small_lines).map_err(BatchUnitError::Refused)?;
    Ok(SmallReview::Group(group))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_plan::{MoveProof, parse_plan};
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

    fn run(core: &mut Core, unit: &str) -> R {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(core, "p", unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        Ok(())
    }

    fn handed_in(core: &mut Core, unit: &str) -> R {
        handed_in_at(core, unit, &format!("c-{unit}"))
    }

    fn handed_in_at(core: &mut Core, unit: &str, commit: &str) -> R {
        let mut event = draft_in("p", "result_handed_in", Role::Executor, Some(unit), json!({}));
        event.commit = Some(commit.into());
        core.record(event)?;
        Ok(())
    }

    /// The answer for `unit` as `wait` or the ids of the group; every commit adds one line under tests, but
    /// the commit `large` adds 41 and the commit `gone` cannot be read.
    fn review(core: &Core, unit: &str) -> Result<String, String> {
        let mut text = String::from("wave = 1\n");
        // C is planned above the setting, D is of another module; the plan order is B, A.
        for (id, module, size) in [("B", "m", 9), ("A", "m", 9), ("C", "m", 41), ("D", "n", 9)] {
            text += &format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nwhat='w'\n");
            text += &format!("files=['{module}/tests/{id}.rs']\nsize={size}\n");
        }
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let diff = |id: &str, commit: &str| {
            let lines = match commit {
                "gone" => return Err(UnitDiffError::BadRevision(commit.into())),
                "large" => 41,
                _ => {
                    assert_eq!(commit, format!("c-{id}"));
                    1
                }
            };
            let added = "+fn f() {}\n".repeat(lines);
            Ok(format!(
                "--- /dev/null\n+++ b/m/tests/{id}.rs\n@@ -0,0 +1,{lines} @@\n{added}"
            ))
        };
        match small_review(&plan, core.events_after(0), "p", unit, &diff).map_err(|e| e.to_string())? {
            SmallReview::Wait => Ok("wait".into()),
            SmallReview::Group(units) => Ok(units.into_iter().map(|u| u.id).collect()),
        }
    }

    #[test]
    fn a_handed_in_unit_waits_for_a_running_small_one_and_then_joins_it() -> R {
        let dir = TestDir::new("smallreview", "wait")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for unit in ["A", "B", "C", "D"] {
            run(&mut core, unit)?;
        }
        handed_in(&mut core, "A")?;
        assert_eq!(review(&core, "A")?, "wait");
        handed_in(&mut core, "B")?;
        assert_eq!(review(&core, "A")?, "BA");
        Ok(())
    }

    #[test]
    fn a_hand_in_waits_until_a_status_move_or_a_reviewer_follows_it() -> R {
        let dir = TestDir::new("smallreview", "taken")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let none = |answer: Result<String, String>| answer.is_err_and(|why| why.contains("no hand-in waiting"));
        run(&mut core, "A")?;
        run(&mut core, "B")?;
        assert!(none(review(&core, "A")));
        handed_in(&mut core, "A")?;
        handed_in(&mut core, "B")?;
        core.record(draft_in("p", "session_created", Role::Reviewer, Some("B"), json!({})))?;
        assert!(none(review(&core, "B")));
        assert_eq!(review(&core, "A")?, "A");
        handed_in(&mut core, "B")?;
        core.record(draft_in(
            "p",
            "batch_review_started",
            Role::Program,
            Some("B"),
            json!({}),
        ))?;
        assert!(none(review(&core, "B")));
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let moved = record_move_in(&mut core, "p", "A", UnitStatus::AtGate, Role::Program, &proof);
        moved.map_err(|e| format!("{e:?}"))?;
        assert!(none(review(&core, "A")));
        Ok(())
    }

    #[test]
    fn another_unit_that_is_unreadable_or_above_the_setting_is_left_out() -> R {
        let dir = TestDir::new("smallreview", "left-out")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        handed_in(&mut core, "A")?;
        handed_in_at(&mut core, "B", "gone")?;
        assert_eq!(review(&core, "A")?, "A");
        assert!(review(&core, "B").is_err_and(|why| why.contains("bad revision")));
        handed_in_at(&mut core, "B", "large")?;
        assert_eq!(review(&core, "A")?, "A");
        Ok(())
    }

    #[test]
    fn a_hand_in_of_a_rejected_batch_joins_no_later_group() -> R {
        let dir = TestDir::new("smallreview", "rejected")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        handed_in(&mut core, "A")?;
        handed_in(&mut core, "B")?;
        let rejected = draft_in("p", "batch_review_rejected", Role::Program, Some("B"), json!({}));
        core.record(rejected)?;
        assert_eq!(review(&core, "A")?, "A");
        assert!(review(&core, "B").is_err_and(|why| why.contains("no hand-in waiting")));
        handed_in(&mut core, "B")?;
        assert_eq!(review(&core, "A")?, "BA");
        Ok(())
    }

    #[test]
    fn an_unknown_unit_is_an_error() -> R {
        let dir = TestDir::new("smallreview", "unknown")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        handed_in(&mut core, "Z")?;
        assert!(review(&core, "Z").is_err_and(|why| why.contains("unit Z is not in the plan")));
        Ok(())
    }
}
