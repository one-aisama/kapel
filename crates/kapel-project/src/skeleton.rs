//! The skeleton check before the first unit: build, linter and tests run green (R-110).

use kapel_model::outcome::RunOutcome;
use serde::{Deserialize, Serialize};

/// A part of the project skeleton.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Build,
    Linter,
    Tests,
}

impl Part {
    /// Every part, in checking order.
    pub fn all() -> [Part; 3] {
        [Self::Build, Self::Linter, Self::Tests]
    }
}

/// The command of one part and the outcome of its run, absent while never run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartRun {
    pub command: String,
    pub outcome: Option<RunOutcome>,
}

/// The skeleton of a project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skeleton {
    pub build: Option<PartRun>,
    pub linter: Option<PartRun>,
    pub tests: Option<PartRun>,
}

/// One finding about a skeleton.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkeletonProblem {
    /// The part is absent or its command is blank.
    Missing(Part),
    /// The part was never run, or its run gave no result.
    NoOutcome(Part),
    Red(Part),
}

impl Skeleton {
    /// All findings about the skeleton, in the order of the parts.
    pub fn problems(&self) -> Vec<SkeletonProblem> {
        Part::all().into_iter().filter_map(|part| self.problem(part)).collect()
    }

    /// Whether the first unit may go: build, linter and tests all run green.
    pub fn ready(&self) -> bool {
        self.problems().is_empty()
    }

    fn problem(&self, part: Part) -> Option<SkeletonProblem> {
        let run = match part {
            Part::Build => &self.build,
            Part::Linter => &self.linter,
            Part::Tests => &self.tests,
        };
        let Some(run) = run.as_ref().filter(|run| !run.command.trim().is_empty()) else {
            return Some(SkeletonProblem::Missing(part));
        };
        match run.outcome {
            Some(RunOutcome::Green) => None,
            Some(RunOutcome::Red) => Some(SkeletonProblem::Red(part)),
            Some(RunOutcome::NoResult) | None => Some(SkeletonProblem::NoOutcome(part)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(command: &str, outcome: Option<RunOutcome>) -> Option<PartRun> {
        Some(PartRun {
            command: command.into(),
            outcome,
        })
    }

    fn green() -> Skeleton {
        let part = run("make", Some(RunOutcome::Green));
        Skeleton {
            build: part.clone(),
            linter: part.clone(),
            tests: part,
        }
    }

    /// Spoils each part of a green skeleton in turn and expects only that finding.
    fn each_part_gives(spoiled: Option<PartRun>, expected: fn(Part) -> SkeletonProblem) {
        for part in Part::all() {
            let mut skeleton = green();
            match part {
                Part::Build => skeleton.build = spoiled.clone(),
                Part::Linter => skeleton.linter = spoiled.clone(),
                Part::Tests => skeleton.tests = spoiled.clone(),
            }
            assert_eq!(skeleton.problems(), [expected(part)]);
            assert!(!skeleton.ready());
        }
    }

    #[test]
    fn all_green_is_ready() {
        assert_eq!(green().problems(), []);
        assert!(green().ready());
    }

    #[test]
    fn each_absent_or_blank_part_is_missing() {
        each_part_gives(None, SkeletonProblem::Missing);
        each_part_gives(run(" \n", Some(RunOutcome::Green)), SkeletonProblem::Missing);
        let empty = Skeleton::default().problems();
        assert_eq!(empty, Part::all().map(SkeletonProblem::Missing));
    }

    #[test]
    fn each_part_never_run_or_without_result_has_no_outcome() {
        each_part_gives(run("make", None), SkeletonProblem::NoOutcome);
        each_part_gives(run("make", Some(RunOutcome::NoResult)), SkeletonProblem::NoOutcome);
    }

    #[test]
    fn each_red_part_is_red() {
        each_part_gives(run("make", Some(RunOutcome::Red)), SkeletonProblem::Red);
    }
}
