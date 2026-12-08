//! End to end: a project that requires linux and windows merges a unit only through a green gate on its windows device (R-133).
#![cfg(target_os = "linux")]

use kapel::localdevices::connect_device;
use kapel::serve::{ServeOptions, build_driver, with_local_desk};
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_model::{RunOutcome, UnitStatus};
use kapel_wire::device::device_event;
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
required_systems = ["linux", "windows"]
env_version = "1"
gate = [{ name = "a", run = "test -f b.txt", windows = true, timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// A stand-in ssh answering like a Windows device: it fails every sh command, writes and removes files,
/// runs git and the marked step here, and while its marker `.red` exists it spoils the folder of the step first.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in
powershell*OSVersion*) echo os=windows; echo os_version=10.0;;
powershell*FreePhysicalMemory*) echo total_mib=8192; echo free_mib=8000; echo cpu_percent=1;;
powershell*TotalPhysicalMemory*) echo memory_mib=8192;;
powershell*NumberOfLogicalProcessors*) echo cores=4; echo cpu_model=cpu-y;;
powershell*claude_version=*) echo 'claude_version=2.1.0 (Claude Code)';;
powershell*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
'set '*'&& git '*) LC_ALL=C exec sh -c "git ${last##*&& git }";;
'cd /d '*) folder=${last#*\"}; run=${last#*/c \"}; cd "${folder%%\"*}" || exit 255
    [ -e "$0.red" ] && rm b.txt
    run=${run% 2>&1}; exec sh -c "${run%\"}";;
powershell*'::Create('*) file=${last#*"Create('"}; cat > "${file%%\'*}";;
powershell*Remove-Item*) file=${last#*"-LiteralPath '"}; rm -f "${file%%\'*}";;
'rmdir '*) ;;
*) exit 1;;
esac
"#;

/// The reviewer is the session whose prompt names the verdict; any other prompt gets the work done.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            echo b > b.txt && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
            answer=done ;;
    esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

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

/// Serves the project until the unit is done or its gate is red, and checks which of the two it was.
fn serve(case: &str, red: bool) -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-serve-systems-{case}-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"])
        .arg(&dir.0)
        .args([PROJECT, PLAN, SSH, CLAUDE]);
    assert!(sh.status()?.success());
    if red {
        std::fs::write(dir.0.join("ssh.red"), "")?;
    }
    let config = format!(
        "usage_assumed_percent = 10\n[[ssh_device]]\nid = 'win-a'\nuser = 'builder'\naddress = 'host.example'\n\
         key = '{0}/test-key'\nssh = '{0}/ssh'\nroot = '{0}/root'\nprojects = ['sample']\nenv_version = '0.1'\n",
        dir.0.display()
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    connect_device(&mut core, &config, "win-a", "sample")?;
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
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
    let done = |core: &Core| {
        let mut units = core.units().into_iter();
        units.any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done))
    };
    let gated = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "gate_result");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !(done(&core) || red && gated(&core)) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.data)).collect();
    assert_eq!(done(&core), !red, "journal: {kinds:#?}");
    let expected = if red { RunOutcome::Red } else { RunOutcome::Green };
    let marks = events.iter().filter(|e| e.kind == "system_gate_result");
    let windows: Vec<_> = marks
        .filter_map(|e| e.data.as_ref().filter(|data| data["system"] == "windows"))
        .map(|data| data["mark"]["outcome"].clone())
        .collect();
    assert_eq!(windows, [json!(expected)], "{kinds:#?}");
    let gates = events.iter().filter(|e| e.kind == "gate_result");
    let outcomes: Vec<_> = gates
        .filter_map(|e| Some(e.data.as_ref()?["outcome"].clone()))
        .collect();
    assert_eq!(outcomes, [json!(expected)], "{kinds:#?}");
    assert_eq!(events.iter().any(|e| e.kind == "merged"), !red, "{kinds:#?}");
    let mut git = Command::new("git");
    git.arg("-C").arg(dir.0.join("repo"));
    assert_eq!(
        git.args(["cat-file", "-e", "main:b.txt"]).output()?.status.success(),
        !red
    );
    Ok(())
}

#[test]
fn a_green_windows_step_lets_the_unit_be_merged() -> R {
    serve("green", false)
}

#[test]
fn a_red_windows_step_gives_a_red_gate_and_no_merge() -> R {
    serve("red", true)
}
