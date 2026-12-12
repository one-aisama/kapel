//! A rollback of a version goes through the merge gate and the queue like a unit (R-082).

use std::path::Path;
use std::process::Command;
use std::thread::JoinHandle;

use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_merge::version::Version;
use kapel_model::RunOutcome;
use kapel_project::localproject::LocalProject;
use kapel_runs::local::{Limiter, Step};
use kapel_runs::run::RunId;
use kapel_wire::buildloop::Signal;
use kapel_wire::mergerun::still_stops_move;
use kapel_wire::rollbackbranch::revert_branch;
use kapel_wire::versions::{fail_rollback, pending_rollbacks, restore_version};
use serde_json::{Value, json};

use crate::gatejob::quarantined;
use crate::gaterun;
use crate::latewrites;
use crate::mergejob::{Checked, MergeAsk, Ran, Settled, settle, spawn_merge};
use crate::mergestack::{tell, withdraw_notice};
use crate::retryplace::device_name;
use crate::suite::Suites;

/// The running rollback merge with the bad version it takes back; at most one runs.
#[derive(Default)]
pub struct Rollbacks {
    running: Option<Running>,
    /// Whether the rollback merge gate runs left open by the previous process are ended.
    swept: bool,
    /// The files of the checkout of main that stopped the move of the last rollback merge.
    dirty: Option<Vec<String>>,
}

/// The restored and the bad version, the run list entry of the merge gate and the merge thread.
type Running = (Version, Version, Option<RunId>, JoinHandle<Ran>);

impl Rollbacks {
    pub(crate) fn resting(&self) -> bool {
        self.swept && self.running.is_none() && self.dirty.is_none()
    }

    /// Settles a finished rollback merge, then starts the next pending rollback if none runs.
    pub fn step(
        &mut self,
        core: &mut Core,
        repo: &Path,
        units: &Path,
        project: &LocalProject,
        steps: &[Step],
        limiter: &Limiter,
    ) {
        // Never while a merge runs: its own entry is open then.
        if !self.swept && self.running.is_none() {
            self.swept = noted(gaterun::end_left_rollbacks(core, &project.name)).is_some();
        }
        if let Some((of, bad, run, thread)) = self.running.take() {
            if !thread.is_finished() {
                self.running = Some((of, bad, run, thread));
                return;
            }
            let ran = thread.join().map_err(|_| "the merge thread panicked".to_owned());
            let outcome = match ran.as_ref().map(|ran| &ran.result) {
                Ok(Ok(Checked::Merged { gate, .. })) => gate.outcome(),
                _ => RunOutcome::NoResult,
            };
            if let Some(run) = run {
                noted(gaterun::end(core, &project.name, run, outcome));
            }
            // The signals of the loop are dropped: a rollback is no plan unit.
            let failed = match ran.map_or_else(Settled::Held, |ran| settle(core, ran)) {
                Settled::Signals(signals) if signals.iter().any(|s| matches!(s, Signal::Merged { .. })) => None,
                Settled::Signals(_) => Some("the merge gate is red or the merge conflicts".to_owned()),
                Settled::Held(why) => Some(why),
                // No failure: the rollback stays pending until the checkout is clean (R-041).
                Settled::Dirty(why, files) => {
                    let data = json!({"reason": why, "files": &files, "version": bad.to_string()});
                    note(core, &project.name, "merge_blocked", data);
                    tell(core, repo, &project.name, &files);
                    self.dirty = Some(files);
                    return;
                }
                Settled::Retry(_) | Settled::Left => return,
            };
            // Stable changes only now, after the revert is in main.
            let restored = match failed {
                None => restore_version(core, &project.name, bad, of).map_err(|e| e.to_string()),
                Some(reason) => Err(reason),
            };
            match restored {
                Ok(_) => {
                    let data = json!({"version": bad.to_string()});
                    note(core, &project.name, "rollback_merged", data);
                    withdraw_notice(core, &project.name);
                    latewrites::withdraw_if_clean(core, repo, &project.name);
                }
                Err(reason) => failed_note(core, &project.name, bad, &reason),
            }
        }
        let Some((of, bad)) = pending_rollbacks(core.events_after(0), &project.name).next() else {
            return;
        };
        if let Some(files) = &self.dirty {
            match still_stops_move(repo, &project.main_branch, files) {
                // A merge that moved main takes the shared notice back.
                Ok(true) => return tell(core, repo, &project.name, files),
                Ok(false) => {
                    withdraw_notice(core, &project.name);
                    latewrites::withdraw_if_clean(core, repo, &project.name);
                }
                Err(error) => return eprintln!("kapel: the checkout of main cannot be asked: {error}"),
            }
            self.dirty = None;
        }
        let name = format!("rollback-{bad}");
        // A branch left by an earlier try is dropped, so the revert starts fresh.
        let mut drop_branch = Command::new("git");
        drop_branch
            .arg("-C")
            .arg(repo)
            .args(["update-ref", "-d", &format!("refs/heads/unit/{name}")]);
        drop(drop_branch.output());
        let main = &project.main_branch;
        let commit = |v: Version| commit_of(core.events_after(0), &project.name, &v.to_string());
        let commits = commit(of).zip(commit(bad));
        let change = match commits {
            Some((good, bad_commit)) => revert_branch(repo, main, &good, &bad_commit, &name).map_err(|e| e.to_string()),
            None => Err("a version of the rollback has no commit".to_owned()),
        };
        let change = match change {
            Ok(change) => change,
            Err(reason) => return failed_note(core, &project.name, bad, &reason),
        };
        let folder = units.join(format!("merge-{name}-{}", std::process::id()));
        let ask = MergeAsk {
            project: project.name.clone(),
            repo: repo.to_path_buf(),
            folder,
            main_branch: main.clone(),
            env_version: project.env_version.clone(),
            unit: name,
            change,
            code_map: project.code_map.as_ref().map(Into::into),
            base: None,
            prepared: Default::default(),
            suites: Suites::of(project, core.events_after(0)),
            trailers: None,
            from_journal: quarantined(core.events_after(0), &project.name),
        };
        let device = device_name(None);
        let run = noted(gaterun::begin_rollback(core, &project.name, &ask.unit, device));
        self.running = Some((of, bad, run, spawn_merge(ask, steps.to_vec(), limiter.clone())));
    }
}

/// A failed write is only printed, the fault stays set in the core (R-041).
fn noted<T>(written: Result<T, CoreError>) -> Option<T> {
    let print = |error: &CoreError| eprintln!("kapel: an event is not recorded: {error}");
    written.inspect_err(print).ok()
}

/// The commit the published or restored `version` of the project holds.
fn commit_of(events: &[Recorded], project: &str, version: &str) -> Option<String> {
    events.iter().map(Recorded::event).find_map(|e| {
        let data = e.data.as_ref()?;
        let held = matches!(e.kind.as_str(), "version_published" | "version_restored") && e.project == project;
        (held && data.get("version")?.as_str()? == version).then(|| data.get("commit")?.as_str().map(str::to_owned))?
    })
}

fn failed_note(core: &mut Core, project: &str, bad: Version, reason: &str) {
    if let Err(error) = fail_rollback(core, project, bad, reason) {
        eprintln!("kapel: the failed rollback of {bad} is not recorded: {error}");
    }
}

fn note(core: &mut Core, project: &str, kind: &str, data: Value) {
    let event = json!({"seq": 0, "kind": kind, "project": project, "who": {"role": "program"}, "data": data});
    let recorded = serde_json::from_value::<Event>(event).map_err(|e| e.to_string());
    if let Err(error) = recorded.and_then(|event| core.record(event).map(drop).map_err(|e| e.to_string())) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::runmirror::RunMirror;
    #[cfg(target_os = "linux")]
    use kapel_project::localproject::parse_project;
    use kapel_wire::inbox::{WaitingItem, waiting_from_events};
    #[cfg(target_os = "linux")]
    use kapel_wire::versions::{channels_from_journal, publish_version};
    #[cfg(target_os = "linux")]
    use kapel_wire::word::record_word;
    #[cfg(target_os = "linux")]
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};

    #[cfg(target_os = "linux")]
    const PROJECT: &str = "name = \"p\"\nplan = \"plan.toml\"\nrequirements = \"reqs.md\"\nmain_branch = \"main\"\n\
        units_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\non_stable_no = \"rollback\"\n\
        gate = [{ name = \"a\", run = \"true\", timeout = 60 }]\n\
        roles.executor = { model = \"m\", effort = \"low\" }\nroles.reviewer = { model = \"m\", effort = \"low\" }\n";

    #[cfg(target_os = "linux")]
    fn git(repo: &Path, args: &[&str]) -> Result<std::process::Output, std::io::Error> {
        let config = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@x",
            "-c",
            "commit.gpgsign=false",
        ];
        Command::new("git").arg("-C").arg(repo).args(config).args(args).output()
    }

    #[test]
    fn an_asked_rollback_is_pending_until_it_fails_and_the_owner_is_told() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pending-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        note(
            &mut core,
            "p",
            "version_rollback_asked",
            json!({"of": "0.1.0", "bad": "0.1.1"}),
        );
        let found: Vec<_> = pending_rollbacks(core.events_after(0), "p").collect();
        let (of, bad) = ("0.1.0".parse::<Version>(), "0.1.1".parse::<Version>());
        let (of, bad) = (of.map_err(|e| e.to_string())?, bad.map_err(|e| e.to_string())?);
        assert_eq!(found, [(of, bad)]);
        failed_note(&mut core, "p", bad, "x");
        assert_eq!(pending_rollbacks(core.events_after(0), "p").next(), None);
        let waiting = waiting_from_events(core.events_after(0));
        let told = |w: &WaitingItem| w.kind == "rollback_message" && w.title.contains("still holds the bad version");
        assert!(waiting.iter().any(told));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_no_with_rollback_takes_the_change_back_through_the_queue() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-rollback-{}", std::process::id()));
        let (repo, units) = (dir.join("repo"), dir.join("units"));
        std::fs::create_dir_all(&repo)?;
        std::fs::create_dir_all(&units)?;
        git(&repo, &["init", "-q", "-b", "main"])?;
        let mut commits = Vec::new();
        for file in ["x.txt", "y.txt"] {
            std::fs::write(repo.join(file), "1\n")?;
            git(&repo, &["add", "-A"])?;
            git(&repo, &["commit", "-qm", file])?;
            commits.push(
                String::from_utf8(git(&repo, &["rev-parse", "HEAD"])?.stdout)?
                    .trim()
                    .to_owned(),
            );
        }
        let (mut core, project) = (Core::open(&dir.join("j.jsonl"))?, parse_project(PROJECT)?);
        for (at_ms, commit) in (1..).zip(&commits) {
            let version = publish_version(&mut core, "p", commit, &[])?;
            let subject = Subject {
                project: "p".into(),
                target: version.to_string(),
            };
            let word = OwnerWord::new(
                WordKind::Version,
                "yes".into(),
                subject,
                at_ms,
                Some(Verdict::Yes),
                None,
                None,
            );
            record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
            crate::wire_versions::answer_version(
                &mut core,
                &project,
                &repo,
                &version.to_string(),
                &Limiter::default(),
            )?;
        }
        let subject = Subject {
            project: "p".into(),
            target: "0.1.1".into(),
        };
        let no = OwnerWord::new(
            WordKind::Version,
            "no".into(),
            subject,
            3,
            Some(Verdict::No),
            Some("bad".into()),
            None,
        );
        record_word(&mut core, &no.map_err(|e| format!("{e:?}"))?)?;
        crate::wire_versions::answer_version(&mut core, &project, &repo, "0.1.1", &Limiter::default())?;
        let stable = |core: &Core| channels_from_journal(core.events_after(0), "p").map(|c| c.stable);
        let before = stable(&core)?;
        assert_eq!(before.len(), 2);
        let steps = [Step {
            name: "a".into(),
            run: "true".into(),
            heavy: false,
            timeout_secs: 60,
        }];
        let (mut rollbacks, limiter) = (Rollbacks::default(), Limiter::default());
        let merged = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "rollback_merged");
        std::fs::write(repo.join("x.txt"), "owner edit\n")?;
        let kinds = |core: &Core, kind: &str| core.events_after(0).iter().filter(|r| r.event().kind == kind).count();
        for _ in 0..600 {
            rollbacks.step(&mut core, &repo, &units, &project, &steps, &limiter);
            if kinds(&core, "merge_blocked") + kinds(&core, "rollback_failed") > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        rollbacks.step(&mut core, &repo, &units, &project, &steps, &limiter);
        assert!(rollbacks.running.is_none() && kinds(&core, "rollback_failed") == 0);
        let notices = |core: &Core| {
            let waiting = waiting_from_events(core.events_after(0)).into_iter();
            let dirty = waiting.filter(|w| w.id == "dirty-main-p");
            dirty.map(|w| w.title).collect::<Vec<_>>()
        };
        assert_eq!(notices(&core).len(), 1);
        git(&repo, &["checkout", "-q", "x.txt"])?;
        let pool = kapel_device::Pool::new();
        let mut mirror = RunMirror::from_events(core.events_after(0), "p");
        let mut listed = Vec::new();
        for _ in 0..600 {
            rollbacks.step(&mut core, &repo, &units, &project, &steps, &limiter);
            mirror.follow(&mut core, &pool)?;
            listed.push(mirror.list.running_on("local").len());
            if merged(&core) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(merged(&core) && notices(&core).is_empty());
        assert_eq!((listed.first(), listed.last()), (Some(&1), Some(&0)));
        assert!(mirror.list.runs().is_empty());
        let outcomes = core.events_after(0).iter().filter_map(|r| r.event().outcome);
        assert_eq!(outcomes.collect::<Vec<_>>(), [RunOutcome::Green; 2]);
        let after = stable(&core)?;
        assert_eq!(after[..1], before[..1]);
        assert!(after.len() == 2 && after[1] > before[1]);
        assert!(git(&repo, &["cat-file", "-e", "main:x.txt"])?.status.success());
        assert!(!git(&repo, &["cat-file", "-e", "main:y.txt"])?.status.success());
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_rollback_run_left_open_by_a_restart_is_ended_and_no_other() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-left-rollback-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let (mut core, project) = (Core::open(&dir.join("j.jsonl"))?, parse_project(PROJECT)?);
        let left = gaterun::begin_rollback(&mut core, "p", "rollback-0.1.1", "local")?;
        let merge = gaterun::begin_merge(&mut core, "p", "U-1", "local")?;
        let unit_gate = gaterun::begin(&mut core, "p", "U-2", "local")?;
        Rollbacks::default().step(&mut core, &dir, &dir, &project, &[], &Limiter::default());
        let mirror = RunMirror::from_events(core.events_after(0), "p");
        assert_eq!(mirror.list.running_on("local"), [merge, unit_gate]);
        let last = core.events_after(0).last().map(Recorded::event);
        let last = last.and_then(|e| Some((e.run.clone()?, e.outcome?)));
        assert_eq!(last, Some((left.0.to_string(), RunOutcome::NoResult)));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
