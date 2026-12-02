//! The page backend: the first page queries answered from the journal and the Live hook (R-120, R-125, R-127).

use crate::live::Live;
use crate::{
    answer, card, connect, create, deviceactions, jobs, lifecycle, notices, projects, stepword, structure,
    systemactions, tree, tuisettings,
};
use kapel_core::core::Core;
use kapel_core::pages::{Pages, Refusal};
use kapel_link::{
    Action, DeviceRow, Done, Health, Machine, NotificationKind, Page, Processes, ProjectSessions, ProjectSettings,
    Query,
};
use kapel_project::{archive, projectsystem, registry::registry};
use kapel_runs::list::RunList;

/// Answers the page queries of the client link.
pub struct Backend<L: Live> {
    pub live: L,
    pub list: RunList,
}

fn machine(row: DeviceRow) -> Machine {
    Machine {
        name: row.id,
        state: row.state,
        busy: None,
        places: None,
        memory_used_mb: None,
        memory_total_mb: None,
        cpu_percent: None,
    }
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
            | Query::ProjectInfo { project }
            | Query::ProjectSettings { project } => Some(project.as_str()),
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
                Page::ProjectStructure(structure::structure(&plan, p, events))
            }
            (Query::ProjectJobs { .. }, Some(p)) => Page::ProjectJobs(jobs::jobs(events, Some(p))),
            (Query::ProjectInfo { .. }, Some(p)) => Page::ProjectInfo(card::project_info(events, p, now_ms)),
            (Query::ProjectSettings { .. }, Some(p)) => {
                let systems = connect::systems(events).map_err(Refusal::Refused)?;
                Page::ProjectSettings(ProjectSettings {
                    archived: archive::archived(p, events),
                    system: projectsystem::current_system(p, events),
                    systems: systems.into_iter().filter(|s| !s.archived).map(|s| s.name).collect(),
                    connections: connect::connections(events),
                })
            }
            (Query::Sessions, _) => {
                let all = tree::all_sessions(events, now_ms);
                Page::Sessions(all.into_iter().map(|s| self.with_outside(s)).collect())
            }
            (Query::Processes, _) => {
                let mut machines = self.live.machines();
                if machines.is_empty() {
                    machines = connect::devices(events).into_iter().map(machine).collect();
                }
                let all = jobs::jobs(events, None);
                Page::Processes(Processes {
                    machines,
                    active: all.active,
                    journal: all.journal,
                })
            }
            (Query::Devices, _) => Page::Devices(connect::devices(events)),
            (Query::Connections, _) => Page::Connections(connect::connections(events)),
            (Query::Systems, _) => Page::Systems(connect::systems(events).map_err(Refusal::Refused)?),
            (Query::NewProjectChoices, _) => Page::NewProjectChoices(create::choices(events)),
            (Query::Notifications, _) => {
                let mut items = notices::notifications(events, now_ms);
                for item in &mut items {
                    if let (NotificationKind::Question, Some(session)) = (&item.kind, &item.session) {
                        item.questions = self.live.asks(session);
                    }
                }
                Page::Notifications(items)
            }
            (Query::Settings, _) => Page::Settings(tuisettings::rows(events)),
            (Query::Folders { device, path }, _) => Page::Folders(self.live.folders(device, path)?),
            (Query::Health, _) => Page::Health(Health {
                journal_fault: core.journal_fault().map(str::to_string),
            }),
            _ => return Err(Refusal::Unavailable("not served yet".to_string())),
        })
    }
}

fn now_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl<L: Live> Pages for Backend<L> {
    fn page(&mut self, core: &mut Core, query: &Query) -> Result<Page, Refusal> {
        self.page_at(core, query, now_ms())
    }

    fn act(&mut self, core: &mut Core, action: &Action) -> Result<Done, Refusal> {
        let live = &mut self.live;
        match action {
            Action::Answer { notification, reply } => answer::answer(core, live, notification, reply, now_ms()),
            Action::ArchiveProject { project } => lifecycle::archive(core, &mut self.list, live, project),
            Action::ReturnProject { project } => lifecycle::return_back(core, project),
            Action::SwitchSystem { project, system } => lifecycle::switch(core, project, system),
            Action::WithdrawDevice { device } => deviceactions::withdraw(core, &mut self.list, live, device),
            Action::ReconnectDevice { device } => deviceactions::reconnect(core, live, device, now_ms()),
            Action::ConnectEnvironment { name } => deviceactions::connect_env(core, name),
            Action::DisconnectEnvironment { name } => deviceactions::disconnect_env(core, name),
            Action::ArchiveSystem { name } => systemactions::archive(core, name),
            Action::CopySystem {
                source,
                name,
                owner_word,
            } => systemactions::copy(core, source, name, owner_word.as_deref()),
            Action::CreateProject { project } => create::create(core, live, project),
            Action::CreateFolder { device, path } => live.create_folder(device, path).map(|()| Done { seq: None }),
            Action::SetSetting { key, value } => tuisettings::set(core, key, value),
            Action::AnswerStep {
                project,
                step,
                target,
                reply,
            } => {
                let parsed = serde_json::from_value(serde_json::Value::String(step.clone()))
                    .map_err(|_| Refusal::Refused(format!("unknown step {step}")))?;
                stepword::answer_step(core, project, parsed, target, reply, now_ms())
            }
        }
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

    fn put(core: &mut Core, kind: &str, device: Option<&str>, data: serde_json::Value) -> R {
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who, "device": device, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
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
        put(&mut core, "device_retired", Some("d1"), json!({}))?;
        let item = json!({"id": "i1", "project": "p", "kind": "version_release", "title": "t", "options": ["a"], "recommended": 0});
        put(&mut core, "inbox_item_added", None, item)?;
        let processes = backend.page_at(&core, &Query::Processes, 0);
        assert!(matches!(processes, Ok(Page::Processes(p)) if p.machines.len() == 1));
        let settings = backend.page_at(
            &core,
            &Query::ProjectSettings {
                project: "p".to_string(),
            },
            0,
        );
        assert!(matches!(settings, Ok(Page::ProjectSettings(s)) if !s.archived));
        let notes = backend.page_at(&core, &Query::Notifications, 0);
        assert!(matches!(notes, Ok(Page::Notifications(n)) if n.len() == 1));
        Ok(())
    }

    #[test]
    fn an_archive_of_a_system_through_act_reaches_the_journal() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-sys-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = kapel_env::package::Package {
            version: kapel_env::package::Version(1),
            elements: vec![],
            docs: vec![],
        };
        let system = kapel_system::system::System {
            name: "web".into(),
            logic: "l".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "t".into(),
            package,
        };
        let who = kapel_journal::Who {
            role: kapel_model::Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = kapel_system::record::Author::new(who).map_err(|e| format!("{e:?}"))?;
        let actor = kapel_env::change::Actor::Center;
        let asked = kapel_wire::systemword::Asked {
            project: "kapel",
            actor: &actor,
            author: &author,
        };
        kapel_wire::systemword::create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let before = core.events_after(0).len();
        let mut backend = Backend::new(NoLive);
        let action = Action::ArchiveSystem {
            name: "web".to_string(),
        };
        let done = backend.act(&mut core, &action);
        assert!(matches!(done, Ok(Done { seq: Some(_) })), "{done:?}");
        assert_eq!(core.events_after(0).len(), before + 1);
        Ok(())
    }

    #[test]
    fn a_step_word_reaches_the_journal_and_an_unknown_step_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-backend-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut backend = Backend::new(NoLive);
        let step = |step: &str| Action::AnswerStep {
            project: "p".into(),
            step: step.into(),
            target: "stack".into(),
            reply: kapel_link::Reply::Yes { text: "yes".into() },
        };
        let before = core.events_after(0).len();
        let done = backend.act(&mut core, &step("stack"));
        assert!(matches!(done, Ok(Done { seq: Some(_) })), "{done:?}");
        assert_eq!(core.events_after(0).len(), before + 1);
        let refused = backend.act(&mut core, &step("nonsense"));
        assert!(
            matches!(&refused, Err(Refusal::Refused(m)) if m.contains("nonsense")),
            "{refused:?}"
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
