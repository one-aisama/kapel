//! The live project card: the structure of a project and the choice of its system (R-127).

use kapel_link::{Action, Page, Part, Query};

use super::Live;
use crate::data::Refusal;
use crate::data::card::{CardSource, Section, Structure, Work, WorkState};

/// A work of the link; of the statuses of a work in the tree only "in list" is waiting.
fn work(work: kapel_link::Work) -> Work {
    let state = match work.status.as_str() {
        "in_list" => WorkState::Waiting,
        _ => WorkState::Active,
    };
    Work {
        id: work.id,
        title: work.title,
        state,
        note: None,
    }
}

fn section(part: Part) -> Section {
    Section {
        title: part.name,
        sections: part.parts.into_iter().map(section).collect(),
        works: part.works.into_iter().map(work).collect(),
    }
}

/// Day and month of a time since the Unix epoch, in UTC.
fn date(at_ms: u64) -> String {
    // Days of the 400-year cycle that starts on the first of March.
    let day = (at_ms / 86_400_000 + 719_468) % 146_097;
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let of_month = of_year - (153 * month + 2) / 5 + 1;
    format!("{of_month:02}.{:02}", (month + 2) % 12 + 1)
}

impl CardSource for Live {
    fn structure(&self, project: &str) -> Structure {
        let project = project.to_owned();
        let Some(Page::ProjectStructure(page)) = self.page(&Query::ProjectStructure { project }) else {
            return Structure::default();
        };
        let finished = page.finished.into_iter();
        Structure {
            parts: page.parts.into_iter().map(section).collect(),
            done: finished.map(|work| (date(work.at_ms), work.name)).collect(),
        }
    }

    fn systems_to_choose(&self) -> Vec<(String, String)> {
        let Some(Page::Systems(rows)) = self.page(&Query::Systems) else {
            return Vec::new();
        };
        // The link does not carry the description of a system.
        let open = rows.into_iter().filter(|row| !row.archived);
        open.map(|row| (row.name, String::new())).collect()
    }

    fn set_project_system(&mut self, project: &str, system: &str) -> Result<(), Refusal> {
        self.act(&Action::SwitchSystem {
            project: project.to_owned(),
            system: system.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, FinishedWork, LinkError, PartState, SystemRow};

    use super::super::tests::live;
    use super::*;

    #[test]
    fn the_structure_page_gives_parts_works_and_the_dated_journal() {
        let work = |status: &str| kapel_link::Work {
            id: status.to_owned(),
            title: "t".to_owned(),
            status: status.to_owned(),
        };
        let part = |name: &str, works, parts| Part {
            name: name.to_owned(),
            state: PartState::Idle,
            works,
            parts,
        };
        let sub = part("sub", vec![work("in_list"), work("running")], Vec::new());
        let finished = [("a", 0), ("b", 1_709_251_199_999), ("c", 1_796_256_000_000)];
        let finished = finished.map(|(name, at_ms)| FinishedWork {
            name: name.to_owned(),
            at_ms,
        });
        let page = Page::ProjectStructure(kapel_link::Structure {
            parts: vec![part("top", Vec::new(), vec![sub])],
            finished: finished.to_vec(),
        });
        let shown = live(Ok(page), Ok(Done { seq: None })).0.structure("p");
        let sub = &shown.parts[0].sections[0];
        assert_eq!((shown.parts[0].title.as_str(), sub.title.as_str()), ("top", "sub"));
        let states: Vec<_> = sub.works.iter().map(|w| w.state).collect();
        assert_eq!(states, [WorkState::Waiting, WorkState::Active]);
        let done = [("01.01", "a"), ("29.02", "b"), ("03.12", "c")];
        assert_eq!(shown.done, done.map(|(d, n)| (d.to_owned(), n.to_owned())));
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (failed, _) = live(Err(error.clone()), Err(error));
        assert_eq!(failed.structure("p"), Structure::default());
    }

    #[test]
    fn open_systems_are_offered_and_the_choice_is_sent() {
        let row = |name: &str, archived| SystemRow {
            name: name.to_owned(),
            archived,
            projects: Vec::new(),
            copied_from: None,
        };
        let page = Page::Systems(vec![row("a", false), row("old", true), row("b", false)]);
        let (mut source, sent) = live(Ok(page), Ok(Done { seq: None }));
        let open = ["a", "b"].map(|name| (name.to_owned(), String::new()));
        assert_eq!(source.systems_to_choose(), open);
        assert_eq!(source.set_project_system("p", "b"), Ok(()));
        let (project, system) = ("p".to_owned(), "b".to_owned());
        assert_eq!(*sent.borrow(), [Action::SwitchSystem { project, system }]);
    }

    #[test]
    fn a_failed_link_offers_no_system_and_refuses_the_choice() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Err(error.clone()), Err(error));
        assert!(source.systems_to_choose().is_empty());
        assert_eq!(source.set_project_system("p", "b"), Err(Refusal::Unavailable));
    }
}
