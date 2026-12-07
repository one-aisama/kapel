//! The choice of the connections of a project and its primary one on the link (R-140).

use kapel_link::Action;

use super::Live;
use crate::data::Refusal;
use crate::data::card::CardSource;

const MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];
const EFFORTS: [&str; 4] = ["low", "medium", "high", "max"];

/// The value after `current` in `all`; an empty or unknown current gives the first.
fn next(all: &[&str], current: &str) -> String {
    let at = all.iter().position(|one| *one == current);
    let index = at.map_or(0, |at| (at + 1) % all.len());
    all.get(index).copied().unwrap_or_default().to_owned()
}

/// Sends the next model (or effort) of the connection of the project, the other value kept.
pub(super) fn cycle(live: &mut Live, project: &str, link: &str, model: bool) -> Result<(), Refusal> {
    let info = live.card_info(project).ok_or(Refusal::Unavailable)?;
    let found = info.links.into_iter().find(|one| one.id == link);
    let found = found.ok_or(Refusal::NotFound)?;
    let (model, effort) = if model {
        (Some(next(&MODELS, &found.model)), None)
    } else {
        (None, Some(next(&EFFORTS, &found.effort)))
    };
    live.act(&Action::SetConnectionChoice {
        connection: found.id,
        model,
        effort,
    })
}

/// Sends the owner's record that the project is networked or not.
pub(super) fn networked(live: &mut Live, project: &str, value: bool) -> Result<(), Refusal> {
    live.act(&Action::SetNetworked {
        project: project.to_owned(),
        value,
    })
}

/// The names of the added connections, the only ones a project can list.
pub(super) fn names(live: &Live) -> Vec<String> {
    live.choices()
        .map(|choices| choices.connections.into_iter().map(|row| row.name).collect())
        .unwrap_or_default()
}

/// Sends the list and the primary connection; the core's refusal is `Invalid`.
pub(super) fn set(live: &mut Live, project: &str, links: &[String], primary: &str) -> Result<(), Refusal> {
    live.act(&Action::SetProjectConnections {
        project: project.to_owned(),
        connections: links.to_vec(),
        primary: primary.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use kapel_link::{
        ConnectionRow, Done, Link, LinkError, NewProjectChoices, Page, ProjectInfo, ProjectSettings, Query,
    };

    use super::*;
    use crate::data::card::CardSource;
    use crate::live::tests::live;

    #[test]
    fn the_names_are_listed_and_the_set_is_sent_exactly_with_refusals_mapped() {
        let row = |name: &str| ConnectionRow {
            name: name.to_owned(),
            connected: true,
            projects: Vec::new(),
            open_sessions: 0,
            harness: "h".to_owned(),
            device: "d".to_owned(),
            login: "l".to_owned(),
            model: String::new(),
            effort: String::new(),
        };
        let page = Page::NewProjectChoices(NewProjectChoices {
            connections: vec![row("a"), row("b")],
            devices: Vec::new(),
            systems: Vec::new(),
        });
        let (mut source, sent) = live(Ok(page), Ok(Done { seq: None }));
        assert_eq!(source.connections_to_choose(), ["a", "b"]);
        let links = ["a".to_owned(), "b".to_owned()];
        assert_eq!(source.set_project_links("p", &links, "b"), Ok(()));
        let expected = Action::SetProjectConnections {
            project: "p".to_owned(),
            connections: links.to_vec(),
            primary: "b".to_owned(),
        };
        assert_eq!(*sent.borrow(), [expected]);
        let refused = LinkError::Refused {
            reason: "no".to_owned(),
        };
        let down = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut no, _) = live(Err(down.clone()), Err(refused));
        assert_eq!(no.set_project_links("p", &links, "b"), Err(Refusal::Invalid));
        assert!(no.connections_to_choose().is_empty());
        let (mut off, _) = live(Err(down.clone()), Err(down));
        assert_eq!(off.set_project_links("p", &links, "b"), Err(Refusal::Unavailable));
    }

    /// A stand-in link: project "p" uses the connection "c" with the given model and effort.
    struct Card {
        model: &'static str,
        effort: &'static str,
        act: Result<Done, LinkError>,
        sent: Rc<RefCell<Vec<Action>>>,
    }

    impl Link for Card {
        fn page(&mut self, q: &Query) -> Result<Page, LinkError> {
            Ok(match q {
                Query::ProjectInfo { .. } => Page::ProjectInfo(ProjectInfo {
                    folders: Vec::new(),
                    repository: None,
                    center_models: Vec::new(),
                    tokens: Vec::new(),
                    limit: None,
                    hot_spots: Vec::new(),
                }),
                _ => Page::ProjectSettings(ProjectSettings {
                    archived: false,
                    networked: false,
                    system: None,
                    types_not_checked: Vec::new(),
                    systems: Vec::new(),
                    connections: vec![ConnectionRow {
                        name: "c".to_owned(),
                        connected: true,
                        projects: vec!["p".to_owned()],
                        open_sessions: 0,
                        harness: String::new(),
                        device: String::new(),
                        login: String::new(),
                        model: self.model.to_owned(),
                        effort: self.effort.to_owned(),
                    }],
                }),
            })
        }

        fn act(&mut self, a: &Action) -> Result<Done, LinkError> {
            self.sent.borrow_mut().push(a.clone());
            self.act.clone()
        }
    }

    fn card(
        model: &'static str,
        effort: &'static str,
        act: Result<Done, LinkError>,
    ) -> (Live, Rc<RefCell<Vec<Action>>>) {
        let sent = Rc::default();
        let link = Card {
            model,
            effort,
            act,
            sent: Rc::clone(&sent),
        };
        (Live::new(Box::new(link)), sent)
    }

    #[test]
    fn the_model_and_the_effort_move_to_the_next_value_and_wrap() {
        let done = || Ok(Done { seq: None });
        let choice = |model: Option<&str>, effort: Option<&str>| Action::SetConnectionChoice {
            connection: "c".to_owned(),
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
        };
        for (current, model) in [("", "opus"), ("opus", "sonnet"), ("haiku", "opus"), ("gpt", "opus")] {
            let (mut source, sent) = card(current, "", done());
            assert_eq!(source.cycle_link_model("p", "c"), Ok(()));
            assert_eq!(*sent.borrow(), [choice(Some(model), None)]);
        }
        for (current, effort) in [("", "low"), ("low", "medium"), ("max", "low")] {
            let (mut source, sent) = card("", current, done());
            assert_eq!(source.cycle_link_effort("p", "c"), Ok(()));
            assert_eq!(*sent.borrow(), [choice(None, Some(effort))]);
        }
    }

    #[test]
    fn the_networked_record_is_sent_once_and_refusals_are_mapped() {
        let (mut source, sent) = card("", "", Ok(Done { seq: None }));
        assert_eq!(source.set_networked("p", true), Ok(()));
        let expected = Action::SetNetworked {
            project: "p".to_owned(),
            value: true,
        };
        assert_eq!(*sent.borrow(), [expected]);
        let refused = LinkError::Refused {
            reason: "no".to_owned(),
        };
        let down = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut no, _) = card("", "", Err(refused));
        assert_eq!(no.set_networked("p", false), Err(Refusal::Invalid));
        let (mut off, _) = card("", "", Err(down));
        assert_eq!(off.set_networked("p", false), Err(Refusal::Unavailable));
    }

    #[test]
    fn the_cycle_refusals_are_mapped() {
        let refused = LinkError::Refused {
            reason: "no".to_owned(),
        };
        let down = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, sent) = card("", "", Err(refused));
        assert_eq!(source.cycle_link_model("p", "none"), Err(Refusal::NotFound));
        assert!(sent.borrow().is_empty());
        assert_eq!(source.cycle_link_effort("p", "c"), Err(Refusal::Invalid));
        let (mut off, _) = card("", "", Err(down));
        assert_eq!(off.cycle_link_model("p", "c"), Err(Refusal::Unavailable));
    }
}
