//! Detection of a direct write that reached the main branch despite protection (R-077).

/// A move of the main branch that the queue made and recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueMove {
    pub from: String,
    pub to: String,
}

/// A move of the main branch as its history shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedMove {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectWrite {
    /// An observed move that no unused queue record explains.
    Foreign(ObservedMove),
    /// Main changed its head by a move that nobody reported.
    Unreported(ObservedMove),
}

/// An empty result means main moved only through the queue; each queue record explains one move.
pub fn detect(
    start: &str,
    queue_moves: &[QueueMove],
    observed: &[ObservedMove],
    current_head: &str,
) -> Vec<DirectWrite> {
    let mut unused: Vec<&QueueMove> = queue_moves.iter().collect();
    let mut head = start;
    let mut found = Vec::new();
    for step in observed {
        if step.from != head {
            found.push(unreported(head, &step.from));
        }
        match unused.iter().position(|q| q.from == step.from && q.to == step.to) {
            Some(index) => {
                unused.remove(index);
            }
            None => found.push(DirectWrite::Foreign(step.clone())),
        }
        head = &step.to;
    }
    if current_head != head {
        found.push(unreported(head, current_head));
    }
    found
}

fn unreported(from: &str, to: &str) -> DirectWrite {
    DirectWrite::Unreported(ObservedMove {
        from: from.to_string(),
        to: to.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(from: &str, to: &str) -> ObservedMove {
        ObservedMove {
            from: from.to_string(),
            to: to.to_string(),
        }
    }

    /// Runs detection from head `a` against a queue that recorded `a -> b -> c`.
    fn run(observed: &[(&str, &str)], current_head: &str) -> Vec<DirectWrite> {
        let queue = [("a", "b"), ("b", "c")].map(|(from, to)| QueueMove {
            from: from.to_string(),
            to: to.to_string(),
        });
        let observed: Vec<ObservedMove> = observed.iter().map(|(from, to)| seen(from, to)).collect();
        detect("a", &queue, &observed, current_head)
    }

    #[test]
    fn only_queue_moves_give_nothing() {
        assert_eq!(run(&[("a", "b"), ("b", "c")], "c"), []);
    }

    #[test]
    fn foreign_commit_on_top_is_reported() {
        let found = run(&[("a", "b"), ("b", "c"), ("c", "x")], "x");
        assert_eq!(found, [DirectWrite::Foreign(seen("c", "x"))]);
    }

    #[test]
    fn rewrite_to_older_head_is_reported() {
        let found = run(&[("a", "b"), ("b", "c"), ("c", "a")], "a");
        assert_eq!(found, [DirectWrite::Foreign(seen("c", "a"))]);
    }

    #[test]
    fn replayed_queue_move_is_reported() {
        let found = run(&[("a", "b"), ("b", "a"), ("a", "b")], "b");
        let want = [seen("b", "a"), seen("a", "b")].map(DirectWrite::Foreign);
        assert_eq!(found, want);
    }

    #[test]
    fn unexplained_current_head_is_reported() {
        let found = run(&[("a", "b")], "x");
        assert_eq!(found, [DirectWrite::Unreported(seen("b", "x"))]);
    }

    #[test]
    fn gap_in_the_chain_is_reported() {
        let found = run(&[("b", "c")], "c");
        assert_eq!(found, [DirectWrite::Unreported(seen("a", "b"))]);
    }

    #[test]
    fn no_moves_and_unchanged_head_give_nothing() {
        assert_eq!(run(&[], "a"), []);
    }
}
