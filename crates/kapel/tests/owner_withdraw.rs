//! The owner withdraws a running unit over the client link of `kapel serve --project` (R-047, R-021).
#![cfg(unix)]

use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_link::{Action, Job, JobState, Link, Page, Query};
use kapel_model::{Role, UnitStatus};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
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
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The stand-in claude: the session of the unit writes its process id to the file `$OUT`, commits nothing and
/// keeps its turn open. It no longer reads its input, so only a kill ends it before the sleep does.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 1.0.0; exit 0; }
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$PWD" in */U-1) ;; *) continue ;; esac
    echo '{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"1.0.0","capabilities":[]}'
    echo $$ > "$OUT.part" && mv "$OUT.part" "$OUT"
    exec sleep 300
done
"#;

/// Builds the temp project and the stand-in programs of the device check; a child writes the scripts, so this
/// process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" "$1/bin" && printf '%s' "$4" > "$1/bin/claude" &&
printf '#!/bin/sh\necho 1.0\n' > "$1/bin/bwrap" && cp "$1/bin/bwrap" "$1/bin/socat" && chmod +x "$1"/bin/* &&
mkdir "$1/kapel" && echo 'usage_assumed_percent = 10' > "$1/kapel/config.toml" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

const WAIT: Duration = Duration::from_secs(60);

/// The served core, once started, and its temp folder; both go away also after a failed assert.
struct Served(Option<Child>, PathBuf);

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(core) = &mut self.0 {
            drop(core.kill());
            drop(core.wait());
        }
        drop(std::fs::remove_dir_all(&self.1));
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) -> R {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > WAIT {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// The active jobs of the unit on the jobs page of the project.
fn jobs_of_unit(link: &mut CoreLink) -> R<Vec<Job>> {
    let query = Query::ProjectJobs {
        project: "sample".into(),
    };
    let Page::ProjectJobs(jobs) = link.page(&query).map_err(|e| format!("{e:?}"))? else {
        return Err("no jobs page".into());
    };
    let of_unit = jobs.active.into_iter().filter(|job| job.unit.as_deref() == Some("U-1"));
    Ok(of_unit.collect())
}

#[test]
fn a_running_unit_is_withdrawn_by_the_owner() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-owner-withdraw-{}", std::process::id()));
    let mut served = Served(None, dir.clone());
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir).args([PROJECT, PLAN, CLAUDE]);
    assert!(sh.status()?.success());
    let (journal, socket, out) = (dir.join("j.jsonl"), dir.join("s.sock"), dir.join("out"));
    let (repo, log) = (dir.join("repo"), dir.join("core.log"));
    let mut path = dir.join("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let kapel = env!("CARGO_BIN_EXE_kapel");
    let mut serve = Command::new(kapel);
    serve.arg("serve").arg("--journal").arg(&journal);
    serve.arg("--socket").arg(&socket).arg("--project").arg(&repo);
    serve.env("PATH", path).env("HOME", &dir).env("OUT", &out);
    serve.env("XDG_CONFIG_HOME", &dir).env("XDG_DATA_HOME", &dir);
    serve.stdout(Stdio::null()).stderr(std::fs::File::create(&log)?);
    let core = served.0.insert(serve.spawn()?);
    let read_log = || std::fs::read_to_string(&log).unwrap_or_default();

    let running = wait_for("the executor session", || out.exists());
    running.map_err(|e| format!("{e}; the core: {}", read_log()))?;
    let pid = std::fs::read_to_string(&out)?.trim().to_string();
    let alive = || {
        let mut probe = Command::new("sh");
        probe.args(["-c", r#"kill -0 "$1" 2>/dev/null"#, "sh", &pid]);
        probe.status().map(|status| status.success())
    };
    assert!(alive()?);
    let mut link = CoreLink::new(socket.clone(), Duration::from_secs(5));
    let before = jobs_of_unit(&mut link)?;
    assert!(before.iter().any(|job| job.state == JobState::Running), "{before:?}");
    // The executor committed nothing, so the branch is put into the repository here: it has to go.
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(&repo).args(args).status();
    let branch = ["show-ref", "--verify", "--quiet", "refs/heads/unit/U-1"];
    assert!(git(&["branch", "-f", "unit/U-1", "main"])?.success());

    let withdraw = Action::WithdrawUnit {
        project: "sample".into(),
        unit: "U-1".into(),
        reason: "no longer needed".into(),
    };
    let done = link.act(&withdraw);
    assert!(done.is_ok(), "{done:?}; the core: {}", read_log());
    let ended = wait_for("the end of the executor process", || matches!(alive(), Ok(false)));
    ended.map_err(|e| format!("{e}; the core: {}", read_log()))?;
    let gone = wait_for("the removal of the branch", || {
        git(&branch).is_ok_and(|status| status.code() == Some(1))
    });
    gone.map_err(|e| format!("{e}; the core: {}", read_log()))?;
    let after = jobs_of_unit(&mut link)?;
    assert!(after.is_empty(), "{after:?}");

    let stop = Command::new(kapel).arg("stop").arg("--socket").arg(&socket).output()?;
    assert!(stop.status.success(), "{stop:?}");
    wait_for("the end of the core", || matches!(core.try_wait(), Ok(Some(_))))?;
    let journal = Core::open(&journal)?;
    let status = State::from_events(journal.events_after(0)).status_in("sample", "U-1");
    assert_eq!(status, Some(UnitStatus::Dropped));
    let of_unit = |kind: &str| {
        let events = journal.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.kind == kind && e.unit.as_deref() == Some("U-1"))
            .collect::<Vec<_>>()
    };
    let started: Vec<_> = of_unit("run_started").iter().filter_map(|e| e.run.clone()).collect();
    let cancelled: Vec<_> = of_unit("run_cancelled")
        .iter()
        .filter_map(|e| Some(e.data.as_ref()?.get("run")?.as_u64()?.to_string()))
        .collect();
    assert!(!started.is_empty());
    assert_eq!(cancelled, started);
    let withdrawn = of_unit("unit_withdrawn");
    assert_eq!(withdrawn.len(), 1, "{withdrawn:?}");
    assert_eq!(withdrawn[0].who.role, Role::Owner);
    Ok(())
}
