//! The mapping of the merge section of the link to the project card (R-107).

use kapel_link::{MergeSection, MergedUnit, QueuedUnit};

use super::super::card::date;
use crate::data::card::{MergeState, MergedWork, WaitingUnit};

fn waiting(queued: QueuedUnit) -> WaitingUnit {
    WaitingUnit {
        unit: queued.unit,
        blocked: queued.blocked,
    }
}

fn merged(unit: MergedUnit) -> MergedWork {
    MergedWork {
        unit: unit.unit,
        commit: unit.commit,
        at: date(unit.at_ms),
    }
}

/// The card shows the red head, the queue and the merged units, newest first.
pub(super) fn state(section: MergeSection) -> MergeState {
    let mut done = section.merged;
    done.sort_by_key(|unit| std::cmp::Reverse(unit.at_ms));
    MergeState {
        merged: done.into_iter().map(merged).collect(),
        red_head: section.red_head,
        waiting: section.queue.into_iter().map(waiting).collect(),
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError, Page};

    use super::*;
    use crate::data::card::CardSource;
    use crate::live::tests::live;

    #[test]
    fn the_merge_page_gives_the_red_head_and_the_queue_in_order() {
        let queued = |unit: &str, blocked: Option<&str>| QueuedUnit {
            unit: unit.to_owned(),
            since_ms: 1,
            blocked: blocked.map(str::to_owned),
        };
        let done = |unit: &str, at_ms: u64, commit: Option<&str>| MergedUnit {
            unit: unit.to_owned(),
            at_ms,
            commit: commit.map(str::to_owned),
            full_run: None,
        };
        let page = Page::ProjectMerge(MergeSection {
            queue: vec![queued("a", None), queued("b", Some("conflict"))],
            merged: vec![done("U-1", 0, None), done("U-2", 86_400_000, Some("abc"))],
            red_head: Some("h".to_owned()),
        });
        let shown = live(Ok(page), Ok(Done { seq: None })).0.merge_state("p");
        let unit = |unit: &str, blocked: Option<&str>| WaitingUnit {
            unit: unit.to_owned(),
            blocked: blocked.map(str::to_owned),
        };
        let expected = MergeState {
            red_head: Some("h".to_owned()),
            waiting: vec![unit("a", None), unit("b", Some("conflict"))],
            merged: vec![
                MergedWork {
                    unit: "U-2".to_owned(),
                    commit: Some("abc".to_owned()),
                    at: date(86_400_000),
                },
                MergedWork {
                    unit: "U-1".to_owned(),
                    commit: None,
                    at: date(0),
                },
            ],
        };
        assert_eq!(shown, Some(expected));
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (failed, _) = live(Err(error.clone()), Err(error));
        assert_eq!(failed.merge_state("p"), None);
    }
}
