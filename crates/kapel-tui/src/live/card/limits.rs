//! The mapping of the numeric settings of the link to the project card (R-106).

use kapel_link::{Action, LimitRow};

use super::Live;
use crate::data::Refusal;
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

/// Sends the change of a numeric setting; the core's reason is kept.
pub(super) fn set(live: &mut Live, project: &str, name: &str, value: u64, why: &str) -> Result<(), Refusal> {
    live.act_saying(&Action::SetLimit {
        project: project.to_owned(),
        name: name.to_owned(),
        value,
        why: why.to_owned(),
    })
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

    #[test]
    fn a_limit_change_is_sent_exactly_and_refusals_are_mapped() {
        let (mut source, sent) = live(Ok(Page::ProjectLimits(Vec::new())), Ok(Done { seq: None }));
        assert_eq!(source.set_limit("p", "n", 7, "y"), Ok(()));
        let (project, name, why) = ("p".to_owned(), "n".to_owned(), "y".to_owned());
        assert_eq!(
            *sent.borrow(),
            [Action::SetLimit {
                project,
                name,
                value: 7,
                why
            }]
        );
        let refused = LinkError::Refused {
            reason: "no".to_owned(),
        };
        let down = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut no, _) = live(Err(down.clone()), Err(refused));
        assert_eq!(no.set_limit("p", "n", 7, "y"), Err(Refusal::Said("no".to_owned())));
        let (mut off, _) = live(Err(down.clone()), Err(down));
        assert_eq!(off.set_limit("p", "n", 7, "y"), Err(Refusal::Unavailable));
    }
}
