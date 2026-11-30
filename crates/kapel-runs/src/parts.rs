//! Splits a long suite into parts that each fit a time limit (R-071).

/// One test with its estimated duration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCost {
    pub name: String,
    pub est_secs: u64,
}

/// One part of a split suite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub tests: Vec<String>,
    pub est_secs: u64,
    /// A single test longer than the limit; it cannot be cut further here.
    pub oversized: bool,
}

/// The limit is zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZeroLimit;

/// First-fit-decreasing split; ties by name, so the result is deterministic.
/// Only splits: it takes no running state and has no cancel call.
pub fn split(tests: &[TestCost], max_part_secs: u64) -> Result<Vec<Part>, ZeroLimit> {
    if max_part_secs == 0 {
        return Err(ZeroLimit);
    }
    let mut sorted: Vec<&TestCost> = tests.iter().collect();
    sorted.sort_by(|a, b| b.est_secs.cmp(&a.est_secs).then_with(|| a.name.cmp(&b.name)));
    let mut parts: Vec<Part> = Vec::new();
    for t in sorted {
        if t.est_secs > max_part_secs {
            parts.push(Part {
                tests: vec![t.name.clone()],
                est_secs: t.est_secs,
                oversized: true,
            });
            continue;
        }
        let fit = parts
            .iter_mut()
            .find(|p| !p.oversized && t.est_secs <= max_part_secs - p.est_secs);
        match fit {
            Some(p) => {
                p.tests.push(t.name.clone());
                p.est_secs += t.est_secs;
            }
            None => parts.push(Part {
                tests: vec![t.name.clone()],
                est_secs: t.est_secs,
                oversized: false,
            }),
        }
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn costs(items: &[(&str, u64)]) -> Vec<TestCost> {
        items
            .iter()
            .map(|(n, s)| TestCost {
                name: (*n).to_owned(),
                est_secs: *s,
            })
            .collect()
    }

    #[test]
    fn a_long_suite_gives_parts_within_the_limit_with_every_test_once() {
        let tests = costs(&[("a", 40), ("b", 30), ("c", 30), ("d", 20), ("e", 10), ("f", 70)]);
        let parts = split(&tests, 100).unwrap();
        assert!(parts.iter().all(|p| p.est_secs <= 100 && !p.oversized));
        let got: Vec<_> = parts.iter().map(|p| p.tests.clone()).collect();
        assert_eq!(got, [vec!["f", "b"], vec!["a", "c", "d", "e"]]);
        let mut names: Vec<_> = parts.iter().flat_map(|p| p.tests.clone()).collect();
        names.sort();
        assert_eq!(names, ["a", "b", "c", "d", "e", "f"]);
        assert_eq!(parts.iter().map(|p| p.est_secs).sum::<u64>(), 200);
    }

    #[test]
    fn an_oversized_test_is_alone_and_flagged() {
        let parts = split(&costs(&[("big", 500), ("s", 5)]), 100).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].tests, ["big"]);
        assert!(parts[0].oversized);
        assert!(!parts[1].oversized);
        assert_eq!(parts[1].tests, ["s"]);
    }

    #[test]
    fn the_fit_check_does_not_overflow_at_the_u64_limit() {
        let parts = split(&costs(&[("a", u64::MAX), ("b", 1)]), u64::MAX).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1].tests, ["b"]);
    }

    #[test]
    fn empty_input_and_zero_limit() {
        let _: fn(&[TestCost], u64) -> Result<Vec<Part>, ZeroLimit> = split;
        assert_eq!(split(&[], 10), Ok(vec![]));
        assert_eq!(split(&costs(&[("a", 1)]), 0), Err(ZeroLimit));
    }

    #[test]
    fn splitting_twice_is_identical() {
        let tests = costs(&[("b", 10), ("a", 10), ("c", 10), ("d", 3)]);
        assert_eq!(split(&tests, 20), split(&tests, 20));
        assert_eq!(split(&tests, 20).unwrap()[0].tests, ["a", "b"]);
    }
}
