//! The Pages hook of the core: who answers the page queries and owner actions of a client (R-010, R-125).

use crate::core::Core;

/// Why a page or an action was not served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Refused(String),
    Unavailable(String),
}

/// The slow rest of a page query: it is run while neither the core nor the hook is held.
pub type Later = Box<dyn FnOnce() -> Result<kapel_link::Page, Refusal> + Send>;

/// The slow part of an owner action: it is run while neither the core nor the hook is held.
pub type ActLater = Box<dyn FnOnce() -> Finish + Send>;

/// The end of a slow owner action: it is run with the core locked again.
pub type Finish = Box<dyn FnOnce(&mut Core) -> Result<kapel_link::Done, Refusal> + Send>;

/// Answers the pages and owner actions of the client link.
pub trait Pages: Send {
    fn page(&mut self, core: &mut Core, query: &kapel_link::Query) -> Result<kapel_link::Page, Refusal>;
    fn act(&mut self, core: &mut Core, action: &kapel_link::Action) -> Result<kapel_link::Done, Refusal>;

    /// A page that waits for a slow command gives its rest here; `None` leaves the query to `page`.
    fn page_later(&mut self, _core: &mut Core, _query: &kapel_link::Query) -> Option<Later> {
        None
    }

    /// An action that waits for a slow command gives its slow part here; `None` leaves the action to `act`.
    fn act_later(&mut self, _core: &mut Core, _action: &kapel_link::Action) -> Option<ActLater> {
        None
    }
}

/// The hook of a core that serves no pages.
pub struct NoPages;

fn no_pages() -> Refusal {
    Refusal::Unavailable("this core serves no pages".to_string())
}

impl Pages for NoPages {
    fn page(&mut self, _core: &mut Core, _query: &kapel_link::Query) -> Result<kapel_link::Page, Refusal> {
        Err(no_pages())
    }

    fn act(&mut self, _core: &mut Core, _action: &kapel_link::Action) -> Result<kapel_link::Done, Refusal> {
        Err(no_pages())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TmpDir;
    use crate::handler::{Session, handle, handle_with};
    use crate::protocol::{ErrorCode, Request, Response};
    use kapel_link::{Action, Done, Page, Query};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Serves an empty projects page and does every action but a withdrawal.
    struct StandIn;

    impl Pages for StandIn {
        fn page(&mut self, _core: &mut Core, _query: &Query) -> Result<Page, Refusal> {
            Ok(Page::Projects(Vec::new()))
        }

        fn act(&mut self, _core: &mut Core, action: &Action) -> Result<Done, Refusal> {
            match action {
                Action::WithdrawDevice { .. } => Err(Refusal::Refused("no".to_string())),
                _ => Ok(Done { seq: Some(7) }),
            }
        }
    }

    fn requests() -> [Request; 2] {
        let action = Action::ArchiveProject { project: "p".into() };
        [Request::Page { query: Query::Projects }, Request::Act { action }]
    }

    fn is_error(out: &[Response], expected: ErrorCode) -> bool {
        matches!(out, [Response::Error { code, .. }] if *code == expected)
    }

    #[test]
    fn the_hook_answers_pages_and_actions_after_hello() -> R {
        let dir = TmpDir::new("pages", "hook")?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        let mut s = Session::default();
        for request in requests() {
            let out = handle_with(&mut core, &mut s, request, &mut StandIn);
            assert!(is_error(&out, ErrorCode::NotReady), "{out:?}");
        }
        s.greeted = true;
        let [page, act] = requests();
        let projects = Box::new(Page::Projects(Vec::new()));
        let out = handle_with(&mut core, &mut s, page, &mut StandIn);
        assert_eq!(out, vec![Response::Page { page: projects }]);
        let out = handle_with(&mut core, &mut s, act, &mut StandIn);
        assert_eq!(out, vec![Response::Done { seq: Some(7) }]);
        let action = Action::WithdrawDevice { device: "d".into() };
        let out = handle_with(&mut core, &mut s, Request::Act { action }, &mut StandIn);
        assert!(is_error(&out, ErrorCode::Refused), "{out:?}");
        for request in requests() {
            let out = handle(&mut core, &mut s, request);
            assert!(is_error(&out, ErrorCode::Unavailable), "{out:?}");
        }
        Ok(())
    }
}
