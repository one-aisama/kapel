//! A rollback of a version goes through the merge gate and the queue like a unit (R-082).

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_journal::{Event, Recorded};
use kapel_project::localproject::LocalProject;
use kapel_runs::local::{Limiter, Step};
use kapel_wire::buildloop::Signal;
use kapel_wire::rollbackbranch::revert_branch;
use serde_json::{Value, json};

use crate::mergejob::{MergeAsk, Ran, Settled, settle, spawn_merge};

/// The running rollback merge with the bad version it takes back; at most one runs.
#[derive(Default)]
pub struct Rollbacks {
    running: Option<(String, JoinHandle<Ran>)>,
}

impl Rollbacks {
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
        if let Some((bad, thread)) = self.running.take() {
            if !thread.is_finished() {
                self.running = Some((bad, thread));
                return;
            }
            let ran = thread.join().map_err(|_| "the merge thread panicked".to_owned());
            // The signals of the loop are dropped: a rollback is no plan unit.
            let failed = match ran.map_or_else(Settled::Held, |ran| settle(core, ran)) {
                Settled::Signals(signals) if signals.iter().any(|s| matches!(s, Signal::Merged { .. })) => None,
                Settled::Signals(_) => Some("the merge gate is red or the merge conflicts".to_owned()),
                Settled::Held(why) => Some(why),
                Settled::Retry(_) | Settled::Left => return,
            };
            match failed {
                None => note(core, &project.name, "rollback_merged", json!({"version": bad})),
                Some(reason) => note(
                    core,
                    &project.name,
                    "rollback_failed",
                    json!({"version": bad, "reason": reason}),
                ),
            }
        }
        let Some((of, bad)) = pending(core.events_after(0), &project.name) else {
            return;
        };
        let name = format!("rollback-{bad}");
        // A branch left by an earlier try is dropped, so the revert starts fresh.
        let mut drop_branch = Command::new("git");
        drop_branch
            .arg("-C")
            .arg(repo)
            .args(["update-ref", "-d", &format!("refs/heads/unit/{name}")]);
        drop(drop_branch.output());
        let main = &project.main_branch;
        let commits = (
            commit_of(core.events_after(0), &project.name, &of),
            commit_of(core.events_after(0), &project.name, &bad),
        );
        let change = match commits {
            (Some(good), Some(bad_commit)) => {
                revert_branch(repo, main, &good, &bad_commit, &name).map_err(|e| e.to_string())
            }
            _ => Err("a version of the rollback has no commit".to_owned()),
        };
        let change = match change {
            Ok(change) => change,
            Err(reason) => {
                return note(
                    core,
                    &project.name,
                    "rollback_failed",
                    json!({"version": bad, "reason": reason}),
                );
            }
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let folder = units.join(format!(
            "merge-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let ask = MergeAsk {
            project: project.name.clone(),
            repo: repo.to_path_buf(),
            folder,
            main_branch: main.clone(),
            unit: name,
            change,
            code_map: project.code_map.as_ref().map(Into::into),
        };
        self.running = Some((bad, spawn_merge(ask, steps.to_vec(), limiter.clone())));
    }
}

/// The versions `of` and `bad` of the first restore of the project that has no later end.
fn pending(events: &[Recorded], project: &str) -> Option<(String, String)> {
    events.iter().enumerate().find_map(|(at, recorded)| {
        let e = recorded.event();
        let text = |key: &str| e.data.as_ref()?.get(key)?.as_str().map(str::to_owned);
        let (of, bad) = (text("of")?, text("bad")?);
        let ended = |later: &Recorded| {
            let later = later.event();
            let same = later.data.as_ref().and_then(|d| d.get("version")?.as_str()) == Some(bad.as_str());
            later.project == project && same && matches!(later.kind.as_str(), "rollback_merged" | "rollback_failed")
        };
        let open = e.kind == "version_restored" && e.project == project;
        (open && !events[at + 1..].iter().any(ended)).then_some((of, bad))
    })
}

/// The commit the published or restored `version` of the project holds.
fn commit_of(events: &[Recorded], project: &str, version: &str) -> Option<String> {
    events.iter().map(Recorded::event).find_map(|e| {
        let data = e.data.as_ref()?;
        let held = matches!(e.kind.as_str(), "version_published" | "version_restored") && e.project == project;
        (held && data.get("version")?.as_str()? == version).then(|| data.get("commit")?.as_str().map(str::to_owned))?
    })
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

    #[test]
    fn a_restore_is_pending_until_its_end_is_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pending-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        note(
            &mut core,
            "p",
            "version_restored",
            json!({"version": "0.1.2", "of": "0.1.0", "bad": "0.1.1"}),
        );
        let found = pending(core.events_after(0), "p");
        assert_eq!(found, Some(("0.1.0".to_owned(), "0.1.1".to_owned())));
        assert_eq!(pending(core.events_after(0), "q"), None);
        note(
            &mut core,
            "p",
            "rollback_failed",
            json!({"version": "0.1.1", "reason": "x"}),
        );
        assert_eq!(pending(core.events_after(0), "p"), None);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
