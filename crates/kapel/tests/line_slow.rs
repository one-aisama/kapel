//! End to end: the served program keeps turning while a line starts on an ssh device (R-010, R-064).
#![cfg(target_os = "linux")]

use kapel::drive::Driver;
use kapel::remoteconnect::connect;
use kapel::serve::{ServeOptions, build_with, with_ssh_desk};
use kapel_core::core::Core;
use kapel_journal::{Event, Recorded};
use kapel_metrics::{EventView, attempts_per_unit};
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_wire::unitcounter::unit_counter;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The upper limit of a wait for an event, generous for a loaded machine; the wait ends on the event.
const LIMIT: Duration = Duration::from_secs(120);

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
/// The creation of the unit folder fails once if `.fail` lies beside it; else it notes `.blocked` and waits for
/// the file `release`. It gives up as unreachable after at least 600 s (counted pauses, so a slow machine only
/// makes it longer), so a turn that waits for it fails, or at once when its folder is removed.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in
*stand-claude*) exec sh -c "$last";;
*--bare*U-1.git*)
    if [ -e "$0.fail" ]; then rm "$0.fail"; echo 'stand-in: no route' >&2; exit 255; fi
    : > "$0.blocked"
    n=0
    while [ ! -e "${0%/*}/release" ]; do
        n=$((n + 1)); [ -d "${0%/*}" ] && [ "$n" -le 12000 ] || exit 255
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

/// The temp project and the stand-ins, and its core and driver pinned to the ssh device.
fn served(name: &str) -> Result<(Dir, Core, Driver), Box<dyn std::error::Error>> {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-line-slow-{}-{name}", std::process::id())));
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
    let driver = with_ssh_desk(&mut core, driver, "sample", &config, "dev-a")?;
    Ok((dir, core, driver))
}

fn done(core: &Core) -> bool {
    (core.units().iter()).any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done))
}

/// One turn of the driver, which must not wait for ssh.
fn turn(core: &mut Core, driver: &mut Driver) {
    let started = Instant::now();
    driver.turn(core);
    assert!(started.elapsed() < TURN_BOUND, "a turn waited for ssh");
    std::thread::sleep(Duration::from_millis(50));
}

/// Turns the driver until `reached`, for at most the limit; the journal tells why it was not.
fn turn_until(core: &mut Core, driver: &mut Driver, reached: impl Fn(&Core) -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !reached(core) && Instant::now() < deadline {
        turn(core, driver);
    }
    assert!(reached(core), "journal: {:#?}", core.events_after(0));
}

/// The events an executor session gave.
fn of_executor(core: &Core) -> impl Iterator<Item = &Event> {
    (core.events_after(0).iter().map(Recorded::event)).filter(|e| e.who.role == Role::Executor)
}

#[test]
fn turns_return_while_the_unit_folder_is_made_and_the_session_starts_after() -> R {
    let (dir, mut core, mut driver) = served("blocked")?;
    turn_until(&mut core, &mut driver, |_| dir.0.join("ssh.blocked").exists());
    for _ in 0..20 {
        turn(&mut core, &mut driver);
    }
    // The executor session is asked for on the device and has not started.
    let seen = of_executor(&core).map(|e| (e.kind.as_str(), e.device.as_deref()));
    assert_eq!(seen.collect::<Vec<_>>(), [("session_created", Some("dev-a"))]);
    std::fs::write(dir.0.join("release"), "")?;
    turn_until(&mut core, &mut driver, done);
    Ok(())
}

#[test]
fn a_failed_creation_of_the_unit_folder_is_a_run_with_no_result_and_a_retry() -> R {
    let (dir, mut core, mut driver) = served("fails")?;
    std::fs::write(dir.0.join("ssh.fail"), "")?;
    std::fs::write(dir.0.join("release"), "")?;
    turn_until(&mut core, &mut driver, done);
    let events = core.events_after(0);
    let first = (events.iter().map(Recorded::event)).find(|e| e.kind == "run_finished");
    assert_eq!(first.and_then(|e| e.outcome), Some(RunOutcome::NoResult), "{events:#?}");
    let dropped = of_executor(&core).find(|e| e.kind == "session_dropped");
    let reason = dropped.and_then(|e| e.data.as_ref()?["reason"].as_str());
    assert!(reason.is_some_and(|r| r.contains("stand-in: no route")), "{events:#?}");
    let created = of_executor(&core).filter(|e| e.kind == "session_created");
    assert_eq!(created.count(), 2);
    // The failed run is no attempt of the unit and no red: of its two runs only the green one counts.
    let all = || events.iter().map(Recorded::event);
    let queued = all().filter(|e| e.kind == "run_queued" && e.unit.is_some());
    assert_eq!(queued.count(), 2, "{events:#?}");
    assert!(all().all(|e| e.outcome != Some(RunOutcome::Red)), "{events:#?}");
    let views: Vec<EventView> = events.iter().map(EventView::from).collect();
    let unit = ("sample".to_string(), "U-1".to_string());
    assert_eq!(attempts_per_unit(&views).get(&unit), Some(&1), "{events:#?}");
    let failures = unit_counter(events, "sample", "U-1")?;
    assert_eq!(
        (failures.counter.failures, failures.returns_left),
        (0, 3),
        "{events:#?}"
    );
    Ok(())
}
