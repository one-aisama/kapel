//! `kapel serve`: the build driver of a project folder (R-010, R-106, R-133).

use crate::devcheck::check_local_device;
use crate::drive::Driver;
use crate::feed::{FeedParts, LocalFeed};
use crate::harness::{HarnessParts, LocalHarness};
use crate::host::Host;
pub use crate::localconfig::local_config_text;
use crate::localconfig::local_pin;
use crate::projectfiles::{ProjectFiles, known_requirements, load_project};
use kapel_core::core::Core;
use kapel_wire::envlife::record_first_connections;
use kapel_wire::giveout::GiveOutInputs;
use kapel_wire::sessionexec::SessionExecutor;
use kapel_wire::settingslog::{change_list_setting, settings_from_events};
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const LIST: &str = "required_systems";

/// What the driver of one project folder is made from.
pub struct ServeOptions {
    pub project: PathBuf,
    /// The text of the local machine config.
    pub config_text: String,
    pub claude: String,
}

/// The driver of `kapel serve --project`: checks this device, then builds with the local config and `claude`.
pub fn local_driver(core: &mut Core, project: PathBuf) -> Result<Driver, String> {
    if cfg!(windows) {
        return Err("serve --project is refused on Windows: the local run needs Linux or macOS".to_string());
    }
    let claude = "claude";
    let version = check_local_device(claude, &load_project(&project)?.file.name)?;
    let options = ServeOptions {
        project,
        config_text: local_config_text(&|name| std::env::var(name).ok())?,
        claude: claude.to_string(),
    };
    pinned_driver(core, options, Some(version))
}

/// Builds the driver of the project folder; journals the file's required systems when the journal's differ,
/// and the first connected environments.
pub fn build_driver(core: &mut Core, options: ServeOptions) -> Result<Driver, String> {
    pinned_driver(core, options, None)
}

/// [`build_driver`] with the version the device check read; a `claude_version` of the local config wins over it.
fn pinned_driver(core: &mut Core, options: ServeOptions, probed: Option<String>) -> Result<Driver, String> {
    let ServeOptions {
        project,
        config_text,
        claude,
    } = options;
    let ProjectFiles {
        repo,
        file,
        plan,
        requirements,
        units,
    } = load_project(&project)?;
    let limiter = kapel_runs::local::parse_limiter(&config_text).map_err(named("the limiter of the local config"))?;
    let assumed = crate::usage::assumed_percent(&config_text)?;
    let pin = local_pin(&config_text, probed)?;
    let name = file.name.clone();
    let mut settings = settings_from_events(core.events_after(0), &name).map_err(named("the journal's settings"))?;
    if settings.get_list(LIST) != Some(file.required_systems.as_slice()) {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(named("the clock"))?;
        let at_ms = u64::try_from(since.as_millis()).map_err(named("the clock"))?;
        let (list, why) = (&file.required_systems, "from .kapel/project.toml");
        change_list_setting(core, &mut settings, &name, LIST, list, "program", why, at_ms).map_err(named(LIST))?;
    }
    record_first_connections(core).map_err(named("the record of the first connected environments"))?;
    let next = kapel_sessions::Registry::from_events(core.events_after(0)).next_number();
    let next = next.parse::<u64>().map_err(named("the next session number"))?;
    let host = Arc::new(Host::new()?);
    let known_requirements = known_requirements(&requirements);
    let parts = HarnessParts {
        repo: repo.clone(),
        units: units.clone(),
        project: file.clone(),
        plan: plan.clone(),
        requirements,
        claude,
        host: host.clone(),
        pin,
    };
    let rules = kapel_env::generalrules::general_code_rules().map_err(|e| format!("the general code rules: {e:?}"))?;
    let harness = LocalHarness::new(parts, next);
    let executor = SessionExecutor::new(harness, name.clone(), plan.clone(), rules, None);
    let feed = LocalFeed::new(FeedParts {
        repo,
        units,
        project: file,
        plan: plan.clone(),
        host,
        limiter,
        assumed,
    });
    let inputs = GiveOutInputs {
        // The driver takes the tip from the feed at every turn.
        base_tip: None,
        // The caller ran the device check before it asked for the driver.
        env_version_checked: true,
        known_requirements,
    };
    let (executor, feed) = (Box::new(executor), Box::new(feed));
    Ok(Driver::new(plan, name, inputs, settings, Vec::new(), executor, feed))
}

/// Puts the file or step in front of an error.
fn named<E: Display>(what: impl Display) -> impl FnOnce(E) -> String {
    move |error| format!("{what}: {error}")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "3"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }
"#;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn the_required_systems_are_journaled_once() -> Outcome {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-serve-{}", std::process::id())));
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(repo.join(".kapel"))?;
        for (file, text) in [
            (".kapel/project.toml", PROJECT),
            ("plan.toml", "wave = 1"),
            ("requirements.md", "### R-001 One\n"),
        ] {
            std::fs::write(repo.join(file), text)?;
        }
        let git = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .status()?;
        assert!(git.success());
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        for _ in 0..2 {
            let options = ServeOptions {
                project: repo.clone(),
                config_text: String::new(),
                claude: "claude".into(),
            };
            build_driver(&mut core, options)?;
            let events = core.events_after(0).iter();
            let changes = events.filter(|r| r.event().kind == "list_setting_changed");
            assert_eq!(changes.count(), 1);
            let events = core.events_after(0).iter();
            let connects = events.filter(|r| r.event().kind == "environment_connected");
            let names = connects.filter_map(|r| r.event().data.as_ref()?["environment"].as_str());
            // One per connectable harness.
            assert_eq!(names.collect::<Vec<_>>(), ["claude_code"]);
        }
        assert!(repo.join("units").is_dir());
        Ok(())
    }
}
