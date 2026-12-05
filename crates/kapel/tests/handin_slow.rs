//! End to end: the served program keeps turning while a hand-in is read from an ssh device (R-010, R-072).
#![cfg(target_os = "linux")]

use kapel::drive::Driver;
use kapel::remoteconnect::connect;
use kapel::serve::{ServeOptions, build_with, with_ssh_desk};
use kapel_core::core::Core;
use kapel_journal::{Event, Recorded};
use kapel_model::{Role, UnitStatus};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The upper limit of a wait for an event, generous for a loaded machine; the wait ends on the event.
const LIMIT: Duration = Duration::from_secs(120);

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
/// The listing of the unit folder for the hand-in notes itself in `.calls` and waits for the file `release`;
/// after about 60 s, or when the temp folder is gone, it gives up as unreachable.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in
*stand-claude*) exec sh -c "$last";;
*ls-remote*--symref*U-1*)
    echo call >> "$0.calls"
    dir=${0%/*}
    n=0
    while [ ! -e "$dir/release" ]; do
        n=$((n + 1)); [ -d "$dir" ] && [ "$n" -le 1200 ] || exit 255
        sleep 0.05
    done
    exec sh -c "$last";;
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
*loadavg*) printf 'MemTotal: 8388608 kB\nMemAvailable: 8000000 kB\n0.00 0.00 0.00 1/1 1\n';;
*) exec sh -c "$last";;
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

/// A temp folder that is removed when dropped, also when an assert fails; that also ends a waiting stand-in.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// While the stand-in ssh holds the read, a turn must not wait for it: it would wait for the stand-in's give-up.
const READ_PENDING: Duration = Duration::from_secs(10);

/// One turn of the driver, which must take less than `patience`.
fn turn(core: &mut Core, driver: &mut Driver, patience: Duration) {
    let started = Instant::now();
    driver.turn(core);
    assert!(started.elapsed() < patience, "a turn waited for ssh");
    std::thread::sleep(Duration::from_millis(50));
}

/// Turns the driver until `reached`, for at most the limit; the journal tells why it was not.
fn turn_until(core: &mut Core, driver: &mut Driver, patience: Duration, reached: impl Fn(&Core) -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !reached(core) && Instant::now() < deadline {
        turn(core, driver, patience);
    }
    assert!(reached(core), "journal: {:#?}", core.events_after(0));
}

fn events<'a>(core: &'a Core, kind: &'a str) -> impl Iterator<Item = &'a Event> {
    (core.events_after(0).iter().map(Recorded::event)).filter(move |e| e.kind == kind)
}

#[test]
fn turns_return_while_a_remote_hand_in_is_read_and_the_unit_is_done_after() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-handin-slow-{}", std::process::id())));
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
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("stand-claude").to_string_lossy().into_owned(),
    };
    let driver = build_with(&mut core, options, None, Some(remote))?;
    let mut driver = with_ssh_desk(&mut core, driver, "sample", &config, "dev-a")?;

    let calls = dir.0.join("ssh.calls");
    turn_until(&mut core, &mut driver, READ_PENDING, |_| calls.exists());
    for _ in 0..40 {
        turn(&mut core, &mut driver, READ_PENDING);
    }
    // One read waits on the device; nothing is handed in, nudged or given up meanwhile.
    assert_eq!(std::fs::read_to_string(&calls)?, "call\n");
    for kind in ["result_handed_in", "executor_nudged", "session_dropped"] {
        let of_unit = events(&core, kind).filter(|e| e.unit.is_some());
        assert_eq!(of_unit.count(), 0, "{kind}: {:#?}", core.events_after(0));
    }

    std::fs::write(dir.0.join("release"), "")?;
    // Nothing holds the read now: the turns that merge the unit are slow on a loaded machine, and only the limit bounds them.
    let done =
        |core: &Core| (core.units().iter()).any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done));
    turn_until(&mut core, &mut driver, LIMIT, done);
    assert_eq!(events(&core, "result_handed_in").count(), 1);
    let reviewers = events(&core, "session_created").filter(|e| e.who.role == Role::Reviewer);
    assert_eq!(reviewers.count(), 1, "{:#?}", core.events_after(0));
    Ok(())
}
