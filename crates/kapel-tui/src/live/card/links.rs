//! The choice of the connections of a project and its primary one on the link (R-140).

use kapel_link::Action;

use super::Live;
use crate::data::Refusal;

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
    use kapel_link::{ConnectionRow, Done, LinkError, NewProjectChoices, Page};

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
}
