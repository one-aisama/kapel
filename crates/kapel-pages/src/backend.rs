//! The page backend: the first page queries answered from the journal and the Live hook (R-120, R-125, R-127).

use crate::live::Live;
use crate::{card, jobs, projects, structure, tree};
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::{Page, ProjectSessions, Query};
use kapel_project::registry::registry;
use kapel_runs::list::RunList;

/// Answers the page queries of the client link.
pub struct Backend<L: Live> {
    pub live: L,
    pub list: RunList,
}

impl<L: Live> Backend<L> {
    pub fn new(live: L) -> Self {
        Backend {
            live,
            list: RunList::default(),
        }
    }

    fn with_outside(&mut self, mut sessions: ProjectSessions) -> ProjectSessions {
        sessions.outside = self.live.outside(&sessions.project);
        sessions
    }

    pub fn page_at(&mut self, core: &Core, q: &Query, now_ms: u64) -> Result<Page, Refusal> {
        let events = core.events_after(0);
        let project = match q {
            Query::ProjectState { project }
            | Query::ProjectSessions { project }
            | Query::ProjectStructure { project }
            | Query::ProjectJobs { project }
            | Query::ProjectInfo { project } => Some(project.as_str()),
            _ => None,
        };
        if let Some(name) = project
            && !registry(events).iter().any(|reg| reg.card.name == name)
        {
            return Err(Refusal::Refused(format!("no project {name}")));
        }
        Ok(match (q, project) {
            (Query::Projects, _) => Page::Projects(projects::project_rows(events, now_ms)),
            (Query::ProjectState { .. }, Some(p)) => Page::ProjectState(card::project_state(events, p, now_ms)),
            (Query::ProjectSessions { .. }, Some(p)) => {
                Page::ProjectSessions(self.with_outside(tree::project_sessions(events, p, now_ms)))
            }
            (Query::ProjectStructure { .. }, Some(p)) => {
                let plan = self.live.plan(p);
                let plan = plan.ok_or_else(|| Refusal::Unavailable("no plan for this project".to_string()))?;
                Page::ProjectStructure(structure::structure(&plan, events))
            }
            (Query::ProjectJobs { .. }, Some(p)) => Page::ProjectJobs(jobs::jobs(events, Some(p))),
            (Query::ProjectInfo { .. }, Some(p)) => Page::ProjectInfo(card::project_info(events, p, now_ms)),
            (Query::Sessions, _) => {
                let all = tree::all_sessions(events, now_ms);
                Page::Sessions(all.into_iter().map(|s| self.with_outside(s)).collect())
            }
            _ => return Err(Refusal::Unavailable("not served yet".to_string())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::NoLive;
    use serde_json::json;
    use std::path::PathBuf;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_registered_project_is_answered_and_an_unknown_one_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": package});
        let event =
            json!({"seq": 0, "kind": "project_registered", "project": "p", "who": {"role": "program"}, "data": data});
        core.record(serde_json::from_value(event)?)?;
        let mut backend = Backend::new(NoLive);
        assert!(matches!(backend.page_at(&core, &Query::Projects, 0), Ok(Page::Projects(rows)) if rows.len() == 1));
        let unknown = Query::ProjectState {
            project: "nope".to_string(),
        };
        assert!(matches!(backend.page_at(&core, &unknown, 0), Err(Refusal::Refused(_))));
        let structure = backend.page_at(
            &core,
            &Query::ProjectStructure {
                project: "p".to_string(),
            },
            0,
        );
        assert!(matches!(structure, Err(Refusal::Unavailable(_))));
        Ok(())
    }
}
