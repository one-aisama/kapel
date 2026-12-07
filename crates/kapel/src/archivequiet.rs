//! The feed of an archived project: its sessions are closed and only their stream lines are kept (R-134).

use std::collections::HashSet;

use kapel_journal::Recorded;
use kapel_project::archive::archived;
use kapel_sessions::{Registry, map_incoming};

use crate::host::{Host, Seen, Tag};
use crate::linebatch::LineBatch;

/// When `project` is archived: closes every session the registry lists for it, whatever its state, remembers
/// them in `stopped` and returns their numbers.
pub(crate) fn close(
    events: &[Recorded],
    project: &str,
    host: &Host,
    stopped: &mut HashSet<String>,
) -> Option<HashSet<String>> {
    if !archived(project, events) {
        return None;
    }
    let registry = Registry::from_events(events);
    let own = registry.list().into_iter().filter(|entry| entry.project == project);
    let numbers: HashSet<String> = own.map(|entry| entry.record.number.clone()).collect();
    for number in &numbers {
        host.close(number);
        stopped.insert(number.clone());
    }
    Some(numbers)
}

/// Keeps the stream line of a closed session for the journal; whatever else was seen of it is passed over.
pub(crate) fn keep_lines(lines: &mut LineBatch, tag: &Tag, project: &str, seen: &Seen) {
    if let Seen::Line(line) | Seen::Followed(line) = seen {
        for new in map_incoming(&tag.record, project, line) {
            let mut event = new.into_event(0);
            event.unit = (!tag.unit.is_empty()).then(|| tag.unit.clone());
            lines.push(event);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::drive::Feed;
    use crate::feed::{FeedParts, LocalFeed};
    use crate::sessiontask::tests::launching;
    use crate::testdir::TestDir;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::archive::archive_project;
    use kapel_project::card::ProjectKind;
    use kapel_sessions::created_event;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn a_feed_of_an_archived_project_closes_its_session_and_records_nothing_of_its_own()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-archivequiet", "closes")?;
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let host = Arc::new(Host::new()?);
        let mut feed = LocalFeed::new(FeedParts {
            repo: dir.join("repo"),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::clone(&host),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let owner = || Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let registration = register_event(core.events_after(0), "demo", ProjectKind::New, owner())?;
        core.record(registration.ok_or("registered already")?.1)?;
        let launch = launching("sh")?;
        core.record(created_event(&launch.tag.record, "demo").into_event(0))?;
        host.launch(launch)?;
        let archive = archive_project("demo", core.events_after(0), owner()).map_err(|e| format!("{e:?}"))?;
        core.record(archive)?;
        let before = core.events_after(0).len();
        // Lets the result line arrive, so the feed reads it after the archive.
        std::thread::sleep(Duration::from_millis(500));
        let deadline = Instant::now() + Duration::from_secs(10);
        while host.runs("7") && Instant::now() < deadline {
            assert!(feed.signals(&mut core).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!host.runs("7"));
        assert!(feed.signals(&mut core).is_empty());
        let mut later = core.events_after(0).iter().skip(before);
        assert!(!later.any(|e| matches!(e.event().who.role, Role::Program | Role::Center)));
        Ok(())
    }
}
