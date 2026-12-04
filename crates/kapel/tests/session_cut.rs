//! End to end: an executor session cut off on an answering ssh device is retried with no result (R-064).
#![cfg(target_os = "linux")]

use kapel::remoteconnect::connect;
use kapel::serve::{ServeOptions, build_with, with_ssh_desk};
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_metrics::{EventView, attempts_per_unit};
use kapel_model::{RunOutcome, UnitStatus};
use kapel_wire::unitcounter::unit_counter;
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
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// A stand-in ssh: it answers the probe and the load like a Linux device and runs every other command here.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in
*stand-claude*) exec sh -c "$last";;
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo claude_version=2.1.0;;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
*loadavg*) printf 'MemTotal: 8388608 kB\nMemAvailable: 8000000 kB\n0.00 0.00 0.00 1/1 1\n';;
*) exec sh -c "$last";;
esac
"#;

/// The first executor session (its prompt tells how to hand in) ends after reading it, with no result; the next one
/// gets the work done. The sub-center and any other session only end their turns.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *'## Hand-in'*)
            [ -e "$0.cut" ] || { : > "$0.cut"; exit 0; }
            echo b > b.txt && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
            answer=done ;;
        *) answer=ready ;;
    esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"2.1.0","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

/// Builds the temp project and the stand-ins; a child writes the scripts, so this process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/ssh" && printf '%s' "$5" > "$1/stand-claude" &&
chmod +x "$1/ssh" "$1/stand-claude" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && echo a > a.txt && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[test]
fn a_session_cut_off_on_an_answering_device_is_retried_with_no_result() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-session-cut-{}", std::process::id())));
    let mut sh = Command::new("timeout");
    sh.args(["60", "sh", "-c", SETUP, "sh"])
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
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("stand-claude").to_string_lossy().into_owned(),
    };
    let driver = build_with(&mut core, options, None, Some(remote))?;
    let mut driver = with_ssh_desk(&mut core, driver, "sample", &config, "dev-a")?;
    let done = |core: &Core| {
        let mut units = core.units().into_iter();
        units.any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done))
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done(&core) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<&Event> = core.events_after(0).iter().map(|r| r.event()).collect();
    assert!(done(&core), "journal: {events:#?}");

    let of_kind = |kind: &'static str| events.iter().filter(move |e| e.kind == kind);
    let returned: Vec<_> = of_kind("run_returned").collect();
    assert_eq!(returned.len(), 1, "{events:#?}");
    let data = returned[0].data.as_ref().ok_or("run_returned without data")?;
    assert_eq!(data["cause"], "device_lost");
    let run = data["run"].as_u64().ok_or("run_returned without a run")?.to_string();
    let ends: Vec<_> = of_kind("run_finished")
        .filter(|e| e.run.as_ref() == Some(&run))
        .map(|e| e.outcome)
        .collect();
    assert_eq!(ends, [Some(RunOutcome::NoResult)], "{events:#?}");
    // The device answered all along: it never left the pool.
    assert_eq!(of_kind("device_vanished").count(), 0, "{events:#?}");
    let executors = of_kind("session_created").filter(|e| e.data.as_ref().is_some_and(|d| d["role"] == "executor"));
    assert_eq!(executors.count(), 2, "{events:#?}");
    let stuck = json!(UnitStatus::Stuck);
    assert!(
        events
            .iter()
            .all(|e| e.data.as_ref().and_then(|d| d.get("status")) != Some(&stuck))
    );
    // The cut run is no attempt of the unit and no red: of its two runs only the green one counts.
    assert_eq!(of_kind("run_queued").filter(|e| e.unit.is_some()).count(), 2);
    assert!(events.iter().all(|e| e.outcome != Some(RunOutcome::Red)), "{events:#?}");
    let views: Vec<EventView> = core.events_after(0).iter().map(EventView::from).collect();
    let unit = ("sample".to_string(), "U-1".to_string());
    assert_eq!(attempts_per_unit(&views).get(&unit), Some(&1), "{events:#?}");
    let failures = unit_counter(core.events_after(0), "sample", "U-1")?;
    assert_eq!(
        (failures.counter.failures, failures.returns_left),
        (0, 3),
        "{events:#?}"
    );
    Ok(())
}
