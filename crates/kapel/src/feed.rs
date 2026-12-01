//! The feed of a local run: session lines become journal events, with the usage and the tip of main (R-007, R-039).

use std::path::PathBuf;
use std::sync::Arc;

use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_plan::{PlanFile, UsageReading};
use kapel_project::localproject::LocalProject;
use kapel_runs::local::Limiter;
use kapel_sessions::map_incoming;
use kapel_wire::buildloop::Signal;

use crate::drive::Feed;
use crate::host::{Host, HostEvent, Seen};
use crate::unitdirs::main_tip;
use crate::usage::usage_reading;

/// What the feed of one project is made from.
pub struct FeedParts {
    pub repo: PathBuf,
    pub units: PathBuf,
    pub project: LocalProject,
    pub plan: PlanFile,
    pub host: Arc<Host>,
    pub limiter: Limiter,
    pub assumed: Option<u32>,
}

/// The feed of a run on this device.
pub struct LocalFeed {
    parts: FeedParts,
}

impl LocalFeed {
    pub fn new(parts: FeedParts) -> Self {
        Self { parts }
    }
}

impl Feed for LocalFeed {
    fn reading(&mut self, core: &mut Core) -> Option<UsageReading> {
        usage_reading(core, &self.parts.project.name, self.parts.assumed).ok()
    }

    fn signals(&mut self, core: &mut Core) -> Vec<Signal> {
        for HostEvent { tag, seen } in self.parts.host.drain() {
            if let Seen::Line(line) = seen {
                for new in map_incoming(&tag.record, &self.parts.project.name, &line) {
                    let mut event = new.into_event(0);
                    event.unit = Some(tag.unit.clone());
                    write(core, event);
                }
            }
        }
        Vec::new()
    }

    fn base_tip(&mut self) -> Option<String> {
        main_tip(&self.parts.repo, &self.parts.project.main_branch)
    }
}

/// Records an event with the next seq; a failed write is only printed, the fault stays set in the core.
fn write(core: &mut Core, event: Event) {
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Command;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn an_idle_feed_gives_no_signal_the_tip_of_main_and_the_assumed_usage() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-feed-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let git = |args: &[&str]| {
            let mut git = Command::new("git");
            git.arg("-C")
                .arg(&dir.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
            git.args(args).output()
        };
        git(&["init", "-q", "-b", "main"])?;
        git(&["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "c"])?;
        let tip = String::from_utf8(git(&["rev-parse", "main"])?.stdout)?
            .trim()
            .to_owned();
        assert!(!tip.is_empty());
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
        let mut feed = LocalFeed::new(FeedParts {
            repo: dir.0.clone(),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: Some(42),
        });
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        assert!(feed.signals(&mut core).is_empty());
        assert_eq!(feed.base_tip(), Some(tip));
        assert_eq!(feed.reading(&mut core), Some(UsageReading { percent: 42 }));
        Ok(())
    }
}
