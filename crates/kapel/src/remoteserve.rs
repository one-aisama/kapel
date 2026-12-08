//! The ssh devices of `kapel serve`: the `--device` driver and the wiring of a fleet (R-005, R-060, R-061).

use crate::devbeat::{Alive, LocalAlive, SshAlive};
use crate::drive::Driver;
use crate::feed::LocalFeed;
use crate::fleet::FleetAlive;
use crate::fleetharness::FleetHarness;
use crate::harness::LocalHarness;
use crate::localconfig::local_config_text;
use crate::placer::Placer;
use crate::projectfiles::load_project_or;
use crate::remoteclone::RemoteRepo;
use crate::remoteconnect::connect;
use crate::remoteharness::RemoteHarness;
use crate::serve::{ServeOptions, build_with};
use kapel_core::core::Core;
use kapel_env::coderules::CodeRules;
use kapel_plan::PlanFile;
use kapel_wire::linestart::Executor;
use kapel_wire::planrebuild::from_journal;
use kapel_wire::sessionexec::SessionExecutor;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// The driver of `serve --project --device`: connects the device, then builds with its repository.
pub fn remote_driver(core: &mut Core, project: PathBuf, device: &str) -> Result<Driver, String> {
    let config_text = local_config_text(&|name| std::env::var(name).ok())?;
    driver_on(core, project, device, config_text)
}

/// [`remote_driver`] with the text of the local config. Without the plan file the plan is the journal's (R-031).
fn driver_on(core: &mut Core, project: PathBuf, device: &str, config_text: String) -> Result<Driver, String> {
    let files = load_project_or(&project, |name| from_journal(core.events_after(0), name))?;
    let remote = connect(core, &config_text, device, &files.file.name)?;
    let claude = "claude".to_string();
    build_with(
        core,
        ServeOptions {
            project,
            config_text,
            claude,
        },
        None,
        Some(remote),
    )
}

/// Where the sessions of a served project run: the pinned device, else the fleet, else this device.
pub struct Places {
    pub remote: Option<Arc<RemoteRepo>>,
    /// Empty with a pinned device.
    pub fleet: BTreeMap<String, Arc<RemoteRepo>>,
}

/// The session executor of those places and the feed that reads from them; a fleet also gives the placer
/// for the driver (R-060).
pub fn wire(
    local: LocalHarness,
    feed: LocalFeed,
    places: Places,
    (name, plan, rules): (String, PlanFile, CodeRules),
) -> (Box<dyn Executor + Send>, LocalFeed, Option<Placer>) {
    let Places { remote, fleet } = places;
    if let Some(remote) = remote {
        let harness = RemoteHarness {
            local,
            remote: remote.clone(),
        };
        let executor = SessionExecutor::new(harness, name, plan, rules, None);
        let executor = Box::new(executor.with_sole_device(remote.device.id.as_str()));
        return (executor, feed.with_remote(remote), None);
    }
    if fleet.is_empty() {
        let executor = SessionExecutor::new(local, name, plan, rules, None);
        return (Box::new(executor.with_sole_device("local")), feed, None);
    }
    let placer = Placer::default();
    let harness = FleetHarness::new(local, fleet.clone(), placer.clone());
    let executor = Box::new(SessionExecutor::new(harness, name, plan, rules, None));
    (
        executor,
        feed.with_fleet(fleet).with_capacity(placer.clone()),
        Some(placer),
    )
}

/// The desk's sign of life of a serve without a pinned device: the fleet's when the driver places lines (R-063).
pub fn desk_alive(driver: &Driver) -> Box<dyn Alive + Send> {
    if !driver.places() {
        return Box::new(LocalAlive);
    }
    let devices = driver.device_list();
    Box::new(FleetAlive {
        ssh: SshAlive { devices },
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::Fixture;
    use crate::serve::build_driver;
    use crate::serve::tests::sample;

    /// A stand-in ssh answering like a Linux device; silent with 255 while the file `gone` lies beside it.
    const SWITCHED: &str = r#"[ -e "${0%/*}/gone" ] && exit 255
for last; do :; done
case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac"#;

    /// The local config of one ssh device reached through the stand-in.
    fn config(stand: &Fixture) -> String {
        format!(
            "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nkey = '/k/test-key'\n\
             ssh = '{}'\nroot = '{}'\nprojects = ['demo']\nenv_version = '3'\n",
            stand.0.join("ssh").display(),
            stand.0.join("root").display()
        )
    }

    #[test]
    fn the_desk_of_a_fleet_serve_asks_the_ssh_devices_for_their_sign_of_life() -> Result<(), Box<dyn std::error::Error>>
    {
        let (dir, repo) = sample("desk-alive")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let stand = Fixture::new("desk-alive", SWITCHED);
        let config = config(&stand);
        let options = || ServeOptions {
            project: repo.clone(),
            config_text: config.clone(),
            claude: "claude".into(),
        };
        // Configured but never connected: the desk does not ask the device, though it would answer.
        let mut alive = desk_alive(&build_driver(&mut core, options())?);
        assert!(alive.alive("local") && !alive.alive("dev-a"));
        let id = kapel_device::DeviceId::new("dev-a").map_err(|error| format!("{error:?}"))?;
        let card = serde_json::json!({"os": "linux", "os_version": "6", "memory_mib": 4096, "cores": 8,
            "cpu_model": "m", "programs": {}, "env_version": "3", "projects": ["demo"], "kind": "own"});
        core.record(kapel_wire::device::device_event("device_added", &id, card))?;
        let mut alive = desk_alive(&build_driver(&mut core, options())?);
        assert!(alive.alive("local") && alive.alive("dev-a"));
        // A device added to the driver's list after the desk was built is known to the desk's probe.
        let driver = build_driver(&mut core, options())?;
        let mut alive = desk_alive(&driver);
        let mut late = driver.device_list().find("dev-a").ok_or("dev-a is not in the list")?;
        late.id = kapel_device::DeviceId::new("late").map_err(|error| format!("{error:?}"))?;
        assert!(alive.job("late").is_none());
        driver.device_list().push(late);
        assert!(alive.job("late").is_some());
        let mut alive = desk_alive(&build_driver(&mut core, options())?);
        std::fs::write(stand.0.join("gone"), "")?;
        assert!(alive.alive("local") && !alive.alive("dev-a"));
        std::fs::remove_file(stand.0.join("gone"))?;
        assert!(alive.alive("dev-a"));
        Ok(())
    }

    #[test]
    fn a_pinned_device_serve_without_the_plan_file_builds_from_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, repo) = sample("pinned-journal")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let stand = Fixture::new("pinned-journal", SWITCHED);
        let config = config(&stand);
        let plan = std::fs::read_to_string(repo.join("plan.toml"))?;
        std::fs::remove_file(repo.join("plan.toml"))?;
        // A journal that never held the plan has nothing to rebuild it from.
        let refused = driver_on(&mut core, repo.clone(), "dev-a", config.clone()).err();
        assert!(refused.is_some_and(|error| error.contains("plan.toml")));
        std::fs::write(repo.join("plan.toml"), plan)?;
        driver_on(&mut core, repo.clone(), "dev-a", config.clone())?;
        std::fs::remove_file(repo.join("plan.toml"))?;
        let changes = |core: &Core| {
            let events = core.events_after(0).iter();
            events.filter(|r| r.event().kind == "plan_change").count()
        };
        let before = changes(&core);
        driver_on(&mut core, repo, "dev-a", config)?;
        assert_eq!(changes(&core), before);
        Ok(())
    }

    /// The feed `wire` returns for the given places, and whether its merge stack, full runner and reviews hold a capacity.
    fn capacity_after_wire(name: &str, pinned: bool, fleet: bool) -> Result<bool, Box<dyn std::error::Error>> {
        let fixture = Fixture::new(name, "exit 255");
        let project = "name = 'demo'\nplan = 'plan.toml'\nrequirements = 'requirements.md'\nmain_branch = 'main'\n\
            units_folder = 'units'\nrequired_systems = ['linux']\nenv_version = '1'\n\
            roles.executor = { model = 'model-a', effort = 'medium' }\n\
            roles.reviewer = { model = 'model-b', effort = 'high' }\n";
        let plan = kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?;
        let feed = LocalFeed::new(crate::feed::FeedParts {
            repo: fixture.0.join("repo"),
            units: fixture.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: plan.clone(),
            host: Arc::new(crate::host::Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let remote = Arc::new(fixture.remote());
        let places = Places {
            remote: pinned.then(|| remote.clone()),
            fleet: if fleet {
                BTreeMap::from([("dev-a".to_owned(), remote)])
            } else {
                BTreeMap::new()
            },
        };
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|error| format!("{error:?}"))?;
        let dir = crate::harness::tests::Dir(fixture.0.join("harness"));
        let harness = crate::harness::tests::harness(&dir, "claude")?;
        let (_, feed, _) = wire(harness, feed, places, ("demo".into(), plan, rules));
        Ok(feed.holds_capacity())
    }

    #[test]
    fn only_a_fleet_serve_gives_the_merge_stack_the_pool_capacity() -> Result<(), Box<dyn std::error::Error>> {
        assert!(capacity_after_wire("capacity-fleet", false, true)?);
        assert!(!capacity_after_wire("capacity-pinned", true, false)?);
        assert!(!capacity_after_wire("capacity-empty", false, false)?);
        Ok(())
    }
}
