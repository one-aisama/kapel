//! End to end: a unit that needs another system waits and starts when such a device is connected (R-065, R-067, R-068, R-069).
#![cfg(target_os = "linux")]

use kapel::drive::Driver;
use kapel::localdevices::connect_device;
use kapel::serve::{ServeOptions, build_driver, with_local_desk};
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_journal::Event;
use kapel_wire::device::device_event;
use kapel_wire::inbox::waiting_from_events;
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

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
unit = [
    { id = "U-1", item = "P-1", title = "t", files = ["a.txt"], size = 10, check = "true", what = "w", needs = '{"os":"windows"}' },
    { id = "U-2", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" },
    { id = "U-3", item = "P-1", title = "t", files = ["c.txt"], size = 10, check = "true", what = "w", needs = '{"gpu":"big"}' },
]
"#;

/// A stand-in ssh answering like a Windows device: it answers the sign of life, runs git here, writes and removes
/// files, takes the upload of a launcher and keeps the launched session open. Without the sign of life a device
/// whose start takes longer than `device_silent_secs` is lost before the unit gets to it.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in
'echo kapel-alive') echo kapel-alive;;
powershell*OSVersion*) echo os=windows; echo os_version=10.0;;
powershell*FreePhysicalMemory*) echo total_mib=8192; echo free_mib=8000; echo cpu_percent=1;;
powershell*TotalPhysicalMemory*) echo memory_mib=8192;;
powershell*NumberOfLogicalProcessors*) echo cores=4; echo cpu_model=cpu-y;;
powershell*claude_version=*) echo 'claude_version=2.1.0 (Claude Code)';;
powershell*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
powershell*WriteAllText*) exec cat >/dev/null;;
powershell*'::Create('*) file=${last#*"Create('"}; cat > "${file%%\'*}";;
powershell*Remove-Item*) file=${last#*"-LiteralPath '"}; rm -f "${file%%\'*}";;
'set '*'&& git '*) LC_ALL=C exec sh -c "git ${last##*&& git }";;
*.cmd\") exec cat >/dev/null;;
*) exit 1;;
esac
"#;

/// A stand-in claude that takes its input and never answers: a started session stays open.
const CLAUDE: &str = "#!/bin/sh\nexec cat >/dev/null\n";

/// Builds the temp project and the stand-ins; a child writes the scripts, so this process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/ssh" && printf '%s' "$5" > "$1/claude" &&
chmod +x "$1/ssh" "$1/claude" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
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

fn events<'a>(core: &'a Core, kind: &'a str) -> impl Iterator<Item = &'a Event> {
    let all = core.events_after(0).iter().map(|r| r.event());
    all.filter(move |e| e.kind == kind)
}

/// The devices the runs of the unit started on.
fn started_on<'a>(core: &'a Core, unit: &str) -> Vec<&'a str> {
    let own = events(core, "run_started").filter(|e| e.unit.as_deref() == Some(unit));
    own.filter_map(|e| e.device.as_deref()).collect()
}

/// Turns the driver until the unit has a started run and then a few turns more, at most for three minutes: the
/// package of an ssh device is checked by several commands off the turn, slow ones on a loaded machine.
fn turn_until_started(core: &mut Core, driver: &mut Driver, unit: &str) {
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut more = 5;
    while more > 0 && Instant::now() < deadline {
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
        more -= u32::from(!started_on(core, unit).is_empty());
    }
}

#[test]
fn a_unit_needing_windows_waits_and_starts_when_a_windows_device_is_connected() -> R {
    // Declared first: it is removed after the drivers have killed their sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-run-needs-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"])
        .arg(&dir.0)
        .args([PROJECT, PLAN, SSH, CLAUDE]);
    assert!(sh.status()?.success());
    let config = format!(
        "usage_assumed_percent = 10\n[[ssh_device]]\nid = 'win-a'\nuser = 'builder'\naddress = 'host.example'\n\
         key = '{0}/test-key'\nssh = '{0}/ssh'\nroot = '{0}/root'\nprojects = ['sample']\nenv_version = '0.1'\n",
        dir.0.display()
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = || ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options())?;
    // The build only adds the local device; the test stands in for its check. The desk measures the real load of
    // this machine against the card, so the card is huge: the executor stays here also on a busy machine.
    let local = DeviceId::new("local").map_err(|e| e.to_string())?;
    let card = json!({
        "os": "linux", "os_version": "1", "memory_mib": 1u64 << 40, "cores": 1_000_000, "cpu_model": "m",
        "programs": {}, "env_version": "1", "projects": ["sample"], "kind": "own",
    });
    core.record(device_event("device_added", &local, card))?;
    core.record(device_event("device_confirmed", &local, json!({})))?;
    let mut driver = with_local_desk(&mut core, driver, "sample", &config)?;
    turn_until_started(&mut core, &mut driver, "U-2");
    let journal = format!("{:#?}", core.events_after(0));
    assert_eq!(started_on(&core, "U-2"), ["local"], "{journal}");
    assert!(started_on(&core, "U-1").is_empty(), "{journal}");
    let sessions = events(&core, "session_created").filter_map(|e| e.unit.as_deref());
    assert_eq!(sessions.collect::<Vec<_>>(), ["U-2"], "{journal}");
    let queued = events(&core, "run_queued").filter_map(|e| e.unit.as_deref());
    assert_eq!(queued.collect::<Vec<_>>(), ["U-1", "U-2"], "{journal}");
    let refused: Vec<_> = events(&core, "run_refused")
        .map(|e| (e.unit.as_deref(), e.data.clone()))
        .collect();
    let reason = json!({"reason": "unknown requirement field `gpu`"});
    assert_eq!(refused, [(Some("U-3"), Some(reason))], "{journal}");
    let added = events(&core, "inbox_item_added").filter_map(|e| e.data.as_ref());
    let named: Vec<_> = added.map(|data| (&data["subject"], &data["title"])).collect();
    let title = json!("A device is needed for run 1: OS Windows, programs [], memory 0 MB");
    assert_eq!(named, [(&json!("U-1"), &title)], "{journal}");

    // The fleet of the driver is made from the devices connected before it is built.
    drop(driver);
    connect_device(&mut core, &config, "win-a", "sample")?;
    let driver = build_driver(&mut core, options())?;
    let mut driver = with_local_desk(&mut core, driver, "sample", &config)?;
    turn_until_started(&mut core, &mut driver, "U-1");
    let journal = format!("{:#?}", core.events_after(0));
    assert_eq!(started_on(&core, "U-1"), ["win-a"], "{journal}");
    assert_eq!(waiting_from_events(core.events_after(0)), [], "{journal}");
    Ok(())
}
