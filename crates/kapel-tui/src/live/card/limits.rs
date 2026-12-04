//! The mapping of the numeric settings of the link to the project card (R-106).

use kapel_link::LimitRow;

use crate::data::card::{Limit, LimitChange};

fn change(change: kapel_link::LimitChange) -> LimitChange {
    LimitChange {
        was: change.was,
        became: change.became,
        who: change.who,
        why: change.why,
    }
}

/// The card does not show the time of a change.
pub(super) fn limit(row: LimitRow) -> Limit {
    Limit {
        name: row.name,
        value: row.value,
        history: row.history.into_iter().map(change).collect(),
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError, Page};

    use super::*;
    use crate::data::card::CardSource;
    use crate::live::tests::live;

    #[test]
    fn the_limits_page_gives_each_setting_with_its_changes_in_order() {
        let sent = |was, became| kapel_link::LimitChange {
            was,
            became,
            who: "w".to_owned(),
            why: "y".to_owned(),
            at_ms: 1,
        };
        let page = Page::ProjectLimits(vec![LimitRow {
            name: "n".to_owned(),
            value: 3,
            history: vec![sent(1, 2), sent(2, 3)],
        }]);
        let shown = live(Ok(page), Ok(Done { seq: None })).0.limits("p");
        let kept = |was, became| LimitChange {
            was,
            became,
            who: "w".to_owned(),
            why: "y".to_owned(),
        };
        let expected = Limit {
            name: "n".to_owned(),
            value: 3,
            history: vec![kept(1, 2), kept(2, 3)],
        };
        assert_eq!(shown, [expected]);
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (failed, _) = live(Err(error.clone()), Err(error));
        assert!(failed.limits("p").is_empty());
    }
}
