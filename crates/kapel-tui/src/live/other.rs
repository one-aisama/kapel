//! The live connections and systems: the harness links and the systems of the client link (R-136, R-137).

use kapel_link::{Action, ConnectionRow, Page, Query, SystemRow};

use super::Live;
use crate::data::Refusal;
use crate::data::card::LinkState;
use crate::data::harness::{HarnessLink, HarnessSource};
use crate::data::systems::{SystemInfo, SystemsSource};

/// A connection of the link; it is known by its name, and the figures it does not carry stay empty.
fn harness(row: ConnectionRow) -> HarnessLink {
    let state = if row.connected {
        LinkState::Connected
    } else {
        LinkState::Disconnected
    };
    HarnessLink {
        id: row.name.clone(),
        harness: row.name,
        account: String::new(),
        model: String::new(),
        effort: String::new(),
        state,
        version: String::new(),
        devices: Vec::new(),
        projects: row.projects,
    }
}

impl HarnessSource for Live {
    fn links(&self) -> Vec<HarnessLink> {
        match self.page(&Query::Connections) {
            Some(Page::Connections(rows)) => rows.into_iter().map(harness).collect(),
            _ => Vec::new(),
        }
    }

    /// The link lists every environment that can be connected.
    fn harness_kinds(&self) -> Vec<String> {
        self.links().into_iter().map(|link| link.harness).collect()
    }

    fn connect_harness(&mut self, kind: &str) -> Result<(), Refusal> {
        let name = kind.to_owned();
        self.act(&Action::ConnectEnvironment { name })
    }

    fn disconnect(&mut self, id: &str) -> Result<(), Refusal> {
        let name = id.to_owned();
        self.act(&Action::DisconnectEnvironment { name })
    }
}

/// A system of the list; the figures the list does not carry stay empty.
fn system(row: SystemRow) -> SystemInfo {
    SystemInfo {
        name: row.name,
        description: String::new(),
        archived: row.archived,
        used_by: row.projects,
        parts: Vec::new(),
        history: Vec::new(),
        sessions: Vec::new(),
        pending_security: false,
    }
}

impl SystemsSource for Live {
    fn systems(&self) -> Vec<SystemInfo> {
        match self.page(&Query::Systems) {
            Some(Page::Systems(rows)) => rows.into_iter().map(system).collect(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError};

    use super::super::tests::live;
    use super::*;

    #[test]
    fn connections_are_mapped_and_their_actions_are_sent() {
        let row = |name: &str, connected| ConnectionRow {
            name: name.to_owned(),
            connected,
            projects: vec!["p".to_owned()],
            open_sessions: 1,
        };
        let page = Page::Connections(vec![row("a", true), row("b", false)]);
        let (mut source, sent) = live(Ok(page), Ok(Done { seq: None }));
        let links = source.links();
        let shown: Vec<_> = links.iter().map(|l| (l.id.as_str(), l.state)).collect();
        assert_eq!(shown, [("a", LinkState::Connected), ("b", LinkState::Disconnected)]);
        assert!(links.iter().all(|l| l.harness == l.id && l.projects == ["p"]));
        let empty = |l: &HarnessLink| {
            [&l.account, &l.model, &l.effort, &l.version]
                .iter()
                .all(|s| s.is_empty())
        };
        assert!(links.iter().all(|l| empty(l) && l.devices.is_empty()));
        assert_eq!(source.harness_kinds(), ["a", "b"]);
        assert!(source.capabilities("a").is_empty());
        assert_eq!(source.connect_harness("b"), Ok(()));
        assert_eq!(source.disconnect("a"), Ok(()));
        let expected = [
            Action::ConnectEnvironment { name: "b".to_owned() },
            Action::DisconnectEnvironment { name: "a".to_owned() },
        ];
        assert_eq!(*sent.borrow(), expected);
    }

    #[test]
    fn a_refused_link_refuses_the_actions() {
        let reason = "no".to_owned();
        let page = Page::Connections(Vec::new());
        let (mut source, _) = live(Ok(page), Err(LinkError::Refused { reason }));
        assert_eq!(source.connect_harness("a"), Err(Refusal::Invalid));
        assert_eq!(source.disconnect("a"), Err(Refusal::Invalid));
    }

    #[test]
    fn a_failed_link_gives_nothing_and_refuses_the_actions() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Err(error.clone()), Err(error));
        assert!(source.links().is_empty() && source.harness_kinds().is_empty());
        assert_eq!(source.connect_harness("a"), Err(Refusal::Unavailable));
        assert_eq!(source.disconnect("a"), Err(Refusal::Unavailable));
    }

    #[test]
    fn systems_are_mapped_from_the_list_alone() {
        let row = |name: &str, archived, projects: &[&str]| SystemRow {
            name: name.to_owned(),
            archived,
            projects: projects.iter().map(|p| (*p).to_owned()).collect(),
            copied_from: None,
        };
        let page = Page::Systems(vec![row("a", false, &["p"]), row("b", true, &[])]);
        let (source, sent) = live(Ok(page), Ok(Done { seq: None }));
        let info = |name: &str, archived, used_by: &[&str]| SystemInfo {
            name: name.to_owned(),
            description: String::new(),
            archived,
            used_by: used_by.iter().map(|p| (*p).to_owned()).collect(),
            parts: Vec::new(),
            history: Vec::new(),
            sessions: Vec::new(),
            pending_security: false,
        };
        assert_eq!(source.systems(), [info("a", false, &["p"]), info("b", true, &[])]);
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn a_failed_link_gives_no_systems() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert!(source.systems().is_empty());
    }
}
