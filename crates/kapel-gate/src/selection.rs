//! Fast-check test set: a wider set when the selection is empty, failed or uncertain (R-053).

/// How the test selection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    Chosen(Vec<String>),
    Empty,
    Failed,
    Uncertain,
}

/// The tests the fast checks run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestSet {
    Selected(Vec<String>),
    Wider,
}

/// Only a non-empty chosen list narrows the tests; every other state widens them.
pub fn fast_test_set(sel: &Selection) -> TestSet {
    match sel {
        Selection::Chosen(tests) if !tests.is_empty() => TestSet::Selected(tests.clone()),
        _ => TestSet::Wider,
    }
}

/// Steps of the fast checks, in order.
pub fn fast_steps() -> [&'static str; 5] {
    ["build", "types", "unit_check", "selected_tests", "code_reference"]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::Gate;
    use kapel_model::RunOutcome;

    #[test]
    fn chosen_list_stays_as_given() {
        let tests = vec!["b".to_string(), "a".to_string()];
        assert_eq!(
            fast_test_set(&Selection::Chosen(tests.clone())),
            TestSet::Selected(tests)
        );
    }

    #[test]
    fn empty_chosen_list_is_wider() {
        assert_eq!(fast_test_set(&Selection::Chosen(vec![])), TestSet::Wider);
    }

    #[test]
    fn empty_failed_uncertain_are_wider() {
        for sel in [Selection::Empty, Selection::Failed, Selection::Uncertain] {
            assert_eq!(fast_test_set(&sel), TestSet::Wider);
        }
    }

    #[test]
    fn red_unit_check_fails_the_gate() {
        let mut gate = Gate::planned(fast_steps());
        for step in gate.steps.iter_mut() {
            step.exit = Some(if step.name == "unit_check" { 1 } else { 0 });
        }
        assert_eq!(gate.outcome(), RunOutcome::Red);
        assert_eq!(gate.failed_steps(), vec!["unit_check"]);
    }
}
