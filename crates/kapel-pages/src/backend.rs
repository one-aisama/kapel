//! The page backend: the first page queries answered from the journal and the Live hook (R-120, R-125, R-127).

use crate::live::{Job, Live};
use crate::{
    answer, attemptpage, card, connect, connectionactions, conversationpage, create, declared, deviceactions, envpage,
    helpaction, jobs, journalpage, lifecycle, limits, mergepage, metrics, networked, newdefaults, notices, ownerword,
    planoutcome, projects, remarkaction, runpage, sessionactions, stall, stepword, structure, systemactions,
    systempage, tree, tuisettings, untested, usageaction, versions, viewaction, violationaction, withdrawunit,
};
use kapel_core::core::Core;
use kapel_core::pages::{ActLater, Later, Pages, Refusal};
use kapel_device::DeviceId;
use kapel_env::declared::Fact;
use kapel_journal::Recorded;
use kapel_link::{
    Action, ConnectionRow, CoverageGap, CoveragePage, DeviceRow, Done, Health, Machine, NewProject, NotificationKind,
    Page, Processes, ProjectInfo, ProjectSessions, ProjectSettings, Query,
};
use kapel_plan::PlanFile;
use kapel_project::{archive, connections::project_connections, projectsystem, registry::registry};
use kapel_runs::list::RunList;
use kapel_system::connection::{Connection, Connections};
use kapel_wire::centerplan::with_cuts;
use kapel_wire::declaredfacts::project_facts;
use kapel_wire::deviceplaces::places_set;
use kapel_wire::outcomeview::with_outcomes;
use kapel_wire::planrebuild::from_journal;
use kapel_wire::planview;
use kapel_wire::reqtopics::gap_topics;
use kapel_wire::reqtrace::table_of;
use kapel_wire::systemword::systems_from_journal;
use std::collections::BTreeSet;

/// Answers the page queries of the client link.
pub struct Backend<L: Live> {
    pub live: L,
    pub list: RunList,
}

fn machine(row: DeviceRow, events: &[Recorded]) -> Machine {
    let id = DeviceId::new(row.id.as_str()).ok();
    let places = id.and_then(|id| places_set(events, &id));
    Machine {
        name: row.id,
        state: row.state,
        busy: None,
        places,
        memory_used_mb: None,
        memory_total_mb: None,
        cpu_percent: None,
    }
}

/// The connections the project lists, the primary first; every environment while it has no listing (R-140).
fn settings_connections(events: &[Recorded], project: &str) -> Vec<ConnectionRow> {
    let Some(listing) = project_connections(project, events) else {
        return connect::connections(events);
    };
    let usable = create::choices(events).connections;
    let added = Connections::from_events(events);
    let row = |name: &str| {
        let found = usable.iter().find(|row| row.name == name).cloned();
        // The choices leave out a connection only while its harness is not connected.
        found.unwrap_or_else(|| {
            let record = added.list().iter().find(|c| c.name == name);
            let (model, effort) = connect::chosen(events, name);
            let of = |field: fn(&Connection) -> &String| record.map(field).cloned().unwrap_or_default();
            ConnectionRow {
                name: name.to_string(),
                connected: false,
                projects: vec![project.to_string()],
                open_sessions: 0,
                harness: of(|c| &c.harness),
                device: of(|c| &c.device),
                login: of(|c| &c.login),
                model,
                effort,
            }
        })
    };
    listing.order().into_iter().map(row).collect()
}

/// The plan as the journal changes it (R-031). The pages have no requirements document: a parent the plan
/// names that is no item, version or remark counts as a known requirement.
fn viewed(plan: &PlanFile, events: &[Recorded], project: &str) -> PlanFile {
    let all = with_cuts(&with_outcomes(plan, events, project), events, project).items;
    let named = all.iter().flat_map(|item| &item.parent);
    let named = named.filter(|id| !id.contains(':') && !all.iter().any(|item| item.id == **id));
    let requirements: Vec<String> = named.cloned().collect();
    planview::view(plan, events, project, &requirements).plan
}

/// Every registered project by name, with empty lists for the outside lines to join.
fn unlisted_sessions(events: &[Recorded]) -> Vec<ProjectSessions> {
    let names: BTreeSet<String> = registry(events).into_iter().map(|reg| reg.card.name).collect();
    let empty = |project| ProjectSessions {
        project,
        active: Vec::new(),
        finished: Vec::new(),
        outside: Vec::new(),
    };
    names.into_iter().map(empty).collect()
}

pub(crate) fn registered(events: &[Recorded], project: &str) -> bool {
    registry(events).iter().any(|reg| reg.card.name == project)
}

impl<L: Live> Backend<L> {
    /// The declared languages of the project whose types its system does not check (R-146).
    fn unchecked_types(&mut self, events: &[Recorded], project: &str) -> Vec<String> {
        let Some(file) = self.live.local_project(project) else {
            return Vec::new();
        };
        let signs = crate::typescover::system_signs(project, events);
        crate::typescover::types_not_checked(&file.languages, &signs, &file.type_signs)
    }

    pub fn new(live: L) -> Self {
        Backend {
            live,
            list: RunList::default(),
        }
    }

    fn with_outside(&mut self, events: &[Recorded], mut sessions: ProjectSessions) -> ProjectSessions {
        sessions.outside = self.live.outside(events, &sessions.project);
        sessions
    }

    fn with_outside_job(&mut self, events: &[Recorded], mut sessions: ProjectSessions) -> Option<Job<ProjectSessions>> {
        let job = self.live.outside_job(events, &sessions.project)?;
        Some(Box::new(move || {
            sessions.outside = job();
            sessions
        }))
    }

    /// Records the project at once; only the start of its creation session may wait for a job of the hook.
    fn create_later(&mut self, core: &mut Core, new: &NewProject) -> ActLater {
        if let Err(refusal) = self.live.folder_fit(new) {
            return ready(Err(refusal));
        }
        let seq = match create::record(core, new) {
            Ok(seq) => seq,
            Err(refusal) => return ready(Err(refusal)),
        };
        let Some(job) = self.live.creation_job(core.events_after(0), new) else {
            let started = self.live.start_creation_session(core, new);
            return ready(create::finish(core, &new.name, seq, started));
        };
        let name = new.name.clone();
        Box::new(move || {
            let end = job();
            Box::new(move |core: &mut Core| {
                let started = end(core);
                create::finish(core, &name, seq, started)
            })
        })
    }

    /// The slow rest of the page `q`; `None` when `page_at` answers it.
    pub fn later_at(&mut self, core: &Core, q: &Query) -> Option<Later> {
        let events = core.events_after(0);
        match q {
            Query::Folders { device, path } => {
                let job = self.live.folders_job(device, path)?;
                Some(Box::new(move || job().map(Page::Folders)))
            }
            Query::CheckDevice { draft } => {
                // A refused draft gets no job: `page_at` answers the refusal.
                connect::filled(draft).ok()?;
                let job = self.live.check_device_job(draft)?;
                Some(Box::new(move || job().map(Page::DeviceCheck)))
            }
            Query::OutsideSessions => {
                let all = unlisted_sessions(events).into_iter();
                let jobs = all.map(|s| self.with_outside_job(events, s));
                let jobs: Vec<_> = jobs.collect::<Option<_>>()?;
                Some(Box::new(move || {
                    Ok(Page::Sessions(jobs.into_iter().map(|job| job()).collect()))
                }))
            }
            _ => None,
        }
    }

    pub fn page_at(&mut self, core: &Core, q: &Query, now_ms: u64) -> Result<Page, Refusal> {
        let events = core.events_after(0);
        let project = match q {
            Query::ProjectState { project }
            | Query::ProjectSessions { project }
            | Query::ProjectStructure { project }
            | Query::ProjectJobs { project }
            | Query::ProjectInfo { project }
            | Query::ProjectSettings { project }
            | Query::ProjectMetrics { project }
            | Query::ProjectLimits { project }
            | Query::ProjectMerge { project }
            | Query::ProjectEnvironment { project }
            | Query::ProjectVersions { project }
            | Query::ProjectCoverage { project }
            | Query::ProjectAttempt { project, .. }
            | Query::ProjectRun { project, .. }
            | Query::Norms { project }
            | Query::ConnectionRecords { project }
            | Query::NewSessionDefaults { project } => Some(project.as_str()),
            Query::Journal { project, .. } => project.as_deref(),
            _ => None,
        };
        if let Some(name) = project
            && !registered(events, name)
        {
            return Err(Refusal::Refused(format!("no project {name}")));
        }
        Ok(match (q, project) {
            (Query::Projects, _) => Page::Projects(projects::project_rows(events, now_ms)),
            (Query::ProjectState { .. }, Some(p)) => Page::ProjectState(card::project_state(events, p, now_ms)),
            (Query::ProjectSessions { .. }, Some(p)) => {
                Page::ProjectSessions(tree::project_sessions(events, p, now_ms))
            }
            (Query::ProjectStructure { .. }, Some(p)) => {
                // Without a live plan the journal's own records of it are the plan (R-031).
                let plan = self.live.plan(p).or_else(|| from_journal(events, p));
                let plan = plan.ok_or_else(|| Refusal::Unavailable("no plan for this project".to_string()))?;
                Page::ProjectStructure(structure::structure(&viewed(&plan, events, p), p, events))
            }
            (Query::ProjectJobs { .. }, Some(p)) => Page::ProjectJobs(jobs::jobs(events, Some(p))),
            (Query::ProjectInfo { .. }, Some(p)) => Page::ProjectInfo(ProjectInfo {
                repository: self.live.repository(p),
                ..card::project_info(events, p, now_ms)
            }),
            (Query::ProjectSettings { .. }, Some(p)) => {
                let systems = connect::systems(events).map_err(Refusal::Refused)?;
                Page::ProjectSettings(ProjectSettings {
                    archived: archive::archived(p, events),
                    networked: project_facts(events, p).contains(&Fact::Networked),
                    system: projectsystem::current_system(p, events),
                    systems: systems.into_iter().filter(|s| !s.archived).map(|s| s.name).collect(),
                    connections: settings_connections(events, p),
                    types_not_checked: self.unchecked_types(events, p),
                })
            }
            (Query::ProjectMetrics { .. }, Some(p)) => {
                let rules = self.live.rules(p);
                let mut lines = metrics::lines(events, p, now_ms, &rules)?;
                // A table that cannot be built leaves its line not checked.
                if let Some((requirements, files)) = self.live.main_texts(p)
                    && let Ok(Some(table)) = table_of(events, p, &requirements, &files)
                {
                    metrics::fill_untested(&mut lines, &table);
                }
                Page::ProjectMetrics(lines)
            }
            (Query::ProjectVersions { .. }, Some(p)) => {
                let page = versions::page(events, p).map_err(|e| Refusal::Refused(e.to_string()))?;
                Page::ProjectVersions(page)
            }
            (Query::ProjectCoverage { .. }, Some(p)) => Page::ProjectCoverage(coverage(events, &mut self.live, p)?),
            (Query::ProjectLimits { .. }, Some(p)) => Page::ProjectLimits(limits::rows(events, p)?),
            (Query::ProjectMerge { .. }, Some(p)) => Page::ProjectMerge(mergepage::section(core, p)),
            (Query::ProjectAttempt { unit, .. }, Some(p)) => {
                Page::ProjectAttempt(attemptpage::page(events, p, unit).map_err(Refusal::Refused)?)
            }
            (Query::ProjectRun { run, .. }, Some(p)) => {
                Page::ProjectRun(runpage::page(events, p, run).map_err(Refusal::Refused)?)
            }
            (Query::ProjectEnvironment { .. }, Some(p)) => {
                Page::ProjectEnvironment(envpage::section(events, p, &mut self.live))
            }
            (Query::Norms { .. }, Some(p)) => Page::Norms(declared::page(events, p)?),
            (Query::Journal { unit, before_seq, .. }, p) => {
                Page::Journal(journalpage::page(events, p, unit.as_deref(), *before_seq))
            }
            (Query::Sessions, _) => Page::Sessions(tree::all_sessions(events, now_ms)),
            (Query::OutsideSessions, _) => {
                let all = unlisted_sessions(events).into_iter();
                Page::Sessions(all.map(|s| self.with_outside(events, s)).collect())
            }
            (Query::Processes, _) => {
                let mut machines = self.live.machines(events);
                if machines.is_empty() {
                    let rows = connect::devices(events, &[]).into_iter();
                    machines = rows.map(|row| machine(row, events)).collect();
                }
                let all = jobs::jobs(events, None);
                Page::Processes(Processes {
                    machines,
                    active: all.active,
                    journal: all.journal,
                })
            }
            (Query::Devices, _) => {
                let cards = self.live.device_cards(events);
                Page::Devices(connect::devices(events, &cards))
            }
            (Query::CheckDevice { draft }, _) => {
                connect::filled(draft)?;
                Page::DeviceCheck(self.live.check_device(draft)?)
            }
            (Query::Connections, _) => Page::Connections(connect::connections(events)),
            (Query::ConnectionRecords { .. }, Some(p)) => {
                Page::ConnectionRecords(connect::connection_records(events, p))
            }
            (Query::Systems, _) => Page::Systems(connect::systems(events).map_err(Refusal::Refused)?),
            (Query::System { name }, _) => Page::System(systempage::page(events, name).map_err(Refusal::Refused)?),
            (Query::NewSessionDefaults { .. }, Some(p)) => {
                let found = newdefaults::defaults(events, p, now_ms);
                Page::NewSessionDefaults(self.live.session_defaults(p, found))
            }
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
            (Query::Conversation { session, before, limit }, _) => Page::Conversation(conversationpage::page(
                events,
                &mut self.live,
                session,
                *before,
                *limit,
            )?),
            (Query::Settings, _) => Page::Settings(tuisettings::rows(events)),
            (Query::Folders { device, path }, _) => Page::Folders(self.live.folders(device, path)?),
            (Query::Stall, _) => Page::Stall(stall::stall(events)),
            (Query::Health, _) => Page::Health(Health {
                journal_fault: core.journal_fault().map(str::to_string),
            }),
            _ => return Err(Refusal::Unavailable("not served yet".to_string())),
        })
    }
}

/// Asks the hook for a session on a system, after refusing what no session could work on (R-011, R-136).
fn start_system(
    core: &mut Core,
    live: &mut impl Live,
    system: Option<&str>,
    instruction: &str,
) -> Result<Done, Refusal> {
    if let Some(name) = system {
        let store = systems_from_journal(core.events_after(0)).map_err(|e| Refusal::Refused(e.to_string()))?;
        let entry = store.get(name);
        let entry = entry.ok_or_else(|| Refusal::Refused(format!("no system {name}")))?;
        if entry.is_archived() {
            return Err(Refusal::Refused(format!("system {name} is archived")));
        }
    } else if instruction.trim().is_empty() {
        return Err(Refusal::Refused("a new system needs an instruction".to_string()));
    }
    let seq = live.start_system_session(core, system, instruction)?;
    Ok(Done { seq: Some(seq) })
}

/// The texts of a new session action; `None` for any other action.
fn session_texts(action: &Action) -> Option<sessionactions::Texts<'_>> {
    let Action::NewSession {
        project,
        device,
        folder,
        role,
        model,
        effort,
        permissions,
        message,
    } = action
    else {
        return None;
    };
    Some(sessionactions::Texts {
        project,
        device,
        folder,
        role,
        model,
        effort,
        permissions,
        message,
    })
}

/// A slow action that is already answered.
pub(crate) fn ready(answer: Result<Done, Refusal>) -> ActLater {
    Box::new(move || Box::new(move |_: &mut Core| answer))
}

fn now_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl<L: Live> Pages for Backend<L> {
    fn page(&mut self, core: &mut Core, query: &Query) -> Result<Page, Refusal> {
        self.page_at(core, query, now_ms())
    }

    fn page_later(&mut self, core: &mut Core, query: &Query) -> Option<Later> {
        self.later_at(core, query)
    }

    fn act_later(&mut self, core: &mut Core, action: &Action) -> Option<ActLater> {
        if let Action::CreateProject { project } = action {
            return Some(self.create_later(core, project));
        }
        if let Some(texts) = session_texts(action) {
            return Some(sessionactions::start_later(core, &mut self.live, texts));
        }
        if let Action::ContinueSession { number, message } = action {
            return Some(sessionactions::resume_later(core, &mut self.live, number, message));
        }
        let Action::CreateFolder { device, path } = action else {
            return None;
        };
        let job = self.live.create_folder_job(device, path)?;
        Some(Box::new(move || {
            let made = job();
            Box::new(move |_: &mut Core| made.map(|()| Done { seq: None }))
        }))
    }

    fn act(&mut self, core: &mut Core, action: &Action) -> Result<Done, Refusal> {
        if matches!(action, Action::ArchiveProject { .. } | Action::WithdrawDevice { .. })
            && let Some(list) = self.live.runs(core.events_after(0))
        {
            self.list = list;
        }
        let live = &mut self.live;
        match action {
            Action::Answer { notification, reply } => answer::answer(core, live, notification, reply, now_ms()),
            Action::ArchiveProject { project } => lifecycle::archive(core, &mut self.list, live, project),
            Action::ReturnProject { project } => lifecycle::return_back(core, project),
            Action::SwitchSystem { project, system } => lifecycle::switch(core, project, system),
            Action::SetUsageAction { system, action } => usageaction::set(core, system, action),
            Action::MarkNotHelped { project, check, reason } => helpaction::mark(core, project, check, reason),
            Action::SetRoleModel {
                system,
                role,
                model,
                why,
            } => systempage::set_role_model(core, system, role, model, why, now_ms()),
            Action::ConnectDevice { draft } => {
                connect::filled(draft)?;
                let seq = live.connect_device(core, draft)?;
                Ok(Done { seq: Some(seq) })
            }
            Action::AdmitDevice { device, projects } => {
                live.admit_device(core, device, projects).map(|()| Done { seq: None })
            }
            Action::WithdrawDevice { device } => deviceactions::withdraw(core, &mut self.list, live, device),
            Action::ReconnectDevice { device } => deviceactions::reconnect(core, live, device, now_ms()),
            Action::SetDevicePlaces { device, places } => deviceactions::places(core, device, *places),
            Action::ConnectEnvironment { name } => deviceactions::connect_env(core, live, name),
            Action::DisconnectEnvironment { name } => deviceactions::disconnect_env(core, name),
            Action::AddConnection {
                name,
                harness,
                login,
                device,
            } => {
                let [name, harness, login, device] = [name, harness, login, device].map(String::clone);
                let connection = Connection {
                    name,
                    harness,
                    login,
                    device,
                };
                connectionactions::add(core, &connection)
            }
            Action::SetProjectConnections {
                project,
                connections,
                primary,
            } => connectionactions::set(core, project, connections, primary),
            Action::SetConnectionDir { connection, dir } => connectionactions::set_dir(core, live, connection, dir),
            Action::ArchiveSystem { name } => systemactions::archive(core, name),
            Action::CopySystem {
                source,
                name,
                owner_word,
            } => systemactions::copy(core, source, name, owner_word.as_deref()),
            Action::CreateProject { project } => create::create(core, live, project),
            Action::AddProject {
                folder,
                device,
                connection,
                system,
            } => {
                let seq = live.add_project(core, folder, device, connection, system)?;
                Ok(Done { seq: Some(seq) })
            }
            Action::StartSystemSession { system, instruction } => {
                start_system(core, live, system.as_deref(), instruction)
            }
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
            Action::SetLimit {
                project,
                name,
                value,
                why,
            } => limits::change(core, project, name, *value, why, now_ms()),
            Action::SetDeclared {
                project,
                name,
                value,
                why,
            } => declared::set(core, project, name, value, why, now_ms()),
            Action::SetNetworked { project, value } => networked::set(core, project, *value),
            Action::NewSession { .. } => {
                let texts = session_texts(action);
                let texts = texts.ok_or_else(|| Refusal::Unavailable("not served yet".to_string()))?;
                sessionactions::start(core, live, texts)
            }
            Action::ContinueSession { number, message } => sessionactions::resume(core, live, number, message),
            Action::SendMessage { session, text } => sessionactions::say(core, live, session, text),
            Action::SessionCommand { session, command, args } => {
                sessionactions::command(core, live, session, command, args)
            }
            Action::InterruptSession { session } => sessionactions::interrupt(core, live, session),
            Action::CloseSession { session } => sessionactions::close(core, live, session),
            Action::GiveWord {
                project,
                kind,
                target,
                reply,
            } => ownerword::give(core, project, kind, target, reply, now_ms()),
            Action::WithdrawUnit { project, unit, reason } => {
                // Without a live plan the journal's own records of it are the plan (R-031).
                let plan = live.plan(project);
                let plan = plan.or_else(|| from_journal(core.events_after(0), project));
                let plan = plan.ok_or_else(|| Refusal::Unavailable("no plan for this project".to_string()))?;
                let plan = with_cuts(&plan, core.events_after(0), project);
                let done = withdrawunit::withdraw(core, &plan, project, unit, reason)?;
                live.left_queue(project, std::slice::from_ref(unit));
                withdrawunit::close_open_sessions(live, core.events_after(0), project, unit);
                Ok(done)
            }
            Action::Remark { project, version, text } => {
                if !registered(core.events_after(0), project) {
                    return Err(Refusal::Refused(format!("no project {project}")));
                }
                let plan = live
                    .plan(project)
                    .or_else(|| from_journal(core.events_after(0), project));
                let plan = plan.ok_or_else(|| Refusal::Unavailable("no plan for this project".to_string()))?;
                remarkaction::remark(core, &plan, project, version.as_deref(), text)
            }
            Action::ReportViolation {
                project,
                rule,
                place,
                text,
            } => violationaction::report(core, live, project, rule, place, text),
            Action::ChangeView { project, text } => viewaction::change(core, project, text),
            Action::PlanItemOutcome {
                project,
                unit,
                outcome,
                reason,
                title,
            } => {
                let plan = live.plan(project);
                let plan = plan.or_else(|| from_journal(core.events_after(0), project));
                let plan = plan.ok_or_else(|| Refusal::Unavailable("no plan for this project".to_string()))?;
                let plan = with_cuts(&plan, core.events_after(0), project);
                planoutcome::give(core, &plan, project, unit, outcome, reason, title.as_deref(), now_ms())
            }
            Action::SetConnectionChoice {
                connection,
                model,
                effort,
            } => connectionactions::choose(core, connection, model.as_deref(), effort.as_deref()),
        }
    }
}

/// The topic gaps of the main branch requirements and the requirements no test names (R-148, R-149).
fn coverage(events: &[Recorded], live: &mut impl Live, project: &str) -> Result<CoveragePage, Refusal> {
    let texts = live.main_texts(project);
    let (requirements, files) =
        texts.ok_or_else(|| Refusal::Unavailable("no main branch files for this project".to_string()))?;
    let gaps = gap_topics(events, project, &requirements).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    let table = table_of(events, project, &requirements, &files).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    let shown = table.as_ref().map(untested::page);
    let traced = shown.is_some();
    let (untested, total, share_percent) = shown.map_or((Vec::new(), 0, 0), |s| (s.untested, s.total, s.share_percent));
    Ok(CoveragePage {
        gaps: gaps
            .into_iter()
            .map(|(topic, note)| CoverageGap { topic, note })
            .collect(),
        untested,
        total: u32::try_from(total).unwrap_or(u32::MAX),
        share_percent,
        traced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::NoLive;
    use kapel_env::change::Actor;
    use kapel_journal::{KAPEL_WIDE, Who};
    use kapel_link::{Folders, MetricFigure, MetricLine, StepState};
    use kapel_metrics::MetricId;
    use kapel_model::Role;
    use kapel_plan::ItemOutcome;
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunId, RunKind};
    use kapel_system::record::Author;
    use kapel_wire::itemoutcome::{OutcomeAsk, record};
    use kapel_wire::planjournal::record_plan_file;
    use kapel_wire::projectlife::switch_project_system;
    use kapel_wire::settingslog::settings_from_events;
    use kapel_wire::status::record_move_in;
    use kapel_wire::systemword::{Asked, create_system};
    use kapel_wire::word::words_from_events;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    fn register(core: &mut Core) -> R {
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": package});
        put(core, "project_registered", None, data)
    }

    /// The main branch: three requirements, a gap line and one test file naming two of them.
    struct MainBranch;

    impl Live for MainBranch {
        fn main_texts(&mut self, _project: &str) -> Option<(String, Vec<(String, String)>)> {
            let mut text = "Gap: performance: ask the owner\n".to_string();
            for number in 1..=3 {
                text += &format!("### R-00{number} Name\n- What: a\n- Check: test: a\n");
            }
            let file = ("a.rs".to_string(), "// covers: R-001\n// covers: R-002".to_string());
            Some((text, vec![file]))
        }
    }

    #[test]
    fn the_coverage_page_shows_the_gap_and_the_untested_requirement() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-coverage-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let setting = "name = 'req_characteristics'\ngroup = 'r'\ndomain = { values = ['off', 'on'] }\n\
                       default = 'on'\nreason = 'x'";
        let topics = "kind = 'topics'\n[[topic]]\nname = 'performance'\naliases = []";
        let mark = "kind = 'test_mark'\nlanguage = 'rust'\nextensions = ['rs']\nmarker = 'covers:'";
        let element = |id: &str, kind: &str, text: &str| json!({"id": id, "kind": kind, "class": "quality", "topic": "other", "enabled": true, "text": text});
        let elements = [
            element("req_characteristics", "setting", setting),
            element("topics", "data", topics),
            element("mark", "data", mark),
        ];
        let system = serde_json::from_value(json!({
            "name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t",
            "package": {"version": 1, "elements": elements, "docs": []},
        }))?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web").map_err(|e| format!("{e:?}"))?;
        let query = Query::ProjectCoverage { project: "p".into() };
        let page = Backend::new(MainBranch).page_at(&core, &query, 0);
        let expected = CoveragePage {
            gaps: vec![CoverageGap {
                topic: "performance".into(),
                note: "ask the owner".into(),
            }],
            untested: vec![3],
            total: 3,
            share_percent: 33,
            traced: true,
        };
        assert!(
            matches!(&page, Ok(Page::ProjectCoverage(p)) if *p == expected),
            "{page:?}"
        );
        let unknown = Backend::new(NoLive).page_at(&core, &query, 0);
        assert!(matches!(unknown, Err(Refusal::Unavailable(_))), "{unknown:?}");
        let query = Query::ProjectMetrics { project: "p".into() };
        let filled = Backend::new(MainBranch).page_at(&core, &query, 0);
        let bare = Backend::new(NoLive).page_at(&core, &query, 0);
        let (Ok(Page::ProjectMetrics(filled)), Ok(Page::ProjectMetrics(mut bare))) = (filled, bare) else {
            return Err("no metrics page".into());
        };
        let name = MetricId::UntestedRequirementShare.name();
        let line = bare.iter_mut().find(|l| l.name == name).ok_or("no line")?;
        let figures: Vec<_> = line.entries.iter().map(|e| e.figure.clone()).collect();
        assert_eq!(figures, [MetricFigure::NotChecked]);
        for entry in &mut line.entries {
            entry.figure = MetricFigure::Share { part: 1, whole: 3 };
        }
        assert_eq!(filled, bare);
        // The second record does not start from the value the first one left: no table can be built.
        let broken = json!({"level": "project", "name": "req_characteristics", "was": "on", "became": "off",
            "who": "center", "why": "again"});
        put(&mut core, "declared_setting_changed", None, broken.clone())?;
        put(&mut core, "declared_setting_changed", None, broken)?;
        let coverage = Query::ProjectCoverage { project: "p".into() };
        let refused = Backend::new(MainBranch).page_at(&core, &coverage, 0);
        assert!(matches!(refused, Err(Refusal::Unavailable(_))), "{refused:?}");
        let broken_table = Backend::new(MainBranch).page_at(&core, &query, 0);
        let bare = Backend::new(NoLive).page_at(&core, &query, 0);
        let (Ok(Page::ProjectMetrics(shown)), Ok(Page::ProjectMetrics(bare))) = (broken_table, bare) else {
            return Err("no metrics page".into());
        };
        assert_eq!(shown, bare);
        let line = shown.iter().find(|l| l.name == name).ok_or("no line")?;
        let figures: Vec<_> = line.entries.iter().map(|e| e.figure.clone()).collect();
        assert_eq!(figures, [MetricFigure::NotChecked]);
        Ok(())
    }

    #[test]
    fn the_metrics_of_a_project_come_from_its_own_and_the_kapel_wide_events() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-metrics-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let empty = metrics::lines(&[], "p", 0, &[]).map_err(|e| format!("{e:?}"))?;
        assert_eq!(empty.len(), MetricId::ALL.len());
        let no_data = |line: &MetricLine| line.entries.iter().all(|e| e.figure == MetricFigure::NoData);
        assert!(empty.iter().all(no_data), "{empty:?}");
        register(&mut core)?;
        for project in ["p", "other", KAPEL_WIDE] {
            let who = json!({"role": "program"});
            let event = json!({"seq": 0, "kind": "inbox_item_added", "project": project, "who": who});
            core.record(serde_json::from_value(event)?)?;
        }
        let query = Query::ProjectMetrics { project: "p".into() };
        let page = Backend::new(NoLive).page_at(&core, &query, 0);
        let Ok(Page::ProjectMetrics(lines)) = page else {
            return Err(format!("{page:?}").into());
        };
        let names: Vec<_> = lines.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, MetricId::ALL.map(MetricId::name));
        let appeals = lines.iter().find(|l| l.name == MetricId::OwnerAppeals.name());
        let figures: Option<Vec<_>> = appeals.map(|l| l.entries.iter().map(|e| e.figure.clone()).collect());
        assert_eq!(figures, Some(vec![MetricFigure::Number { milli: 2000 }]));
        Ok(())
    }

    #[test]
    fn a_corrupt_setting_record_makes_the_metrics_query_unavailable() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-metrics-bad-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let who = json!({"role": "program"});
        let data = json!({"name": "merge_window"});
        let event = json!({"seq": 0, "kind": "setting_changed", "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        let query = Query::ProjectMetrics { project: "p".into() };
        let page = Backend::new(NoLive).page_at(&core, &query, 0);
        assert!(matches!(page, Err(Refusal::Unavailable(_))), "{page:?}");
        Ok(())
    }

    #[test]
    fn a_registered_project_is_answered_and_an_unknown_one_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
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
        let merge = backend.page_at(&core, &Query::ProjectMerge { project: "p".into() }, 0);
        assert!(matches!(merge, Ok(Page::ProjectMerge(_))), "{merge:?}");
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
    fn the_attempt_page_of_a_unit_shows_its_runs_and_status_and_unknown_names_are_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-attempt-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        for (project, kind, unit, mut event) in [
            ("p", "run_queued", Some("U-1"), json!({"run": "1"})),
            ("p", "run_finished", Some("U-1"), json!({"run": "1", "outcome": "red"})),
            ("p", "run_queued", Some("U-1"), json!({"run": "2"})),
            ("p", "run_cancelled", None, json!({"run": "2"})),
            ("p", "run_queued", Some("U-2"), json!({"run": "3"})),
            ("p", "run_queued", Some("U-1"), json!({"run": "4"})),
            ("p", "run_started", None, json!({"run": "4"})),
            (KAPEL_WIDE, "run_returned", None, json!({"data": {"run": 4}})),
            ("p", "run_queued", None, json!({"run": "5", "data": {"unit": "U-1"}})),
            ("p", "run_started", None, json!({"run": "5"})),
            (
                "p",
                "status",
                Some("U-1"),
                json!({"data": {"status": "in_merge_queue"}}),
            ),
        ] {
            event["seq"] = 0.into();
            event["kind"] = kind.into();
            event["project"] = project.into();
            event["unit"] = unit.into();
            event["who"] = json!({"role": "program"});
            core.record(serde_json::from_value(event)?)?;
        }
        let mut backend = Backend::new(NoLive);
        let mut ask = |project: &str, unit: &str| {
            let (project, unit) = (project.into(), unit.into());
            backend.page_at(&core, &Query::ProjectAttempt { project, unit }, 0)
        };
        let page = ask("p", "U-1");
        let Ok(Page::ProjectAttempt(attempt)) = page else {
            return Err(format!("{page:?}").into());
        };
        let runs = attempt.runs.iter();
        let runs: Vec<_> = runs
            .map(|r| (r.id.as_str(), r.state.as_str(), r.outcome.as_deref()))
            .collect();
        let expected = [
            ("1", "finished", Some("red")),
            ("2", "cancelled", None),
            ("4", "queued", None),
            ("5", "running", None),
        ];
        assert_eq!(runs, expected);
        assert_eq!(attempt.status.as_deref(), Some("in merge queue"));
        assert_eq!(attempt.steps.last().map(|s| s.state), Some(StepState::Current));
        for (project, unit) in [("p", "U-9"), ("nope", "U-1")] {
            let refused = ask(project, unit);
            assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        }
        let mut run = |run: &str| {
            let (project, run) = ("p".into(), run.into());
            backend.page_at(&core, &Query::ProjectRun { project, run }, 0)
        };
        let served = run("5");
        assert!(
            matches!(&served, Ok(Page::ProjectRun(r)) if r.state == "running"),
            "{served:?}"
        );
        let refused = run("9");
        assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        Ok(())
    }

    #[test]
    fn the_places_set_through_act_are_journaled_and_shown_and_zero_is_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-places-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        put(&mut core, "device_added", Some("d1"), json!({}))?;
        let mut backend = Backend::new(NoLive);
        let set = |places| Action::SetDevicePlaces {
            device: "d1".into(),
            places,
        };
        let done = backend.act(&mut core, &set(3)).map_err(|e| format!("{e:?}"))?;
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!((last.kind.as_str(), Some(last.seq)), ("device_places_set", done.seq));
        let before = core.events_after(0).len();
        let zero = backend.act(&mut core, &set(0));
        assert!(matches!(zero, Err(Refusal::Refused(_))), "{zero:?}");
        assert_eq!(core.events_after(0).len(), before);
        let page = backend.page_at(&core, &Query::Processes, 0);
        assert!(
            matches!(&page, Ok(Page::Processes(p)) if p.machines.len() == 1 && p.machines[0].places == Some(3)),
            "{page:?}"
        );
        Ok(())
    }

    #[test]
    fn withdrawn_and_deferred_items_show_their_reason_and_an_overridden_one_its_new_title() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-held-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let mut text = "wave = 1\n".to_string();
        for id in ["P-1", "P-2", "P-3"] {
            text += &format!("[[item]]\nid = '{id}'\ntitle = 'Old {id}'\nparent = ['R-1']\nwave = 1\n");
        }
        text += "[[unit]]\nid = 'U-1'\nitem = 'P-1'\ntitle = 'T'\nfiles = []\nsize = 1\nwhat = 'w'\n";
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        record_plan_file(&mut core, "p", &plan)?;
        for (item, outcome, reason) in [
            ("P-1", ItemOutcome::Withdraw, "not needed"),
            ("P-2", ItemOutcome::Defer, "later"),
            ("P-3", ItemOutcome::Override, "reworded"),
        ] {
            let new_title = Some("New P-3");
            let ask = OutcomeAsk {
                item,
                outcome,
                reason,
                new_title,
            };
            record(&mut core, "p", &plan, &ask, Role::Center, "s-1").map_err(|e| format!("{e:?}"))?;
        }
        // The withdrawn item leaves the plan and is still shown.
        let mut left = plan.clone();
        left.items.remove(0);
        left.units.clear();
        record_plan_file(&mut core, "p", &left)?;
        let query = Query::ProjectStructure { project: "p".into() };
        let page = Backend::new(NoLive).page_at(&core, &query, 0);
        let Ok(Page::ProjectStructure(structure)) = page else {
            return Err(format!("{page:?}").into());
        };
        let parts = structure.parts.iter().map(|part| {
            let works = part.works.iter();
            let works: Vec<String> = works.map(|w| format!("{} {} {}", w.id, w.title, w.status)).collect();
            format!("{}: {}", part.name, works.join(", "))
        });
        let expected = [
            "Old P-2: P-2 Old P-2: later postponed",
            "New P-3: ",
            "Old P-1: P-1 Old P-1: not needed dropped",
        ];
        assert_eq!(parts.collect::<Vec<_>>(), expected);
        Ok(())
    }

    #[test]
    fn a_unit_is_withdrawn_on_the_journals_plan_without_a_live_one() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-withdraw-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let text = "wave=1\nunit=[{id='U-1',item='P-1',title='t',files=[],size=1,what='w'}]\n";
        let plan = kapel_plan::parse_plan(text).map_err(|e| format!("{e:?}"))?;
        record_plan_file(&mut core, "p", &plan)?;
        let proof = kapel_plan::MoveProof {
            merged: false,
            full_run_green: false,
        };
        let listed = kapel_model::UnitStatus::InList;
        record_move_in(&mut core, "p", "U-1", listed, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        let action = Action::WithdrawUnit {
            project: "p".into(),
            unit: "U-1".into(),
            reason: "no need".into(),
        };
        let done = Backend::new(NoLive).act(&mut core, &action);
        let done = done.map_err(|e| format!("{e:?}"))?;
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!((last.kind.as_str(), Some(last.seq)), ("plan_change", done.seq));
        let state = kapel_journal::State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(kapel_model::UnitStatus::Dropped));
        Ok(())
    }

    #[test]
    fn a_plan_item_outcome_through_act_is_recorded_shown_and_a_blank_reason_changes_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-outcome-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let mut text = "wave = 1\n".to_string();
        for n in [1, 2] {
            text += &format!("[[item]]\nid = 'P-{n}'\ntitle = 'Old {n}'\nparent = ['R-1']\nwave = 1\nview = true\n");
            text += &format!("[[unit]]\nid = 'U-{n}'\nitem = 'P-{n}'\ntitle = 'T'\nfiles = []\nsize = 1\nwhat = 'w'\n");
        }
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        record_plan_file(&mut core, "p", &plan)?;
        let ask = |unit: &str, outcome: &str, reason: &str, title: Option<&str>| Action::PlanItemOutcome {
            project: "p".into(),
            unit: unit.into(),
            outcome: outcome.into(),
            reason: reason.into(),
            title: title.map(Into::into),
        };
        let mut backend = Backend::new(NoLive);
        let before = core.events_after(0).len();
        let blank = backend.act(&mut core, &ask("U-1", "defer", "  ", None));
        assert!(matches!(blank, Err(Refusal::Refused(_))), "{blank:?}");
        assert_eq!(core.events_after(0).len(), before);
        backend
            .act(&mut core, &ask("U-1", "defer", "later", None))
            .map_err(|e| format!("{e:?}"))?;
        let new_title = Some("New 2");
        let over = ask("U-2", "override", "reworded", new_title);
        backend.act(&mut core, &over).map_err(|e| format!("{e:?}"))?;
        let kinds: Vec<_> = core.events_after(0)[before..]
            .iter()
            .map(|r| r.event().kind.clone())
            .collect();
        assert_eq!(kinds, ["owner_word", "item_outcome", "owner_word", "item_outcome"]);
        let query = Query::ProjectStructure { project: "p".into() };
        let page = backend.page_at(&core, &query, 0);
        let Ok(Page::ProjectStructure(structure)) = page else {
            return Err(format!("{page:?}").into());
        };
        let parts = structure.parts.iter().map(|part| {
            let works: Vec<String> = part.works.iter().map(|w| format!("{} {}", w.id, w.status)).collect();
            format!("{}: {}", part.name, works.join(", "))
        });
        let expected = ["Old 1: P-1 postponed", "New 2: U-2 in_list"];
        assert_eq!(parts.collect::<Vec<_>>(), expected);
        Ok(())
    }

    #[test]
    fn without_any_plan_the_structure_page_a_withdrawal_and_a_remark_are_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-noplan-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let before = core.events_after(0).len();
        let mut backend = Backend::new(NoLive);
        let query = Query::ProjectStructure { project: "p".into() };
        let withdraw = Action::WithdrawUnit {
            project: "p".into(),
            unit: "U-1".into(),
            reason: "no need".into(),
        };
        let remark = Action::Remark {
            project: "p".into(),
            version: None,
            text: "too slow".into(),
        };
        let refusals = [
            backend.page_at(&core, &query, 0).err(),
            backend.act(&mut core, &withdraw).err(),
            backend.act(&mut core, &remark).err(),
        ];
        for refused in refusals {
            assert!(
                matches!(&refused, Some(Refusal::Unavailable(m)) if m == "no plan for this project"),
                "{refused:?}"
            );
        }
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    /// Keeps the event numbers each device hook was handed.
    #[derive(Default)]
    struct Handed(Vec<Vec<u64>>);

    impl Live for Handed {
        fn machines(&mut self, events: &[Recorded]) -> Vec<Machine> {
            self.0.push(events.iter().map(|r| r.event().seq).collect());
            Vec::new()
        }

        fn device_cards(&mut self, events: &[Recorded]) -> Vec<kapel_device::DeviceCard> {
            self.0.push(events.iter().map(|r| r.event().seq).collect());
            Vec::new()
        }
    }

    #[test]
    fn the_device_hooks_are_handed_the_events_of_the_core() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-handed-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        put(&mut core, "device_retired", Some("d1"), json!({}))?;
        let all: Vec<_> = core.events_after(0).iter().map(|r| r.event().seq).collect();
        let mut backend = Backend::new(Handed::default());
        backend
            .page_at(&core, &Query::Processes, 0)
            .map_err(|e| format!("{e:?}"))?;
        for action in [
            Action::WithdrawDevice { device: "d1".into() },
            Action::ReconnectDevice { device: "d1".into() },
        ] {
            let refused = backend.act(&mut core, &action);
            assert!(matches!(refused, Err(Refusal::Unavailable(_))), "{refused:?}");
        }
        assert_eq!(backend.live.0, [all.clone(), all.clone(), all]);
        Ok(())
    }

    /// Gives a run list with waiting runs of the project `p`, run 2 pinned to the device `d1`.
    struct Runs;

    impl Live for Runs {
        fn runs(&mut self, _events: &[Recorded]) -> Option<RunList> {
            let mut list = RunList::default();
            for (id, device) in [(1, None), (2, Some("d1".to_owned()))] {
                list.enqueue(Run {
                    id: RunId(id),
                    project: ProjectId("p".to_owned()),
                    kind: RunKind::Short,
                    requirements: Requirements {
                        device,
                        ..Requirements::default()
                    },
                    enqueued_at: id,
                });
            }
            Some(list)
        }

        fn device_cards(&mut self, _events: &[Recorded]) -> Vec<kapel_device::DeviceCard> {
            let card = "[[device]]\nid = \"d1\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                        env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                        [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\ngit = \"2.50\"\n";
            kapel_device::parse_devices(card).unwrap_or_default()
        }
    }

    fn kinds(core: &Core) -> Vec<String> {
        core.events_after(0).iter().map(|r| r.event().kind.clone()).collect()
    }

    #[test]
    fn an_archive_cancels_the_waiting_runs_the_live_gives() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-runs-a-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let mut backend = Backend::new(Runs);
        let action = Action::ArchiveProject { project: "p".into() };
        backend.act(&mut core, &action).map_err(|e| format!("{e:?}"))?;
        let cancelled = kinds(&core).iter().filter(|k| *k == "run_cancelled").count();
        assert_eq!((cancelled, backend.list.runs().len()), (2, 0));
        Ok(())
    }

    #[test]
    fn a_withdraw_unpins_the_waiting_run_the_live_gives() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-runs-w-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        put(&mut core, "device_added", Some("d1"), json!({}))?;
        let mut backend = Backend::new(Runs);
        let action = Action::WithdrawDevice { device: "d1".into() };
        backend.act(&mut core, &action).map_err(|e| format!("{e:?}"))?;
        assert!(kinds(&core).contains(&"run_unpinned".to_owned()));
        assert!(backend.list.pinned_to("d1").is_empty());
        Ok(())
    }

    /// Names each outside session after the project and the number of events it was handed.
    struct Outsiders;

    impl Live for Outsiders {
        fn outside(&mut self, events: &[Recorded], project: &str) -> Vec<String> {
            vec![format!("{project}:{}", events.len())]
        }
    }

    #[test]
    fn the_outside_sessions_of_the_hook_appear_only_on_their_own_query() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-outside-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let data = json!({
            "number": "1", "device": "d", "folder": "f", "role": "center", "model": "m",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"},
        });
        put(&mut core, "session_created", None, data)?;
        let expected = [format!("p:{}", core.events_after(0).len())];
        let mut backend = Backend::new(Outsiders);
        let one = backend.page_at(&core, &Query::ProjectSessions { project: "p".into() }, 0);
        assert!(
            matches!(&one, Ok(Page::ProjectSessions(s)) if s.outside.is_empty()),
            "{one:?}"
        );
        let all = backend.page_at(&core, &Query::Sessions, 0);
        assert!(
            matches!(&all, Ok(Page::Sessions(s)) if s.len() == 1 && s[0].outside.is_empty()),
            "{all:?}"
        );
        let outside = backend.page_at(&core, &Query::OutsideSessions, 0);
        assert!(
            matches!(&outside, Ok(Page::Sessions(s)) if s.len() == 1 && s[0].outside == expected
                && s[0].active.is_empty() && s[0].finished.is_empty()),
            "{outside:?}"
        );
        Ok(())
    }

    /// Answers folders and outside sessions both at once and as jobs, creates folders only as jobs, and counts the jobs that ran.
    #[derive(Default)]
    struct Deferred(Arc<AtomicUsize>);

    fn listed(path: &str) -> Folders {
        Folders {
            path: path.to_string(),
            entries: vec!["src".to_string()],
        }
    }

    impl Live for Deferred {
        fn folders(&mut self, _device: &str, path: &str) -> Result<Folders, Refusal> {
            Ok(listed(path))
        }

        fn folders_job(&mut self, _device: &str, path: &str) -> Option<Job<Result<Folders, Refusal>>> {
            let (ran, folders) = (self.0.clone(), listed(path));
            Some(Box::new(move || {
                ran.fetch_add(1, Ordering::SeqCst);
                Ok(folders)
            }))
        }

        fn create_folder_job(&mut self, _device: &str, path: &str) -> Option<Job<Result<(), Refusal>>> {
            let (ran, taken) = (self.0.clone(), path == "/taken");
            Some(Box::new(move || {
                ran.fetch_add(1, Ordering::SeqCst);
                if taken {
                    return Err(Refusal::Refused("taken".to_string()));
                }
                Ok(())
            }))
        }

        fn outside(&mut self, _events: &[Recorded], project: &str) -> Vec<String> {
            vec![format!("out of {project}")]
        }

        fn outside_job(&mut self, events: &[Recorded], project: &str) -> Option<Job<Vec<String>>> {
            let (ran, names) = (self.0.clone(), self.outside(events, project));
            Some(Box::new(move || {
                ran.fetch_add(1, Ordering::SeqCst);
                names
            }))
        }
    }

    #[test]
    fn the_later_page_runs_the_jobs_and_equals_the_page_answered_at_once() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-later-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let card = json!({"number": 2, "name": "q", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let event =
            json!({"seq": 0, "kind": "project_registered", "project": "q", "who": {"role": "program"}, "data": data});
        core.record(serde_json::from_value(event)?)?;
        for (project, number) in [("p", "1"), ("q", "2")] {
            let data = json!({
                "number": number, "device": "d", "folder": "f", "role": "center", "model": "m",
                "effort": "low", "permissions": "default", "variant": "executor",
                "system": {"name": "web", "package_version": "1"},
            });
            let who = json!({"role": "center", "session": number});
            let event = json!({"seq": 0, "kind": "session_created", "project": project, "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
        }
        let mut backend = Backend::new(Deferred::default());
        let folders = Query::Folders {
            device: "d".into(),
            path: "/x".into(),
        };
        let one = Query::ProjectSessions { project: "p".into() };
        for (query, jobs) in [(folders.clone(), 1), (Query::OutsideSessions, 2)] {
            let expected = backend.page_at(&core, &query, 5);
            assert!(expected.is_ok(), "{expected:?}");
            let before = backend.live.0.load(Ordering::SeqCst);
            let later = backend.later_at(&core, &query).ok_or("no later page")?;
            assert_eq!(backend.live.0.load(Ordering::SeqCst), before);
            assert_eq!(later(), expected);
            assert_eq!(backend.live.0.load(Ordering::SeqCst), before + jobs);
        }
        assert!(backend.page_later(&mut core, &folders).is_some());
        for query in [one, Query::Sessions] {
            assert!(backend.page_later(&mut core, &query).is_none());
        }
        assert!(backend.page_later(&mut core, &Query::Projects).is_none());
        for query in [folders, Query::OutsideSessions] {
            assert!(Backend::new(NoLive).page_later(&mut core, &query).is_none());
        }
        Ok(())
    }

    #[test]
    fn a_folder_is_created_by_the_job_of_the_hook_after_act_later() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-folder-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut backend = Backend::new(Deferred::default());
        let create = |path: &str| Action::CreateFolder {
            device: "d".into(),
            path: path.into(),
        };
        let made = Ok(Done { seq: None });
        let taken = Err(Refusal::Refused("taken".to_string()));
        for (path, expected, jobs) in [("/new", made, 1), ("/taken", taken, 2)] {
            let slow = backend.act_later(&mut core, &create(path)).ok_or("no slow action")?;
            assert_eq!(backend.live.0.load(Ordering::SeqCst), jobs - 1);
            assert_eq!(slow()(&mut core), expected);
            assert_eq!(backend.live.0.load(Ordering::SeqCst), jobs);
        }
        assert!(Backend::new(NoLive).act_later(&mut core, &create("/new")).is_none());
        Ok(())
    }

    /// Counts the rechecks of the local device.
    #[derive(Default)]
    struct Rechecks(usize);

    impl Live for Rechecks {
        fn recheck_local(&mut self, _core: &mut Core) {
            self.0 += 1;
        }
    }

    #[test]
    fn each_connect_of_an_environment_rechecks_the_local_device_once_even_when_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-recheck-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut backend = Backend::new(Rechecks::default());
        for (name, calls) in [("claude_code", 1), ("no_such_environment", 2)] {
            let done = backend.act(&mut core, &Action::ConnectEnvironment { name: name.into() });
            assert_eq!(backend.live.0, calls, "{done:?}");
        }
        Ok(())
    }

    /// Keeps the words of each project it was asked to add, and refuses it.
    #[derive(Default)]
    struct Added(Vec<[String; 4]>);

    impl Live for Added {
        fn add_project(
            &mut self,
            _core: &mut Core,
            folder: &str,
            device: &str,
            connection: &str,
            system: &str,
        ) -> Result<u64, Refusal> {
            self.0.push([folder, device, connection, system].map(str::to_string));
            Err(Refusal::Refused("no repository".to_string()))
        }
    }

    #[test]
    fn an_added_project_reaches_the_hook_and_its_refusal_comes_back() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-add-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut backend = Backend::new(Added::default());
        let add = Action::AddProject {
            folder: "f".into(),
            device: "d".into(),
            connection: "c".into(),
            system: "s".into(),
        };
        let refused = Err(Refusal::Refused("no repository".to_string()));
        assert_eq!(backend.act(&mut core, &add), refused);
        assert_eq!(backend.live.0, [["f", "d", "c", "s"].map(str::to_string)]);
        let unserved = Backend::new(NoLive).act(&mut core, &add);
        assert!(matches!(unserved, Err(Refusal::Unavailable(_))), "{unserved:?}");
        Ok(())
    }

    /// Keeps each system session it was asked to start.
    #[derive(Default)]
    struct Started(Vec<(Option<String>, String)>);

    impl Live for Started {
        fn start_system_session(
            &mut self,
            _core: &mut Core,
            system: Option<&str>,
            instruction: &str,
        ) -> Result<u64, Refusal> {
            self.0.push((system.map(str::to_string), instruction.to_string()));
            Ok(41)
        }
    }

    #[test]
    fn an_archive_of_a_system_through_act_reaches_the_journal_and_ends_its_sessions() -> R {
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
        let mut backend = Backend::new(Started::default());
        let start = |system: Option<&str>, instruction: &str| Action::StartSystemSession {
            system: system.map(str::to_string),
            instruction: instruction.into(),
        };
        for (system, instruction) in [(None, "make one"), (Some("web"), "")] {
            let started = backend.act(&mut core, &start(system, instruction));
            assert_eq!(started, Ok(Done { seq: Some(41) }));
        }
        let unserved = Backend::new(NoLive).act(&mut core, &start(None, "make one"));
        assert!(matches!(unserved, Err(Refusal::Unavailable(_))), "{unserved:?}");
        let action = Action::ArchiveSystem {
            name: "web".to_string(),
        };
        let done = backend.act(&mut core, &action);
        assert!(matches!(done, Ok(Done { seq: Some(_) })), "{done:?}");
        assert_eq!(core.events_after(0).len(), before + 1);
        for (system, instruction) in [(None, " \n"), (Some("nope"), "change"), (Some("web"), "change")] {
            let refused = backend.act(&mut core, &start(system, instruction));
            assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        }
        let arrived = [(None, "make one".to_string()), (Some("web".to_string()), String::new())];
        assert_eq!(backend.live.0, arrived);
        Ok(())
    }

    #[test]
    fn a_networked_fact_reaches_the_journal_through_act() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-backend-networked-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        register(&mut core)?;
        let mut backend = Backend::new(NoLive);
        let set = |project: &str| Action::SetNetworked {
            project: project.into(),
            value: true,
        };
        let done = backend.act(&mut core, &set("p"));
        assert!(matches!(done, Ok(Done { seq: Some(_) })), "{done:?}");
        let facts = kapel_wire::declaredfacts::project_facts(core.events_after(0), "p");
        assert_eq!(
            facts,
            [kapel_env::declared::Fact::New, kapel_env::declared::Fact::Networked]
        );
        assert!(backend.act(&mut core, &set("nope")).is_err());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// Knows the project file of "p": Rust declared and no type signs.
    struct Declares;

    impl Live for Declares {
        fn local_project(&mut self, _project: &str) -> Option<kapel_project::localproject::LocalProject> {
            let head = "name = \"p\"\nplan = \"a\"\nrequirements = \"b\"\nmain_branch = \"main\"\n";
            let keys =
                "units_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\nlanguages = [\"rust\"]\n";
            let role = "model = \"m\"\neffort = \"medium\"\n";
            let text = format!("{head}{keys}[roles.executor]\n{role}[roles.reviewer]\n{role}");
            kapel_project::localproject::parse_project(&text).ok()
        }
    }

    #[test]
    fn the_settings_page_names_a_declared_language_without_type_signs() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-types-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let query = Query::ProjectSettings { project: "p".into() };
        let page = Backend::new(Declares).page_at(&core, &query, 0);
        let Ok(Page::ProjectSettings(settings)) = page else {
            return Err(format!("{page:?}").into());
        };
        assert_eq!(settings.types_not_checked, vec!["rust".to_owned()]);
        Ok(())
    }

    #[test]
    fn the_settings_page_shows_the_networked_fact_as_it_is_declared() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-netpage-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let mut backend = Backend::new(NoLive);
        let shown = |core: &Core, backend: &mut Backend<NoLive>| -> Result<bool, String> {
            let page = backend.page_at(core, &Query::ProjectSettings { project: "p".into() }, 0);
            let Ok(Page::ProjectSettings(settings)) = page else {
                return Err(format!("{page:?}"));
            };
            Ok(settings.networked)
        };
        assert!(!shown(&core, &mut backend)?);
        for value in [true, false] {
            let action = Action::SetNetworked {
                project: "p".into(),
                value,
            };
            let done = backend.act(&mut core, &action);
            assert!(matches!(done, Ok(Done { seq: Some(_) })), "{done:?}");
            assert_eq!(shown(&core, &mut backend)?, value);
        }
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

    #[test]
    fn a_connection_choice_through_act_shows_on_both_pages_and_a_bad_effort_changes_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-choice-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        core.record(kapel_system::connection::added_event(&Connection {
            name: "a".into(),
            harness: "claude_code".into(),
            login: "a".into(),
            device: "d1".into(),
        }))?;
        let mut backend = Backend::new(NoLive);
        let set = Action::SetProjectConnections {
            project: "p".into(),
            connections: vec!["a".into()],
            primary: "a".into(),
        };
        let set = backend.act(&mut core, &set);
        assert!(set.is_ok(), "{set:?}");
        let choice = |name: &str, model: &str, effort: &str| Action::SetConnectionChoice {
            connection: name.into(),
            model: Some(model.into()),
            effort: Some(effort.into()),
        };
        for name in ["a", "claude_code"] {
            let done = backend.act(&mut core, &choice(name, "opus", "high"));
            assert!(matches!(done, Ok(Done { seq: Some(_) })), "{done:?}");
        }
        let shown = |core: &Core, backend: &mut Backend<NoLive>| -> Result<Vec<(String, String)>, String> {
            let settings = backend.page_at(core, &Query::ProjectSettings { project: "p".into() }, 0);
            let Ok(Page::ProjectSettings(settings)) = settings else {
                return Err(format!("{settings:?}"));
            };
            let page = backend.page_at(core, &Query::Connections, 0);
            let Ok(Page::Connections(rows)) = page else {
                return Err(format!("{page:?}"));
            };
            let settings = settings.connections.iter().filter(|r| r.name == "a");
            let rows = rows.iter().filter(|r| r.name == "claude_code");
            let both = settings
                .map(|r| (r.model.clone(), r.effort.clone()))
                .chain(rows.map(|r| (r.model.clone(), r.effort.clone())));
            Ok(both.collect())
        };
        let expected = vec![("opus".to_string(), "high".to_string()); 2];
        assert_eq!(shown(&core, &mut backend)?, expected);
        let before = core.events_after(0).len();
        let refused = backend.act(&mut core, &choice("claude_code", "other", "extreme"));
        assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        assert_eq!(core.events_after(0).len(), before);
        assert_eq!(shown(&core, &mut backend)?, expected);
        Ok(())
    }

    fn give_word(core: &mut Core, kind: &str, target: &str, reply: kapel_link::Reply) -> Result<Done, Refusal> {
        let action = Action::GiveWord {
            project: "p".into(),
            kind: kind.into(),
            target: target.into(),
            reply,
        };
        Backend::new(NoLive).act(core, &action)
    }

    fn yes() -> kapel_link::Reply {
        kapel_link::Reply::Yes { text: "yes".into() }
    }

    #[test]
    fn each_of_the_four_kinds_is_recorded_and_the_weight_setting_changes() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-word-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        for kind in ownerword::KINDS {
            give_word(&mut core, kind.machine_name(), "3", yes()).map_err(|e| format!("{e:?}"))?;
        }
        drop(core);
        let core = Core::open(&dir.0.join("j.jsonl"))?;
        let words = words_from_events(core.events_after(0));
        assert_eq!(words.iter().map(|w| w.kind).collect::<Vec<_>>(), ownerword::KINDS);
        for word in words {
            assert_eq!((word.text.as_str(), word.subject.project.as_str()), ("yes", "p"));
            assert_eq!(word.subject.target, "3");
            assert!(word.at_ms > 0);
        }
        let settings = settings_from_events(core.events_after(0), "p")?;
        assert_eq!(settings.get("project_weight_p"), Some(3));
        Ok(())
    }

    #[test]
    fn a_version_word_and_a_bad_weight_record_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-badword-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        let before = core.events_after(0).len();
        let no = kapel_link::Reply::No { reason: "no".into() };
        for (kind, target, reply) in [
            ("version", "v1", yes()),
            ("project_weight", "0", yes()),
            ("project_weight", "1.5", yes()),
            ("project_weight", "3", no),
            // The weight a project already has: the setting refuses it inside the batch.
            ("project_weight", "1", yes()),
        ] {
            let refused = give_word(&mut core, kind, target, reply);
            assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    /// A stand-in that keeps what `admit_device` is asked and refuses a device named `none`.
    type Admitted = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<String>)>>>;

    struct Admit(Admitted);

    impl Live for Admit {
        fn admit_device(&mut self, _core: &mut Core, device: &str, projects: &[String]) -> Result<(), Refusal> {
            if device == "none" {
                return Err(Refusal::Refused("unknown device".to_string()));
            }
            self.0
                .lock()
                .map_err(|e| Refusal::Refused(e.to_string()))?
                .push((device.to_string(), projects.to_vec()));
            Ok(())
        }
    }

    #[test]
    fn admit_device_reaches_the_hook_with_its_fields_and_a_refusal_comes_back() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-admit-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut backend = Backend::new(Admit(seen.clone()));
        let admit = |device: &str| Action::AdmitDevice {
            device: device.into(),
            projects: vec!["p1".into(), "p2".into()],
        };
        let done = backend.act(&mut core, &admit("d1"));
        assert!(done.is_ok_and(|done| done.seq.is_none()));
        assert_eq!(
            *seen.lock().map_err(|e| e.to_string())?,
            [("d1".to_string(), vec!["p1".to_string(), "p2".to_string()])]
        );
        assert!(matches!(
            backend.act(&mut core, &admit("none")),
            Err(Refusal::Refused(_))
        ));
        let none = Backend::new(NoLive).act(&mut core, &admit("d1"));
        assert!(matches!(none, Err(Refusal::Unavailable(_))), "{none:?}");
        Ok(())
    }

    #[test]
    fn the_stall_page_names_the_blocked_file_and_is_empty_while_a_unit_runs() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-backend-stall-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register(&mut core)?;
        put(&mut core, "merge_blocked", None, json!({"files": ["a.rs"]}))?;
        let page = Backend::new(NoLive).page_at(&core, &Query::Stall, 0);
        let Ok(Page::Stall(Some(stall))) = page else {
            return Err(format!("{page:?}").into());
        };
        assert_eq!(stall.held.len(), 1);
        assert_eq!(stall.held[0].files, ["a.rs"]);
        put(
            &mut core,
            kapel_journal::state::STATUS_KIND,
            None,
            json!({"status": "running"}),
        )?;
        let page = Backend::new(NoLive).page_at(&core, &Query::Stall, 0);
        assert!(matches!(page, Ok(Page::Stall(None))), "{page:?}");
        Ok(())
    }
}
