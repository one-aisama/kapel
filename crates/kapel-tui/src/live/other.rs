//! The live connections and systems: the harness links and the systems of the client link (R-136, R-137).

use kapel_link::{Action, ConnectionRecordRow, ConnectionRow, NewProjectChoices, Page, Query, SystemPage, SystemRow};

use super::Live;
use crate::data::Refusal;
use crate::data::card::LinkState;
use crate::data::harness::{HarnessLink, HarnessSource};
use crate::data::systems::{SystemInfo, SystemsSource};
use crate::pages::newproject::LOCAL_DEVICE;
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

/// The link with the IDE, the account and the device of a connection row (R-140, R-142).
fn of_connection(link: HarnessLink, row: ConnectionRow) -> HarnessLink {
    let device = Some(row.device).filter(|device| !device.is_empty());
    HarnessLink {
        harness: row.harness,
        account: row.login,
        devices: device.into_iter().collect(),
        ..link
    }
}

impl Live {
    /// The environments that can be connected; `None` when the query fails.
    fn environments(&self) -> Option<Vec<ConnectionRow>> {
        match self.page(&Query::Connections) {
            Some(Page::Connections(rows)) => Some(rows),
            _ => None,
        }
    }

    /// The added connections and the devices a new project can use; `None` when the query fails.
    pub(super) fn choices(&self) -> Option<NewProjectChoices> {
        match self.page(&Query::NewProjectChoices) {
            Some(Page::NewProjectChoices(choices)) => Some(choices),
            _ => None,
        }
    }
}

impl HarnessSource for Live {
    /// An environment is connected only with a connection of its name; the other connections follow.
    fn links(&self) -> Vec<HarnessLink> {
        let (Some(environments), Some(choices)) = (self.environments(), self.choices()) else {
            return Vec::new();
        };
        let mut others = choices.connections;
        let environments = environments.into_iter().map(|mut row| {
            let at = others.iter().position(|added| added.name == row.name);
            let added = at.map(|at| others.remove(at));
            row.connected &= added.is_some();
            let link = harness(row);
            match added {
                Some(added) => of_connection(link, added),
                None => link,
            }
        });
        let mut links: Vec<_> = environments.collect();
        links.extend(others.into_iter().map(|row| {
            let link = HarnessLink {
                state: LinkState::Connected,
                ..harness(row.clone())
            };
            of_connection(link, row)
        }));
        links
    }

    fn connection_records(&self, project: &str) -> Vec<ConnectionRecordRow> {
        match self.page(&Query::ConnectionRecords {
            project: project.to_owned(),
        }) {
            Some(Page::ConnectionRecords(rows)) => rows,
            _ => Vec::new(),
        }
    }

    /// The link lists every environment that can be connected.
    fn harness_kinds(&self) -> Vec<String> {
        let environments = self.environments().unwrap_or_default();
        environments.into_iter().map(|row| row.name).collect()
    }

    /// Connects the environment if needed and records a connection: without a label the one of its name,
    /// with a label one more login, named by the label when the name of the environment is taken.
    fn connect_harness(&mut self, kind: &str, account: &str, dir: &str) -> Result<(), Refusal> {
        let environments = self.environments().ok_or(Refusal::Unavailable)?;
        let connected = environments.iter().any(|row| row.name == kind && row.connected);
        let choices = self.choices().ok_or(Refusal::Unavailable)?;
        let taken = |name: &str| choices.connections.iter().any(|row| row.name == name);
        let name = if taken(kind) { account } else { kind };
        // The refusal is decided before anything is connected.
        if name.is_empty() || taken(name) {
            if !name.is_empty() || connected {
                return Err(Refusal::Already);
            }
            let name = kind.to_owned();
            return self.act(&Action::ConnectEnvironment { name });
        }
        if !connected {
            let name = kind.to_owned();
            self.act(&Action::ConnectEnvironment { name })?;
        }
        let used = || choices.devices.iter().filter(|device| device.state != "retired");
        let local = used().find(|device| device.id == LOCAL_DEVICE);
        let device = local.or_else(|| used().next()).ok_or(Refusal::NotFound)?;
        self.act(&Action::AddConnection {
            name: name.to_owned(),
            harness: kind.to_owned(),
            // The login is a label of the account.
            login: if account.is_empty() { kind } else { account }.to_owned(),
            device: device.id.clone(),
        })?;
        if dir.trim().is_empty() {
            return Ok(());
        }
        let dir = dir.to_owned();
        self.act(&Action::SetConnectionDir {
            connection: name.to_owned(),
            dir,
        })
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
        packages: Vec::new(),
        history: Vec::new(),
        sessions: Vec::new(),
        pending_security: false,
    }
}

/// Fills in the figures of the page of a system; the link carries no time of a change.
fn read_page(info: &mut SystemInfo, page: SystemPage) {
    let parts = page.sections.into_iter().map(|section| (section.title, section.items));
    info.parts = parts.collect();
    let mut records = page.history;
    records.sort_by_key(|record| std::cmp::Reverse(record.seq));
    let of_records = records.iter().filter_map(|record| record.session.clone());
    info.packages = page.package_history;
    info.packages.sort_by_key(|row| std::cmp::Reverse(row.version));
    let of_versions = info.packages.iter().map(|row| row.session.clone());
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

    fn set_role_model(&mut self, system: &str, role: &str, model: &str, why: &str) -> Result<(), Refusal> {
        self.send_role_model(system, role, model, why)
    }

    fn set_usage_action(&mut self, system: &str, action: &str) -> Result<(), Refusal> {
        self.send_usage_action(system, action)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use kapel_link::{DeviceRow, Done, Link, LinkError, SystemItem, SystemRecord, SystemSection, SystemVersion};

    use super::super::tests::live;
    use super::*;

    fn row(name: &str, connected: bool) -> ConnectionRow {
        ConnectionRow {
            name: name.to_owned(),
            connected,
            projects: vec!["p".to_owned()],
            open_sessions: 1,
            harness: name.to_owned(),
            device: String::new(),
            login: String::new(),
            model: String::new(),
            effort: String::new(),
        }
    }

    /// A stand-in link with fixed environments and choices, and the actions it was sent.
    struct Harnesses {
        environments: Vec<ConnectionRow>,
        choices: NewProjectChoices,
        sent: Rc<RefCell<Vec<Action>>>,
    }

    impl Link for Harnesses {
        fn page(&mut self, q: &Query) -> Result<Page, LinkError> {
            match q {
                Query::Connections => Ok(Page::Connections(self.environments.clone())),
                Query::NewProjectChoices => Ok(Page::NewProjectChoices(self.choices.clone())),
                _ => Err(LinkError::Transport {
                    reason: "down".to_owned(),
                }),
            }
        }

        fn act(&mut self, a: &Action) -> Result<Done, LinkError> {
            self.sent.borrow_mut().push(a.clone());
            Ok(Done { seq: None })
        }
    }

    /// Environments "a" and "c" are connected, "b" is not; the connections and devices are the given ones.
    fn harnesses(added: &[&str], devices: &[(&str, &str)]) -> (Live, Rc<RefCell<Vec<Action>>>) {
        let device = |(id, state): &(&str, &str)| DeviceRow {
            id: (*id).to_owned(),
            state: (*state).to_owned(),
            ..DeviceRow::default()
        };
        let sent = Rc::default();
        let link = Harnesses {
            environments: vec![row("a", true), row("b", false), row("c", true)],
            choices: NewProjectChoices {
                connections: added.iter().map(|name| row(name, true)).collect(),
                devices: devices.iter().map(device).collect(),
                systems: Vec::new(),
            },
            sent: Rc::clone(&sent),
        };
        (Live::new(Box::new(link)), sent)
    }

    fn connect(name: &str) -> Action {
        Action::ConnectEnvironment { name: name.to_owned() }
    }

    fn add(name: &str, device: &str) -> Action {
        Action::AddConnection {
            name: name.to_owned(),
            harness: name.to_owned(),
            login: name.to_owned(),
            device: device.to_owned(),
        }
    }

    #[test]
    fn connections_are_mapped_and_a_disconnect_is_sent() {
        let (mut source, sent) = harnesses(&["a", "b", "other"], &[]);
        let links = source.links();
        let shown: Vec<_> = links
            .iter()
            .map(|l| (l.id.as_str(), l.harness.as_str(), l.state))
            .collect();
        let expected = [
            ("a", "a", LinkState::Connected),
            ("b", "b", LinkState::Disconnected),
            ("c", "c", LinkState::Disconnected),
            ("other", "other", LinkState::Connected),
        ];
        assert_eq!(shown, expected);
        assert!(links.iter().all(|l| l.projects == ["p"]));
        let empty = |l: &HarnessLink| {
            [&l.account, &l.model, &l.effort, &l.version]
                .iter()
                .all(|s| s.is_empty())
        };
        assert!(links.iter().all(|l| empty(l) && l.devices.is_empty()));
        assert_eq!(source.harness_kinds(), ["a", "b", "c"]);
        assert!(source.capabilities("a").is_empty());
        assert_eq!(source.disconnect("a"), Ok(()));
        let name = "a".to_owned();
        assert_eq!(*sent.borrow(), [Action::DisconnectEnvironment { name }]);
    }

    #[test]
    fn two_connections_of_one_ide_are_two_links_of_it() {
        let added = |name: &str, login: &str, device: &str| ConnectionRow {
            harness: "a".to_owned(),
            login: login.to_owned(),
            model: String::new(),
            effort: String::new(),
            device: device.to_owned(),
            ..row(name, true)
        };
        let link = Harnesses {
            environments: vec![row("a", true)],
            choices: NewProjectChoices {
                connections: vec![added("a", "work", "d1"), added("second", "home", "d2")],
                devices: Vec::new(),
                systems: Vec::new(),
            },
            sent: Rc::default(),
        };
        let links = Live::new(Box::new(link)).links();
        let shown: Vec<_> = links
            .iter()
            .map(|l| (l.id.as_str(), l.label(), l.home_device()))
            .collect();
        let expected = [
            ("a", "a · work".to_owned(), Some("d1")),
            ("second", "a · home".to_owned(), Some("d2")),
        ];
        assert_eq!(shown, expected);
        assert!(links.iter().all(|l| l.harness == "a"));
    }

    #[test]
    fn a_new_connection_is_recorded_on_a_device_in_use() {
        let devices = [("old", "retired"), ("d", "in_pool"), ("local", "in_pool")];
        let (mut source, sent) = harnesses(&[], &devices);
        assert_eq!(source.connect_harness("b", "", ""), Ok(()));
        assert_eq!(*sent.borrow(), [connect("b"), add("b", "local")]);
        let (mut source, sent) = harnesses(&[], &[("local", "retired"), ("d", "checking")]);
        assert_eq!(source.connect_harness("a", "", ""), Ok(()));
        assert_eq!(*sent.borrow(), [add("a", "d")]);
    }

    #[test]
    fn a_listed_connection_is_not_added_again() {
        let (mut source, sent) = harnesses(&["a", "b"], &[("local", "in_pool")]);
        assert_eq!(source.connect_harness("a", "", ""), Err(Refusal::Already));
        assert!(sent.borrow().is_empty());
        assert_eq!(source.connect_harness("b", "", ""), Ok(()));
        assert_eq!(*sent.borrow(), [connect("b")]);
    }

    #[test]
    fn a_second_account_is_recorded_under_its_label() {
        let (mut source, sent) = harnesses(&["a"], &[("local", "in_pool")]);
        assert_eq!(source.connect_harness("a", "work", ""), Ok(()));
        assert_eq!(source.connect_harness("c", "home", ""), Ok(()));
        let labelled = |name: &str, harness: &str, login: &str| Action::AddConnection {
            name: name.to_owned(),
            harness: harness.to_owned(),
            login: login.to_owned(),
            device: "local".to_owned(),
        };
        let expected = [labelled("work", "a", "work"), labelled("c", "c", "home")];
        assert_eq!(*sent.borrow(), expected);
    }

    #[test]
    fn a_login_folder_is_sent_after_the_add() {
        let (mut source, sent) = harnesses(&[], &[("local", "in_pool")]);
        assert_eq!(source.connect_harness("b", "", "/logins/b"), Ok(()));
        let dir = Action::SetConnectionDir {
            connection: "b".to_owned(),
            dir: "/logins/b".to_owned(),
        };
        assert_eq!(*sent.borrow(), [connect("b"), add("b", "local"), dir]);
        let (mut source, sent) = harnesses(&[], &[("local", "in_pool")]);
        assert_eq!(source.connect_harness("b", "", "  "), Ok(()));
        assert_eq!(*sent.borrow(), [connect("b"), add("b", "local")]);
    }

    #[test]
    fn a_taken_name_is_refused_unsent() {
        let (mut source, sent) = harnesses(&["a", "work"], &[("local", "in_pool")]);
        assert_eq!(source.connect_harness("a", "work", ""), Err(Refusal::Already));
        assert_eq!(source.connect_harness("a", "a", ""), Err(Refusal::Already));
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn a_taken_label_of_an_unconnected_environment_sends_nothing() {
        let (mut source, sent) = harnesses(&["b", "work"], &[("local", "in_pool")]);
        assert_eq!(source.connect_harness("b", "work", ""), Err(Refusal::Already));
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn no_device_in_use_refuses_a_new_connection() {
        let (mut source, sent) = harnesses(&[], &[("local", "retired")]);
        assert_eq!(source.connect_harness("a", "", ""), Err(Refusal::NotFound));
        assert!(sent.borrow().is_empty());
    }

    #[test]
    fn a_refused_link_refuses_the_actions() {
        let reason = "no".to_owned();
        let page = Page::Connections(Vec::new());
        let (mut source, _) = live(Ok(page), Err(LinkError::Refused { reason }));
        // The choices are read first, so a connection is refused as unavailable before any action.
        assert_eq!(source.connect_harness("a", "", ""), Err(Refusal::Unavailable));
        assert_eq!(source.disconnect("a"), Err(Refusal::Invalid));
    }

    #[test]
    fn a_failed_link_gives_nothing_and_refuses_the_actions() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Err(error.clone()), Err(error));
        assert!(source.links().is_empty() && source.harness_kinds().is_empty());
        assert_eq!(source.connect_harness("a", "", ""), Err(Refusal::Unavailable));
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
            let version = |version, session: &str| SystemVersion {
                version,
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
                    package_history: vec![version(1, "s3"), version(2, "s1")],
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
            packages: Vec::new(),
            history: Vec::new(),
            sessions: Vec::new(),
            pending_security: false,
        };
        let mut paged = info("a", false, &["p"]);
        let item = |description: &str| SystemItem {
            id: "i".to_owned(),
            description: description.to_owned(),
            location: "l".to_owned(),
        };
        paged.parts = vec![("t".to_owned(), vec![item("x"), item("y")])];
        paged.packages = [(2, "s1"), (1, "s3")]
            .map(|(version, session)| SystemVersion {
                version,
                session: session.to_owned(),
                location: "l".to_owned(),
                description: "d".to_owned(),
            })
            .to_vec();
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
