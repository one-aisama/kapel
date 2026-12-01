//! Selects mutants only on changed lines covered by tests, at most one per line (R-056).

use std::collections::{BTreeMap, BTreeSet};

use crate::diff::FileDiff;

/// A line of a new file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineRef {
    pub path: String,
    pub line: u32,
}

/// A mutation proposed by an outside engine; the change is its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub at: LineRef,
    pub change: String,
}

/// The added lines of the new files with their text.
pub fn changed_lines(diff: &[FileDiff]) -> BTreeMap<LineRef, String> {
    let mut changed = BTreeMap::new();
    for file in diff {
        // A deleted file has no new path.
        let Some(path) = &file.new_path else {
            continue;
        };
        for added in &file.added {
            let at = LineRef {
                path: path.clone(),
                line: added.number,
            };
            changed.insert(at, added.text.clone());
        }
    }
    changed
}

/// The candidates on changed and covered lines: per line the smallest change text, sorted by line.
pub fn select(
    changed: &BTreeMap<LineRef, String>,
    covered: &BTreeSet<LineRef>,
    candidates: &[Candidate],
) -> Vec<Candidate> {
    let mut chosen: BTreeMap<&LineRef, &Candidate> = BTreeMap::new();
    for candidate in candidates {
        if !changed.contains_key(&candidate.at) || !covered.contains(&candidate.at) {
            continue;
        }
        let kept = chosen.entry(&candidate.at).or_insert(candidate);
        if candidate.change < kept.change {
            *kept = candidate;
        }
    }
    chosen.into_values().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::parse_diff;

    fn at(line: u32) -> LineRef {
        LineRef {
            path: "x".to_string(),
            line,
        }
    }

    fn candidate(line: u32, change: &str) -> Candidate {
        Candidate {
            at: at(line),
            change: change.to_string(),
        }
    }

    #[test]
    fn at_most_one_mutant_per_changed_covered_line_in_any_order() {
        let added: String = (1..=10).map(|n| format!("+line {n}\n")).collect();
        let diff = format!("--- a/x\n+++ b/x\n@@ -0,0 +1,10 @@\n{added}");
        let changed = changed_lines(&parse_diff(&diff).unwrap());
        assert_eq!(changed.len(), 10);
        assert_eq!(changed[&at(7)], "line 7");
        // Six changed lines are covered, and so are two unchanged ones.
        let covered: BTreeSet<LineRef> = [1, 2, 4, 6, 8, 10, 11, 12].map(at).into();
        let mut candidates: Vec<Candidate> = (1..=12)
            .rev()
            .flat_map(|line| ["b", "a", "c"].map(|change| candidate(line, change)))
            .collect();
        let expected = [1, 2, 4, 6, 8, 10].map(|line| candidate(line, "a"));
        assert_eq!(select(&changed, &covered, &candidates), expected);
        candidates.reverse();
        assert_eq!(select(&changed, &covered, &candidates), expected);
    }

    #[test]
    fn deleted_file_adds_no_changed_lines_next_to_a_changed_one() {
        // The deleted file comes first: the file after it must still be read.
        let diff = "diff --git a/dead b/dead\n--- a/dead\n+++ /dev/null\n\
                    @@ -1,2 +0,0 @@\n-bye\n-now\n\
                    diff --git a/x b/x\n--- a/x\n+++ b/x\n\
                    @@ -3 +3,2 @@\n-old\n+new\n+more\n\
                    @@ -9,0 +11 @@\n+last\n";
        let changed = changed_lines(&parse_diff(diff).unwrap());
        let expected = [(3, "new"), (4, "more"), (11, "last")];
        let expected = expected.map(|(line, text)| (at(line), text.to_string()));
        assert_eq!(changed, BTreeMap::from(expected));
    }
}
