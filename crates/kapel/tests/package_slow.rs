//! End to end: the served program keeps turning while the package of its pinned ssh device is checked (R-010, R-083).
#![cfg(target_os = "linux")]

use kapel::drive::Driver;
use kapel::remoteconnect::connect;
use kapel::serve::{ServeOptions, build_with, with_ssh_desk};
use kapel_core::core::Core;
use kapel_metrics::settings::Settings;
use kapel_wire::settingslog::change_setting;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The longest a turn may take: it allows a loaded machine and is far below the time the blocked stand-in holds.
const TURN_BOUND: Duration = Duration::from_secs(60);

const PROJECT: &str = r#"
name = "sample"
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

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" }]
"#;

/// A stand-in ssh: it answers the probe and the load like a Linux device and runs every other command here.
/// While the file `block` lies beside it, a read of the installed package is noted in `reads` and waits for
/// the file `release`; it gives up with an error after at least 600 s (counted pauses, so a slow machine only
/// makes it longer), so a turn that waits for it ends and fails. Removal of its folder ends the wait.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
dir=${0%/*}
case "$last" in
*cat-file*refs/kapel/environment*)
if [ -e "$dir/block" ]; then
echo read >> "$dir/reads"
n=0
while [ -d "$dir" ] && [ ! -e "$dir/release" ]; do
n=$((n + 1)); [ "$n" -le 12000 ] || exit 1
sleep 0.05
done
fi
exec sh -c "$last";;
*stand-claude*) exec sh -c "$last";;
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
*loadavg*) printf 'MemTotal: 8388608 kB\nMemAvailable: 8000000 kB\n0.00 0.00 0.00 1/1 1\n';;
*) exec sh -c "$last";;
esac
"#;

/// A stand-in claude that reads its input and never answers.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do :; done
"#;

/// Builds the temp project and the stand-ins; a child writes the scripts, so this process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/ssh" && printf '%s' "$5" > "$1/stand-claude" &&
chmod +x "$1/ssh" "$1/stand-claude" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// A temp folder that is removed when dropped, also when an assert fails; that also ends a waiting stand-in.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// The devices of the executor sessions the journal holds.
fn started(core: &Core) -> Vec<Option<&str>> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let created = events.filter(|e| e.kind == "session_created");
    let own = created.filter(|e| e.data.as_ref().is_some_and(|d| d["role"] == "executor"));
    own.map(|e| e.device.as_deref()).collect()
}

/// One turn of the driver, which must not wait for ssh.
fn turn(core: &mut Core, driver: &mut Driver) {
    let begun = Instant::now();
    driver.turn(core);
    let took = begun.elapsed();
    assert!(took < TURN_BOUND, "a turn took {took:?}");
    std::thread::sleep(Duration::from_millis(50));
}

#[test]
fn no_unit_starts_and_turns_return_while_the_package_check_of_the_pinned_device_waits() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-package-slow-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"])
        .arg(&dir.0)
        .args([PROJECT, PLAN, SSH, CLAUDE]);
    assert!(sh.status()?.success());
    let config = format!(
        "usage_assumed_percent = 10\n[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\n\
         key = '{0}/test-key'\nssh = '{0}/ssh'\nroot = '{0}/root'\nprojects = ['sample']\nenv_version = '0.1'\n",
        dir.0.display()
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let remote = connect(&mut core, &config, "dev-a", "sample")?;
    let mut settings = Settings::default();
    change_setting(
        &mut core,
        &mut settings,
        "sample",
        "device_check_secs",
        1,
        "owner",
        "test",
        1,
    )?;
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("stand-claude").to_string_lossy().into_owned(),
    };
    // The build installs the package on the device; only afterwards do its reads wait.
    let driver = build_with(&mut core, options, None, Some(remote))?;
    let mut driver = with_ssh_desk(&mut core, driver, "sample", &config, "dev-a")?;
    std::fs::write(dir.0.join("block"), "")?;
    let reads = || std::fs::read_to_string(dir.0.join("reads")).unwrap_or_default();

    // Several intervals of the check pass while its first read waits: no second one is started.
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(4) {
        turn(&mut core, &mut driver);
    }
    assert_eq!(reads().lines().count(), 1);
    assert!(started(&core).is_empty(), "{:?}", core.events_after(0));

    std::fs::write(dir.0.join("release"), "")?;
    let deadline = Instant::now() + Duration::from_secs(60);
    while started(&core).is_empty() && Instant::now() < deadline {
        turn(&mut core, &mut driver);
    }
    assert_eq!(started(&core), [Some("dev-a")], "{:?}", core.events_after(0));
    Ok(())
}
