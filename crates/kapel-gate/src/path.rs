//! The single order of steps of a unit: attempt steps and post-merge steps (R-050).

use serde::{Deserialize, Serialize};

/// A step of one attempt at a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStep {
    Edit,
    FastChecks,
    Review,
    Gate,
    MergeQueue,
}

/// A step of a unit after the attempt passed. The release of a version is not a step of the unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostMergeStep {
    Merge,
    /// Full run on the snapshot of the main branch.
    FullRun,
}

/// The order of attempt steps, the same for all units whatever their size.
pub const ATTEMPT_PATH: [AttemptStep; 5] = [
    AttemptStep::Edit,
    AttemptStep::FastChecks,
    AttemptStep::Review,
    AttemptStep::Gate,
    AttemptStep::MergeQueue,
];

/// The order of steps after the merge.
pub const POST_MERGE_PATH: [PostMergeStep; 2] = [PostMergeStep::Merge, PostMergeStep::FullRun];

impl AttemptStep {
    pub fn label(self) -> &'static str {
        match self {
            Self::Edit => "Edit",
            Self::FastChecks => "Fast checks",
            Self::Review => "Review",
            Self::Gate => "Gate",
            Self::MergeQueue => "Merge queue",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// The following step, `None` after the merge queue.
    pub fn next(self) -> Option<Self> {
        ATTEMPT_PATH.get(self.index() + 1).copied()
    }
}

impl PostMergeStep {
    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => "Merge",
            Self::FullRun => "Full run",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_count() {
        assert_eq!(ATTEMPT_PATH.len(), 5);
        assert_eq!(POST_MERGE_PATH.len(), 2);
        for (i, s) in ATTEMPT_PATH.iter().enumerate() {
            assert_eq!(s.index(), i);
        }
        for (i, s) in POST_MERGE_PATH.iter().enumerate() {
            assert_eq!(s.index(), i);
        }
    }

    #[test]
    fn json_round_trip() -> Result<(), serde_json::Error> {
        for s in ATTEMPT_PATH {
            assert_eq!(serde_json::from_str::<AttemptStep>(&serde_json::to_string(&s)?)?, s);
        }
        for s in POST_MERGE_PATH {
            assert_eq!(serde_json::from_str::<PostMergeStep>(&serde_json::to_string(&s)?)?, s);
        }
        assert_eq!(serde_json::to_string(&AttemptStep::MergeQueue)?, "\"merge_queue\"");
        assert_eq!(serde_json::to_string(&PostMergeStep::FullRun)?, "\"full_run\"");
        Ok(())
    }

    #[test]
    fn foreign_value_is_an_error() {
        assert!(serde_json::from_str::<AttemptStep>("\"release\"").is_err());
        assert!(serde_json::from_str::<PostMergeStep>("\"edit\"").is_err());
    }

    #[test]
    fn next_walks_all_five_and_ends() {
        let mut seen = vec![AttemptStep::Edit];
        while let Some(n) = seen.last().and_then(|s| s.next()) {
            seen.push(n);
        }
        assert_eq!(seen, ATTEMPT_PATH);
        assert_eq!(AttemptStep::MergeQueue.next(), None);
    }

    #[test]
    fn labels_match_requirement_and_skip_release() {
        let a: Vec<_> = ATTEMPT_PATH.iter().map(|s| s.label()).collect();
        assert_eq!(a, ["Edit", "Fast checks", "Review", "Gate", "Merge queue"]);
        let p: Vec<_> = POST_MERGE_PATH.iter().map(|s| s.label()).collect();
        assert_eq!(p, ["Merge", "Full run"]);
        for l in a.iter().chain(p.iter()) {
            assert!(!l.to_lowercase().contains("release"));
        }
    }
}
