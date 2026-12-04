//! The live connections and systems: the harness links and the systems of the client link (R-136, R-137).

use kapel_link::{Action, ConnectionRow, Page, Query, SystemPage, SystemRow};

use super::Live;
use crate::data::Refusal;
use crate::data::card::LinkState;
use crate::data::harness::{HarnessLink, HarnessSource};
use crate::data::systems::{SystemInfo, SystemsSource};
use crate::text::t;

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

/// Fills in the figures of the page of a system; the link carries no time of a change.
fn read_page(info: &mut SystemInfo, page: SystemPage) {
    let parts = page.sections.into_iter().map(|section| {
        let lines = section.items.into_iter().map(|item| item.description);
        (section.title, lines.collect())
    });
    info.parts = parts.collect();
    let mut records = page.history;
    records.sort_by_key(|record| std::cmp::Reverse(record.seq));
    let of_records = records.iter().filter_map(|record| record.session.clone());
    let of_versions = page.package_history.into_iter().rev().map(|row| row.session);
    for session in of_records.chain(of_versions) {
        if !session.is_empty() && !info.sessions.contains(&session) {
            info.sessions.push(session);
        }
    }
    let changes = records.into_iter().map(|record| (String::new(), record.what));
    info.history = changes.collect();
}

impl Live {
    /// The system with the figures of its page; a failed page leaves them empty.
    fn with_page(&self, mut info: SystemInfo) -> SystemInfo {
        let name = info.name.clone();
        if let Some(Page::System(page)) = self.page(&Query::System { name }) {
            read_page(&mut info, page);
        }
        info
    }

    /// The rows of the list, with the one of this name; an unknown name is not found.
    fn listed(&self, name: &str) -> Result<(Vec<SystemRow>, SystemRow), Refusal> {
        let Some(Page::Systems(rows)) = self.page(&Query::Systems) else {
            return Err(Refusal::Unavailable);
        };
        let found = rows.iter().find(|row| row.name == name).cloned();
        let found = found.ok_or(Refusal::NotFound)?;
        Ok((rows, found))
    }
}

impl SystemsSource for Live {
    fn systems(&self) -> Vec<SystemInfo> {
        match self.page(&Query::Systems) {
            Some(Page::Systems(rows)) => rows.into_iter().map(|row| self.with_page(system(row))).collect(),
            _ => Vec::new(),
        }
    }

    fn copy_system(&mut self, name: &str) -> Result<(), Refusal> {
        let (rows, _) = self.listed(name)?;
        let copy = format!("{name} (copy)");
        if rows.iter().any(|row| row.name == copy) {
            return Err(Refusal::Already);
        }
        self.act(&Action::CopySystem {
            source: name.to_owned(),
            name: copy,
            owner_word: None,
        })
    }

    fn archive_system(&mut self, name: &str) -> Result<(), Refusal> {
        let (_, row) = self.listed(name)?;
        if !row.projects.is_empty() {
            return Err(Refusal::UsedBy(row.projects));
        }
        if row.archived {
            return Err(Refusal::Already);
        }
        let name = row.name;
        self.act(&Action::ArchiveSystem { name })
    }

    /// The link answers with the request, not with a session, so the id stays empty.
    fn start_system_session(&mut self, name: Option<&str>) -> Result<String, Refusal> {
        // A new system needs an instruction; a change of a system is told in its session.
        let instruction = match name {
            Some(_) => String::new(),
            // The label of the row of a new system, without its plus sign.
            None => t("systems.new").trim_start_matches(['+', ' ']).to_owned(),
        };
        let system = name.map(str::to_owned);
        self.act(&Action::StartSystemSession { system, instruction })?;
        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, Link, LinkError, SystemItem, SystemRecord, SystemSection, SystemVersion};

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

    /// A stand-in link with the list of two systems and the page of the system "a".
    struct Systems;

    impl Link for Systems {
        fn page(&mut self, q: &Query) -> Result<Page, LinkError> {
            let row = |name: &str, archived, projects: &[&str]| SystemRow {
                name: name.to_owned(),
                archived,
                projects: projects.iter().map(|p| (*p).to_owned()).collect(),
                copied_from: None,
            };
            let item = |description: &str| SystemItem {
                id: "i".to_owned(),
                description: description.to_owned(),
                location: "l".to_owned(),
            };
            let record = |seq, session: Option<&str>, what: &str| SystemRecord {
                seq,
                session: session.map(str::to_owned),
                what: what.to_owned(),
            };
            let version = |session: &str| SystemVersion {
                version: 1,
                session: session.to_owned(),
                location: "l".to_owned(),
                description: "d".to_owned(),
            };
            match q {
                Query::Systems => Ok(Page::Systems(vec![row("a", false, &["p"]), row("b", true, &[])])),
                Query::System { name } if name == "a" => Ok(Page::System(SystemPage {
                    name: name.clone(),
                    version: 2,
                    archived: false,
                    copied_from: None,
                    projects: vec!["p".to_owned()],
                    sections: vec![SystemSection {
                        title: "t".to_owned(),
                        items: vec![item("x"), item("y")],
                    }],
                    package_history: vec![version("s1"), version("s3")],
                    history: vec![
                        record(1, Some("s1"), "old"),
                        record(2, None, "mid"),
                        record(3, Some("s2"), "new"),
                    ],
                })),
                _ => Err(LinkError::Transport {
                    reason: "down".to_owned(),
                }),
            }
        }

        fn act(&mut self, _: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn systems_are_mapped_from_the_list_and_their_pages() {
        let owned = |all: &[&str]| all.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let info = |name: &str, archived, used_by: &[&str]| SystemInfo {
            name: name.to_owned(),
            description: String::new(),
            archived,
            used_by: owned(used_by),
            parts: Vec::new(),
            history: Vec::new(),
            sessions: Vec::new(),
            pending_security: false,
        };
        let mut paged = info("a", false, &["p"]);
        paged.parts = vec![("t".to_owned(), owned(&["x", "y"]))];
        paged.history = ["new", "mid", "old"]
            .map(|what| (String::new(), what.to_owned()))
            .to_vec();
        paged.sessions = owned(&["s2", "s1", "s3"]);
        let source = Live::new(Box::new(Systems));
        assert_eq!(source.systems(), [paged, info("b", true, &[])]);
    }

    #[test]
    fn a_failed_link_gives_no_systems() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert!(source.systems().is_empty());
    }

    fn two_systems() -> Page {
        let row = |name: &str, archived, projects: &[&str]| SystemRow {
            name: name.to_owned(),
            archived,
            projects: projects.iter().map(|p| (*p).to_owned()).collect(),
            copied_from: None,
        };
        Page::Systems(vec![
            row("used", false, &["p", "q"]),
            row("free", false, &[]),
            row("free (copy)", true, &[]),
        ])
    }

    #[test]
    fn system_actions_are_sent_and_the_session_id_stays_empty() {
        let (mut source, sent) = live(Ok(two_systems()), Ok(Done { seq: Some(1) }));
        assert_eq!(source.copy_system("used"), Ok(()));
        assert_eq!(source.archive_system("free"), Ok(()));
        assert_eq!(source.start_system_session(Some("free")), Ok(String::new()));
        assert_eq!(source.start_system_session(None), Ok(String::new()));
        let start = |system: Option<&str>, instruction: String| Action::StartSystemSession {
            system: system.map(str::to_owned),
            instruction,
        };
        let expected = [
            Action::CopySystem {
                source: "used".to_owned(),
                name: "used (copy)".to_owned(),
                owner_word: None,
            },
            Action::ArchiveSystem {
                name: "free".to_owned(),
            },
            start(Some("free"), String::new()),
            start(None, t("systems.new").replace("+ ", "")),
        ];
        assert_eq!(*sent.borrow(), expected);
    }

    #[test]
    fn used_unknown_and_repeated_system_actions_are_refused_unsent() {
        let (mut source, sent) = live(Ok(two_systems()), Ok(Done { seq: None }));
        let used = Refusal::UsedBy(vec!["p".to_owned(), "q".to_owned()]);
        assert_eq!(source.archive_system("used"), Err(used));
        assert_eq!(source.archive_system("nope"), Err(Refusal::NotFound));
        assert_eq!(source.copy_system("nope"), Err(Refusal::NotFound));
        assert_eq!(source.copy_system("free"), Err(Refusal::Already));
        assert_eq!(source.archive_system("free (copy)"), Err(Refusal::Already));
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn a_failed_or_refusing_link_refuses_the_system_actions() {
        let down = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, sent) = live(Err(down.clone()), Err(down));
        assert_eq!(source.copy_system("free"), Err(Refusal::Unavailable));
        assert_eq!(source.archive_system("free"), Err(Refusal::Unavailable));
        assert!(sent.borrow().is_empty());
        assert_eq!(source.start_system_session(None), Err(Refusal::Unavailable));
        let reason = "no".to_owned();
        let (mut source, _) = live(Ok(two_systems()), Err(LinkError::Refused { reason }));
        assert_eq!(source.copy_system("used"), Err(Refusal::Invalid));
        assert_eq!(source.archive_system("free"), Err(Refusal::Invalid));
        assert_eq!(source.start_system_session(Some("free")), Err(Refusal::Invalid));
    }
}
