//! End to end: two served projects show their runs on the same three devices of one pool (R-060).
#![cfg(target_os = "linux")]

use kapel::devbeat::SshAlive;
use kapel::devdesk::DeviceDesk;
use kapel::drive::{Driver, share_stops};
use kapel::fleet::FleetAlive;
use kapel::localdevices::connect_device;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::core::Core;
use kapel_device::{DeviceId, parse_ssh_devices};
use kapel_link::{JobState, Page, Processes, Query};
use kapel_wire::device::device_event;
use kapel_wire::deviceplaces::set_places;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const PROJECTS: [&str; 2] = ["alpha", "beta"];
const DEVICES: [&str; 3] = ["dev-a", "dev-b", "local"];

/// The project file; `NAME` stands for the project's name.
const PROJECT: &str = r#"
name = "NAME"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
gate = [{ name = "a", run = "true", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

/// Four units that can run side by side: two projects have more of them than the devices have places.
const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
  { id = "U-1", item = "P-1", title = "t", files = ["a.txt"], size = 10, check = "true", what = "w" },
  { id = "U-2", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" },
  { id = "U-3", item = "P-1", title = "t", files = ["c.txt"], size = 10, check = "true", what = "w" },
  { id = "U-4", item = "P-1", title = "t", files = ["d.txt"], size = 10, check = "true", what = "w" },
]
"#;

/// A stand-in ssh that runs its command here, with the stand-in programs.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
here=${0%/*}
HOME="$here" PATH="$here:$PATH" exec sh -c "$last"
"#;

/// Writes the stand-in ssh and a claude (also standing in for the sandbox programs) that reads its input and
/// never answers. A child writes the scripts, so this process never holds them open.
const TOOLS: &str = r#"
mkdir -p "$1" && printf '%s' "$2" > "$1/ssh" &&
printf '#!/bin/sh\ncase $1 in --version) echo 2.1.0;; -V) echo socat version 1;; *) while read -r l; do :; done;; esac\n' > "$1/claude" &&
chmod +x "$1/claude" "$1/ssh" && for p in bwrap socat cargo; do ln -s claude "$1/$p"; done
"#;

/// Builds one project folder with its repository.
const REPO: &str = r#"
mkdir -p "$1/.kapel" && cd "$1" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn shell(script: &str, folder: &Path, args: &[&str]) -> R {
    let mut sh = Command::new("sh");
    sh.args(["-c", script, "sh"]).arg(folder).args(args);
    assert!(sh.status()?.success());
    Ok(())
}

/// The drivers of the two project folders on one journal, each with a desk over the common pool.
fn served(core: &mut Core, root: &Path, config: &str) -> R<Vec<Driver>> {
    let mut drivers = Vec::new();
    for name in PROJECTS {
        let repo = root.join(name).join("repo");
        shell(REPO, &repo, &[&PROJECT.replace("NAME", name), PLAN])?;
        let options = ServeOptions {
            project: repo,
            config_text: config.to_string(),
            claude: root.join("claude").to_string_lossy().into_owned(),
        };
        let driver = build_driver(core, options)?;
        assert!(driver.places());
        let ssh = SshAlive {
            devices: parse_ssh_devices(config)?.into(),
        };
        // No meter: the load of the machine that runs the test must not decide where the runs go.
        let desk = DeviceDesk::open(core, name, Box::new(FleetAlive { ssh }))?;
        drivers.push(driver.with_desk(desk));
    }
    share_stops(&mut drivers);
    Ok(drivers)
}

#[test]
fn the_runs_of_two_projects_show_on_the_same_three_devices() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-serve-projects-{}", std::process::id())));
    shell(TOOLS, &dir.0, &[SSH])?;
    let root = dir.0.display();
    let table = |id: &str| {
        format!(
            "[[ssh_device]]\nid = '{id}'\nuser = 'builder'\naddress = 'host.example'\nkey = '{root}/test-key'\n\
             ssh = '{root}/ssh'\nroot = '{root}/root-{id}'\nprojects = ['alpha', 'beta']\nenv_version = '0.1'\n"
        )
    };
    let config = format!("usage_assumed_percent = 10\n{}{}", table("dev-a"), table("dev-b"));
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    // The fleet of a driver is made from the devices connected before it is built.
    connect_device(&mut core, &config, "dev-a", "alpha")?;
    connect_device(&mut core, &config, "dev-b", "alpha")?;
    let mut drivers = served(&mut core, &dir.0, &config)?;
    // The builds only add the local device; the test stands in for its check.
    let local = DeviceId::new("local").map_err(|e| e.to_string())?;
    core.record(device_event("device_confirmed", &local, serde_json::json!({})))?;
    for name in DEVICES {
        set_places(&mut core, &DeviceId::new(name).map_err(|e| e.to_string())?, 2)?;
    }

    let deadline = Instant::now() + Duration::from_secs(120);
    let mut full_since = None;
    // Turns until every place is taken, and then for some more, so that a surplus run could start.
    let shown: Processes = loop {
        for driver in &mut drivers {
            driver.turn(&mut core);
        }
        let page = pages(&drivers).page(&mut core, &Query::Processes);
        let Ok(Page::Processes(shown)) = page else {
            return Err(format!("not the processes page: {page:?}").into());
        };
        let over = shown.machines.iter().any(|m| m.busy > m.places);
        assert!(!over, "{:?}", shown.machines);
        if shown.machines.iter().map(|m| m.busy.unwrap_or(0)).sum::<u32>() == 6 {
            full_since.get_or_insert_with(Instant::now);
        }
        if full_since.is_some_and(|at: Instant| at.elapsed() > Duration::from_secs(2)) {
            break shown;
        }
        assert!(Instant::now() < deadline, "the places were not filled: {shown:?}");
        std::thread::sleep(Duration::from_millis(50));
    };

    let machines: Vec<_> = shown
        .machines
        .iter()
        .map(|m| (m.name.as_str(), m.state.as_str(), m.busy, m.places))
        .collect();
    assert_eq!(machines, DEVICES.map(|name| (name, "in_pool", Some(2), Some(2))));
    let mut on: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for job in shown.active.iter().filter(|job| job.state == JobState::Running) {
        let device = job.device.as_deref().ok_or("a running job without a device")?;
        on.entry(device).or_default().insert(&job.project);
    }
    let both = DEVICES.map(|name| (name, BTreeSet::from(PROJECTS)));
    assert_eq!(on, BTreeMap::from(both), "{:?}", shown.active);
    let waiting = shown.active.iter().filter(|job| job.state == JobState::Waiting);
    assert_eq!(waiting.count(), 2, "{:?}", shown.active);
    Ok(())
}
