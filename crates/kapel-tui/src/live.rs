//! The live source of the pages: reads and acts over the client link (R-125).

mod card;
mod devices;
mod marks;
mod newproject;
mod norms;
mod notices;
mod other;
mod sessions;
mod settings;
mod systemset;
mod work;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use kapel_link::{Action, Link, LinkError, Notification, Page, Query};

use crate::data::Refusal;
use crate::data::projects::{ProjectRow, ProjectState, ProjectsSource};

/// The source while a core is linked.
pub struct Live {
    /// In a cell: a page query changes the link, and sources are read through `&self`.
    link: RefCell<Box<dyn Link>>,
    /// The answers to asks with questions still open, by notification.
    answers: BTreeMap<String, work::Answers>,
    marks: RefCell<marks::Marks>,
    /// The ids of the notifications in the order this window first saw them.
    seen: RefCell<Vec<String>>,
    /// The last list of notifications a query gave, shown while a query fails.
    kept: RefCell<Vec<Notification>>,
    /// Whether the last notifications query failed.
    waiting: Cell<bool>,
}

impl Live {
    /// A source over this link.
    pub fn new(link: Box<dyn Link>) -> Self {
        Self {
            link: RefCell::new(link),
            answers: BTreeMap::new(),
            marks: RefCell::default(),
            seen: RefCell::new(Vec::new()),
            kept: RefCell::new(Vec::new()),
            waiting: Cell::new(false),
        }
    }

    /// The page that answers the query; `None` when the query fails.
    fn page(&self, query: &Query) -> Option<Page> {
        self.link.borrow_mut().page(query).ok()
    }

    /// Sends an owner action.
    fn act(&mut self, action: &Action) -> Result<(), Refusal> {
        match self.link.get_mut().act(action) {
            Ok(_) => Ok(()),
            Err(LinkError::Refused { .. }) => Err(Refusal::Invalid),
            Err(LinkError::Unavailable { .. } | LinkError::Transport { .. }) => Err(Refusal::Unavailable),
        }
    }

    /// Sends the action of a creation: the reason the core gave is kept.
    fn act_saying(&mut self, action: &Action) -> Result<(), Refusal> {
        match self.link.get_mut().act(action) {
            Ok(_) => Ok(()),
            Err(LinkError::Refused { reason }) => Err(Refusal::Said(reason)),
            Err(LinkError::Unavailable { reason }) if !reason.is_empty() => Err(Refusal::Said(reason)),
            Err(LinkError::Unavailable { .. } | LinkError::Transport { .. }) => Err(Refusal::Unavailable),
        }
    }
}

/// A row of the link as a row of the list.
fn project_row(row: kapel_link::ProjectRow) -> ProjectRow {
    ProjectRow {
        name: row.name,
        system: row.system.unwrap_or_default(),
        sessions: row.active_sessions as usize,
        // The link does not carry the main branch.
        main_green: None,
        state: if row.archived {
            ProjectState::Archived
        } else {
            ProjectState::Active
        },
    }
}

impl ProjectsSource for Live {
    fn projects(&self) -> Vec<ProjectRow> {
        match self.page(&Query::Projects) {
            Some(Page::Projects(rows)) => rows.into_iter().map(project_row).collect(),
            _ => Vec::new(),
        }
    }

    fn add_existing(&mut self, folder: &str, device: &str, connection: &str, system: &str) -> Result<(), Refusal> {
        let action = Action::AddProject {
            folder: self.full(device, folder)?,
            device: device.to_owned(),
            connection: connection.to_owned(),
            system: system.to_owned(),
        };
        self.act_saying(&action)
    }

    fn archive_project(&mut self, name: &str) -> Result<(), Refusal> {
        self.act(&Action::ArchiveProject {
            project: name.to_owned(),
        })
    }

    fn return_project(&mut self, name: &str) -> Result<(), Refusal> {
        self.act(&Action::ReturnProject {
            project: name.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use kapel_link::Done;

    use super::*;
    use crate::data::work::WorkSource;
    use crate::source::Source;

    /// A stand-in link: fixed answers, and the actions it was sent.
    struct StandIn {
        page: Result<Page, LinkError>,
        act: Result<Done, LinkError>,
        sent: Rc<RefCell<Vec<Action>>>,
    }

    impl Link for StandIn {
        fn page(&mut self, q: &Query) -> Result<Page, LinkError> {
            if matches!(self.page, Ok(Page::Health(_))) {
                assert_eq!(*q, Query::Health);
            }
            if matches!(self.page, Ok(Page::Conversation(_))) {
                assert!(matches!(
                    q,
                    Query::Conversation {
                        before: None,
                        limit: 500,
                        ..
                    }
                ));
            }
            if matches!(self.page, Ok(Page::Norms(_))) {
                assert!(matches!(q, Query::Norms { project } if project == "p"));
            }
            if matches!(self.page, Ok(Page::Devices(_))) {
                assert_eq!(*q, Query::Devices);
            }
            if matches!(self.page, Ok(Page::Systems(_))) {
                assert_eq!(*q, Query::Systems);
            }
            if matches!(self.page, Ok(Page::Folders(_))) {
                assert!(matches!(q, Query::Folders { device, path }
                    if device == "d" && (path.is_empty() || path.starts_with("/h"))));
            }
            if matches!(self.page, Ok(Page::NewSessionDefaults(_))) {
                assert!(matches!(q, Query::NewSessionDefaults { project }
                    if project == "p"));
            }
            self.page.clone()
        }

        fn act(&mut self, a: &Action) -> Result<Done, LinkError> {
            self.sent.borrow_mut().push(a.clone());
            self.act.clone()
        }
    }

    pub(super) fn live(
        page: Result<Page, LinkError>,
        act: Result<Done, LinkError>,
    ) -> (Live, Rc<RefCell<Vec<Action>>>) {
        let sent = Rc::default();
        let link = StandIn {
            page,
            act,
            sent: Rc::clone(&sent),
        };
        (Live::new(Box::new(link)), sent)
    }

    fn linked_row(name: &str, system: Option<&str>, archived: bool) -> kapel_link::ProjectRow {
        kapel_link::ProjectRow {
            name: name.to_owned(),
            number: 1,
            system: system.map(str::to_owned),
            archived,
            active_sessions: 3,
            needs_owner: 0,
            running_units: 0,
        }
    }

    #[test]
    fn rows_are_mapped_and_a_done_action_is_sent() {
        let rows = vec![linked_row("a", Some("s"), false), linked_row("b", None, true)];
        let (mut source, sent) = live(Ok(Page::Projects(rows)), Ok(Done { seq: None }));
        let row = |name: &str, system: &str, state| ProjectRow {
            name: name.to_owned(),
            system: system.to_owned(),
            sessions: 3,
            main_green: None,
            state,
        };
        let expected = [
            row("a", "s", ProjectState::Active),
            row("b", "", ProjectState::Archived),
        ];
        let as_source: &dyn Source = &source;
        assert_eq!(as_source.projects(), expected);
        assert_eq!(source.archive_project("a"), Ok(()));
        let project = "a".to_owned();
        assert_eq!(*sent.borrow(), [Action::ArchiveProject { project }]);
    }

    #[test]
    fn a_returned_project_is_sent_as_an_action() {
        let (mut source, sent) = live(Ok(Page::Projects(Vec::new())), Ok(Done { seq: None }));
        assert_eq!(source.return_project("a"), Ok(()));
        let project = "a".to_owned();
        assert_eq!(*sent.borrow(), [Action::ReturnProject { project }]);
    }

    #[test]
    fn the_health_page_gives_the_journal_fault() {
        for journal_fault in [Some("disk full".to_owned()), None] {
            let health = kapel_link::Health {
                journal_fault: journal_fault.clone(),
            };
            let (source, _) = live(Ok(Page::Health(health)), Ok(Done { seq: None }));
            assert_eq!(source.journal_fault(), journal_fault);
        }
    }

    #[test]
    fn a_refused_action_gives_a_refusal() {
        let reason = "no".to_owned();
        let (mut source, _) = live(Ok(Page::Projects(Vec::new())), Err(LinkError::Refused { reason }));
        assert_eq!(source.archive_project("a"), Err(Refusal::Invalid));
        assert_eq!(source.return_project("a"), Err(Refusal::Invalid));
    }

    #[test]
    fn a_transport_error_gives_no_rows_and_no_action() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Err(error.clone()), Err(error));
        assert!(source.projects().is_empty());
        assert_eq!(source.journal_fault(), None);
        assert_eq!(source.archive_project("a"), Err(Refusal::Unavailable));
    }
}
