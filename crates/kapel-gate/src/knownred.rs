//! Known red list: judge a failing run only by its new failures (R-112).

use std::collections::BTreeSet;

/// The sorted set of test names that were failing when the project was registered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnownRed {
    names: BTreeSet<String>,
}

impl KnownRed {
    /// Build the list from failing test names; repeats collapse.
    pub fn from_names(names: &[String]) -> KnownRed {
        KnownRed {
            names: names.iter().cloned().collect(),
        }
    }

    /// The failing names that are not on the list, sorted, without repeats.
    pub fn new_failures(&self, failing: &[String]) -> Vec<String> {
        let set: BTreeSet<&String> = failing.iter().collect();
        set.into_iter().filter(|n| !self.names.contains(*n)).cloned().collect()
    }

    /// The listed names that no longer fail.
    pub fn fixed(&self, failing: &[String]) -> Vec<String> {
        self.names.iter().filter(|n| !failing.contains(n)).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn same_five_failing_are_not_new() {
        let five = names(&["a", "b", "c", "d", "e"]);
        let known = KnownRed::from_names(&five);
        assert!(known.new_failures(&five).is_empty());
    }

    #[test]
    fn a_sixth_failure_is_new() {
        let known = KnownRed::from_names(&names(&["a", "b", "c", "d", "e"]));
        let six = names(&["f", "a", "b", "c", "d", "e", "f"]);
        assert_eq!(known.new_failures(&six), names(&["f"]));
    }

    #[test]
    fn fixed_lists_the_repaired() {
        let known = KnownRed::from_names(&names(&["a", "b", "c"]));
        assert_eq!(known.fixed(&names(&["b"])), names(&["a", "c"]));
    }
}
