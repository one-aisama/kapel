//! Pure ordering of waiting runs by kind, project share and aging (R-066).

use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};

use crate::list::Run;
use crate::run::{ProjectId, RunId, RunKind};

/// The ordering rule, passed as an argument so a change applies at once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderRule {
    /// Project share; a project that is missing has weight 1.
    pub weights: BTreeMap<ProjectId, u32>,
    /// A run waiting longer than this many seconds is raised.
    pub aging_threshold_secs: u64,
}

/// Order waiting runs: raised (aged) first, then by kind, projects by weighted turns.
pub fn order(runs: &[Run], now: u64, rule: &OrderRule) -> Vec<RunId> {
    let wait = |r: &Run| now.saturating_sub(r.enqueued_at);
    let (mut raised, rest): (Vec<&Run>, Vec<&Run>) = runs.iter().partition(|r| wait(r) > rule.aging_threshold_secs);
    raised.sort_by_key(|r| (Reverse(wait(r)), r.id));
    let mut out: Vec<RunId> = raised.iter().map(|r| r.id).collect();
    for kind in [RunKind::HoldsOtherWork, RunKind::Short, RunKind::Long] {
        let mut queues: BTreeMap<&ProjectId, VecDeque<&Run>> = BTreeMap::new();
        for r in rest.iter().filter(|r| r.kind == kind) {
            queues.entry(&r.project).or_default().push_back(r);
        }
        let mut taken: BTreeMap<&ProjectId, u64> = BTreeMap::new();
        loop {
            // The next turn goes to the project whose (taken + 1) / weight is smallest.
            let mut best: Option<(&ProjectId, u64, u64)> = None;
            for (&p, _) in queues.iter().filter(|(_, q)| !q.is_empty()) {
                let w = u64::from(rule.weights.get(p).copied().unwrap_or(1).max(1));
                let t = taken.get(p).copied().unwrap_or(0) + 1;
                if best.is_none_or(|(_, bt, bw)| t * bw < bt * w) {
                    best = Some((p, t, w));
                }
            }
            let Some((p, _, _)) = best else { break };
            if let Some(r) = queues.get_mut(p).and_then(VecDeque::pop_front) {
                out.push(r.id);
            }
            *taken.entry(p).or_default() += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::Requirements;

    fn run(id: u64, project: &str, kind: RunKind, at: u64) -> Run {
        let project = ProjectId(project.to_owned());
        Run {
            id: RunId(id),
            project,
            kind,
            requirements: Requirements::default(),
            enqueued_at: at,
        }
    }

    fn ids(v: Vec<RunId>) -> Vec<u64> {
        v.into_iter().map(|r| r.0).collect()
    }

    fn rule(a: u32, b: u32) -> OrderRule {
        let w = [("A", a), ("B", b)];
        let weights = w.iter().map(|(p, n)| (ProjectId((*p).to_owned()), *n)).collect();
        OrderRule {
            weights,
            aging_threshold_secs: 1000,
        }
    }

    #[test]
    fn short_runs_go_before_long_and_projects_alternate() {
        let runs = [
            run(1, "A", RunKind::Long, 0),
            run(2, "A", RunKind::Short, 0),
            run(3, "B", RunKind::Short, 0),
            run(4, "A", RunKind::Short, 0),
        ];
        assert_eq!(ids(order(&runs, 1, &rule(1, 1))), [2, 3, 4, 1]);
    }

    #[test]
    fn an_empty_project_gives_its_share_away() {
        let runs: Vec<Run> = (1..=3).map(|i| run(i, "A", RunKind::Short, 0)).collect();
        assert_eq!(ids(order(&runs, 1, &rule(1, 5))), [1, 2, 3]);
    }

    #[test]
    fn weights_two_to_one_give_a_a_b_pattern() {
        let mut runs: Vec<Run> = (1..=4).map(|i| run(i, "A", RunKind::Short, 0)).collect();
        runs.extend((5..=6).map(|i| run(i, "B", RunKind::Short, 0)));
        assert_eq!(ids(order(&runs, 1, &rule(2, 1))), [1, 2, 5, 3, 4, 6]);
    }

    #[test]
    fn an_aged_long_run_jumps_ahead_and_the_rule_is_live() {
        let runs = [run(1, "A", RunKind::Long, 0), run(2, "A", RunKind::Short, 990)];
        assert_eq!(ids(order(&runs, 1001, &rule(1, 1))), [1, 2]);
        let strict = OrderRule {
            aging_threshold_secs: 5000,
            ..rule(1, 1)
        };
        assert_eq!(ids(order(&runs, 1001, &strict)), [2, 1]);
    }
}
