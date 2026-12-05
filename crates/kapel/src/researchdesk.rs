//! The research desk: keeps the open researches and records their reports (R-016).

use std::collections::HashMap;

use crate::centerlaunch::{CenterParts, launch_research};
use crate::sessionnumbers::next_name;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::{UsageDecision, UsageReading, decide};
use kapel_sessions::{Registry, SessionRecord, created_event};
use kapel_wire::research::{Research, pending, record_report, record_started};
use kapel_wire::session::record_created;
use kapel_wire::settingslog::settings_from_events;

/// The open researches: the session number of each and the plan item or requirement it relies on.
#[derive(Default)]
pub struct ResearchDesk {
    pub open: HashMap<String, String>,
    swept: bool,
}

/// The researches of the project that are started and have no report: session number and what it relies on.
pub fn open_researches(events: &[Recorded], project: &str) -> Vec<(String, String)> {
    let own = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    let field = |data: &Option<serde_json::Value>, key: &str| Some(data.as_ref()?.get(key)?.as_str()?.to_string());
    let reported: Vec<_> = own()
        .filter(|e| e.kind == "research_report")
        .filter_map(|e| field(&e.data, "session"))
        .collect();
    own()
        .filter(|e| e.kind == "research_started")
        .filter_map(|e| Some((field(&e.data, "session")?, field(&e.data, "relies_on")?)))
        .filter(|(session, _)| !reported.contains(session))
        .collect()
}

impl ResearchDesk {
    /// Whether `number` is the session of an open research.
    pub fn owns(&self, number: &str) -> bool {
        self.open.contains_key(number)
    }

    /// Closes the research of `number` and records its report once; a missing text records that the session ended
    /// without a result. A session that is no open research records nothing.
    pub fn ended(&mut self, core: &mut Core, project: &str, number: &str, text: Option<&str>) -> Result<(), CoreError> {
        let Some(relies_on) = self.open.remove(number) else {
            return Ok(());
        };
        let text = text.unwrap_or("the session ended without a result");
        record_report(core, project, number, &relies_on, text)
    }

    /// Below the usage stop threshold starts the first asked research that is not started; nothing at the threshold.
    pub fn advance(&mut self, core: &mut Core, parts: &CenterParts, reading: UsageReading) -> Result<(), CoreError> {
        let project = &parts.project.name;
        if !std::mem::replace(&mut self.swept, true) {
            for (number, relies_on) in open_researches(core.events_after(0), project) {
                let live = parts.host.runs(&number);
                self.open.entry(number.clone()).or_insert(relies_on);
                if !live {
                    self.ended(
                        core,
                        project,
                        &number,
                        Some("the research was interrupted by a restart"),
                    )?;
                }
            }
        }
        let settings = settings_from_events(core.events_after(0), project).ok();
        let stop = settings.and_then(|s| s.get("usage_stop_percent")).unwrap_or(99);
        if decide(reading, u32::try_from(stop).unwrap_or(u32::MAX)) == UsageDecision::Stop {
            return Ok(());
        }
        match pending(core.events_after(0), project).into_iter().next() {
            Some((asked, research)) => self.start(core, parts, asked, &research),
            None => Ok(()),
        }
    }

    /// Launches the research asked at seq `asked` under the main center (a standing `main-<project>` is recorded when
    /// there is none), records its creation and start and keeps it open; a failed launch records the start and a
    /// report that it did not start.
    fn start(
        &mut self,
        core: &mut Core,
        parts: &CenterParts,
        asked: u64,
        research: &Research,
    ) -> Result<(), CoreError> {
        let project = &parts.project.name;
        let events = core.events_after(0);
        let standing = format!("main-{project}");
        let free = Registry::from_events(events).get(&standing).is_none();
        let main = main_center(events, project).unwrap_or_else(|| {
            if free {
                standing.clone()
            } else {
                next_name(&standing, events)
            }
        });
        let number = next_name(&format!("research-{asked}"), events);
        let launched = launch_research(parts, events, number.clone(), main.clone(), research.question.clone());
        let relies_on = &research.relies_on;
        match launched {
            Ok(record) => {
                if main_center(core.events_after(0), project).is_none() {
                    let standing = SessionRecord {
                        number: main,
                        started_by: None,
                        resumes: None,
                        ..record.clone()
                    };
                    let mut event = created_event(&standing, project);
                    event.who.role = Role::Program;
                    let event = event.into_event(core.next_seq()?);
                    core.append(event)?;
                }
                record_created(core, &record, project)?;
                record_started(core, project, &number, asked, relies_on)?;
                self.open.insert(number, relies_on.clone());
            }
            Err(error) => {
                record_started(core, project, &number, asked, relies_on)?;
                record_report(
                    core,
                    project,
                    &number,
                    relies_on,
                    &format!("the research did not start: {error}"),
                )?;
            }
        }
        Ok(())
    }
}

/// The project's latest center session that is not ended and has no starter.
pub fn main_center(events: &[Recorded], project: &str) -> Option<String> {
    let registry = Registry::from_events(events);
    let centers = registry.by_project_role(project, Role::Center);
    let open = |e: &&&kapel_sessions::Entry| e.record.started_by.is_none() && e.state.is_none_or(|s| !s.is_terminal());
    centers.iter().rfind(open).map(|e| e.record.number.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use kapel_wire::session::record_created;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn session(number: &str, role: Role, by: Option<&str>) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: by.map(Into::into),
            connection: None,
        }
    }

    fn mark(core: &mut Core, rec: &SessionRecord, kind: &str) -> R {
        let mut new = created_event(rec, "p");
        new.kind = kind.into();
        let event = new.into_event(core.next_seq()?);
        core.append(event)?;
        Ok(())
    }

    fn reports(core: &Core) -> Vec<Option<&serde_json::Value>> {
        let events = core.events_after(0).iter().map(Recorded::event);
        events
            .filter(|e| e.kind == "research_report")
            .map(|e| e.data.as_ref())
            .collect()
    }

    #[test]
    fn an_open_research_is_owned_and_its_report_is_recorded_once() -> R {
        let dir = TestDir::new("researchdesk", "ended")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut desk = ResearchDesk::default();
        desk.open.insert("r-1".into(), "P-1".into());
        desk.open.insert("r-2".into(), "R-016".into());
        assert!(desk.owns("r-1") && !desk.owns("r-3"));
        desk.ended(&mut core, "p", "r-1", Some("found"))?;
        desk.ended(&mut core, "p", "r-1", Some("again"))?;
        desk.ended(&mut core, "p", "r-3", Some("none"))?;
        assert!(!desk.owns("r-1") && desk.owns("r-2"));
        desk.ended(&mut core, "p", "r-2", None)?;
        let want = [
            serde_json::json!({"session": "r-1", "relies_on": "P-1", "text": "found"}),
            serde_json::json!({"session": "r-2", "relies_on": "R-016", "text": "the session ended without a result"}),
        ];
        assert_eq!(reports(&core), want.iter().map(Some).collect::<Vec<_>>());
        Ok(())
    }

    #[test]
    fn a_research_open_in_the_journal_is_reported_interrupted_once() -> R {
        let dir = TestDir::new("researchdesk", "restart")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        ask(&mut core)?;
        kapel_wire::research::record_started(&mut core, "demo", "research-1", 1, "P")?;
        kapel_wire::research::record_started(&mut core, "demo", "research-2", 1, "P")?;
        record_report(&mut core, "demo", "research-2", "P", "done")?;
        assert_eq!(
            open_researches(core.events_after(0), "demo"),
            [("research-1".into(), "P".into())]
        );
        let (mut desk, parts) = (ResearchDesk::default(), parts(&dir, "claude")?);
        desk.advance(&mut core, &parts, UsageReading { percent: 99 })?;
        desk.advance(&mut core, &parts, UsageReading { percent: 99 })?;
        let mut fresh = ResearchDesk::default();
        fresh.advance(&mut core, &parts, UsageReading { percent: 99 })?;
        let texts: Vec<_> = reports(&core)
            .iter()
            .filter_map(|d| d.and_then(|d| d["text"].as_str()))
            .collect();
        assert_eq!(texts, ["done", "the research was interrupted by a restart"]);
        assert!(open_researches(core.events_after(0), "demo").is_empty() && !desk.owns("research-1"));
        Ok(())
    }

    #[test]
    fn the_main_center_is_the_latest_unended_center_without_a_starter() -> R {
        let dir = TestDir::new("researchdesk", "main")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(main_center(core.events_after(0), "p"), None);
        let first = session("c-1", Role::Center, None);
        record_created(&mut core, &first, "p")?;
        record_created(&mut core, &session("c-2", Role::Center, None), "p")?;
        record_created(&mut core, &session("c-3", Role::Center, Some("c-1")), "p")?;
        record_created(&mut core, &session("x-4", Role::Executor, None), "p")?;
        record_created(&mut core, &session("c-5", Role::Center, None), "q")?;
        assert_eq!(main_center(core.events_after(0), "p").as_deref(), Some("c-2"));
        mark(&mut core, &first, "session_init")?;
        mark(&mut core, &first, "session_dropped")?;
        mark(&mut core, &session("c-2", Role::Center, None), "session_init")?;
        mark(&mut core, &session("c-2", Role::Center, None), "session_dropped")?;
        assert_eq!(main_center(core.events_after(0), "p"), None);
        Ok(())
    }

    const PROJECT: &str = "name = 'demo'\nplan = 'p'\nrequirements = 'r'\nmain_branch = 'main'\nunits_folder = 'u'\nrequired_systems = ['linux']\nenv_version = '3'\nroles.executor = { model = 'a', effort = 'medium' }\nroles.reviewer = { model = 'b', effort = 'high' }\n";

    fn parts(dir: &std::path::Path, claude: &str) -> Result<CenterParts, Box<dyn std::error::Error>> {
        Ok(CenterParts {
            repo: dir.join("repo"),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.into(),
            host: std::sync::Arc::new(crate::host::Host::new()?),
            pin: None,
        })
    }

    fn ask(core: &mut Core) -> R {
        let plan =
            kapel_plan::parse_plan("wave=1\nitem=[{id='P',title='t',wave=1}]\n").map_err(|e| format!("{e:?}"))?;
        let research = Research {
            question: "q".into(),
            relies_on: "P".into(),
        };
        kapel_wire::research::record_asked(core, "demo", "s-1", &plan, &[research]).map_err(|e| format!("{e:?}"))?;
        Ok(())
    }

    fn kinds(core: &Core) -> Vec<&str> {
        core.events_after(0)
            .iter()
            .skip(1)
            .map(|r| r.event().kind.as_str())
            .collect()
    }

    #[test]
    fn nothing_starts_at_the_usage_stop_and_a_failed_launch_is_reported() -> R {
        let dir = TestDir::new("researchdesk", "fail")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        ask(&mut core)?;
        std::fs::write(dir.join("units"), "not a folder")?;
        let (mut desk, parts) = (ResearchDesk::default(), parts(&dir, "claude")?);
        desk.advance(&mut core, &parts, UsageReading { percent: 99 })?;
        assert_eq!(kinds(&core), ["research_asked"]);
        desk.advance(&mut core, &parts, UsageReading { percent: 10 })?;
        assert_eq!(kinds(&core), ["research_asked", "research_started", "research_report"]);
        assert!(desk.open.is_empty());
        assert!(reports(&core)[0].is_some_and(|d| d["text"].as_str().is_some_and(|t| t.contains("did not start"))));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_started_research_stays_open_under_a_recorded_standing_center() -> R {
        let dir = TestDir::new("researchdesk", "start")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        ask(&mut core)?;
        let claude = dir.join("claude");
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", write, "sh", "#!/bin/sh\ncat > /dev/null\n"])
            .arg(&claude);
        assert!(sh.status()?.success());
        let mut desk = ResearchDesk::default();
        desk.advance(
            &mut core,
            &parts(&dir, &claude.to_string_lossy())?,
            UsageReading { percent: 10 },
        )?;
        let want = [
            "research_asked",
            "session_created",
            "session_created",
            "research_started",
        ];
        assert_eq!(kinds(&core), want);
        assert_eq!(desk.open.len(), 1);
        assert_eq!(main_center(core.events_after(0), "demo").as_deref(), Some("main-demo"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_feed_answers_one_research_and_reports_one_that_ended_silent() -> R {
        use crate::centerdesk::CenterDesk;
        use crate::drive::Feed;
        use crate::feed::{FeedParts, LocalFeed};
        let dir = TestDir::new("researchdesk", "feed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = "wave=1\nitem=[{id='P',title='t',wave=1}]\n";
        let plan = kapel_plan::parse_plan(plan).map_err(|e| format!("{e:?}"))?;
        let ask = |q: &str| Research {
            question: q.into(),
            relies_on: "P".into(),
        };
        let both = [ask("colour?"), ask("quiet?")];
        kapel_wire::research::record_asked(&mut core, "demo", "s-1", &plan, &both).map_err(|e| format!("{e:?}"))?;
        let claude = dir.join("claude");
        let script = "#!/bin/sh\necho '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"m\"}'\n\
            while read -r line; do case \"$line\" in *quiet*) exit 0;; *'\"type\":\"user\"'*) break;; esac; done\n\
            echo '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"s\",\"result\":\"blue\"}'\n\
            cat > /dev/null\n";
        std::fs::write(&claude, script)?;
        std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        let center = parts(&dir, &claude.to_string_lossy())?;
        let feed_parts = FeedParts {
            repo: center.repo.clone(),
            units: center.units.clone(),
            project: center.project.clone(),
            plan: center.plan.clone(),
            host: center.host.clone(),
            limiter: toml::from_str("")?,
            assumed: Some(10),
        };
        let mut feed = LocalFeed::new(feed_parts).with_center(CenterDesk::new(center, 80));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while reports(&core).len() < 2 && std::time::Instant::now() < deadline {
            feed.reading(&mut core);
            feed.signals(&mut core);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut texts: Vec<_> = reports(&core)
            .iter()
            .filter_map(|d| d.and_then(|d| d["text"].as_str()))
            .collect();
        texts.sort_unstable();
        assert_eq!(texts, ["blue", "the session ended without a result"]);
        assert_eq!(feed.finished.len(), 2);
        let registry = kapel_sessions::Registry::from_events(core.events_after(0));
        let ended = registry
            .list()
            .iter()
            .filter(|e| e.state.is_some_and(|s| s.is_terminal()))
            .count();
        assert_eq!(ended, 2);
        let events = core.events_after(0).iter().map(Recorded::event);
        let created = events.filter(|e| e.kind == "session_created");
        let starters: Vec<_> = created
            .filter_map(|e| e.data.as_ref()?["started_by"].as_str())
            .collect();
        assert_eq!(starters, ["main-demo", "main-demo"]);
        Ok(())
    }
}
