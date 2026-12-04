//! The mapping of the merge section of the link to the project card (R-107).

use kapel_link::{MergeSection, QueuedUnit};

use crate::data::card::{MergeState, WaitingUnit};

fn waiting(queued: QueuedUnit) -> WaitingUnit {
    WaitingUnit {
        unit: queued.unit,
        blocked: queued.blocked,
    }
}

/// The card shows the red head and the queue; the merged units are not part of it.
pub(super) fn state(section: MergeSection) -> MergeState {
    MergeState {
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
        let page = Page::ProjectMerge(MergeSection {
            queue: vec![queued("a", None), queued("b", Some("conflict"))],
            merged: Vec::new(),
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
        };
        assert_eq!(shown, Some(expected));
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (failed, _) = live(Err(error.clone()), Err(error));
        assert_eq!(failed.merge_state("p"), None);
    }
}
