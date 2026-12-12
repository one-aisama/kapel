//! The merge of a queued unit, prepared and checked in its own thread (R-041, R-076, R-077).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

use crate::busymove::{Candidate, run_over};
use crate::checkretire::record_removals;
use crate::findingsjournal::keeping_output;
use crate::fullrunjob::record_merge_checked;
use crate::gatejob::{FromJournal, judge_merge, tracked_files};
use crate::gatejudge::KnownJudge;
use crate::limiterwait::wait_while_busy;
use crate::localos::local_os;
use crate::placer::Placer;
use crate::remoteclone::RemoteRepo;
use crate::retryfit::place_fit;
use crate::retryplace::{LOCAL_DEVICE, SplitRun, device_name};
use crate::runneeds::on_local_os;
use crate::suite::{Suites, unrun};
use kapel_core::core::Core;
use kapel_gate::steps::Gate;
use kapel_journal::{Event, Recorded, Who};
use kapel_merge::queue::{Check, Entry, Queue};
use kapel_model::{Role, RunOutcome};
use kapel_runs::local::{Crashed, GateRun, Limiter, Step, run_gate_report};
use kapel_runs::run::Requirements;
use kapel_runs::sandbox::{BuildDir, Sandbox};
use kapel_runs::store::ProjectStore;
use kapel_wire::buildloop::Signal;
use kapel_wire::mergeadmit::MergeAdmitError;
use kapel_wire::mergerun::{MapTree, MergeRunError, Prepared, admit_and_move};
use kapel_wire::mergerun::{prepare_merge, remove_merge_folder};
use kapel_wire::settingslog::device_loss_retries;

/// What to merge: `change` is the unit commit held in the queue entry, `folder` a path that was
/// never used.
pub struct MergeAsk {
    /// The project's name; it picks the project store of the merge gate.
    pub project: String,
    pub repo: PathBuf,
    pub folder: PathBuf,
    pub main_branch: String,
    pub env_version: String,
    pub unit: String,
    pub change: String,
    pub code_map: Option<PathBuf>,
    /// The earlier checked merge to merge on top of, instead of the main branch tip (R-074).
    pub base: Option<String>,
    /// The listed suites of the project; each among the steps runs in parts (R-071).
    pub(crate) suites: Suites,
    /// Set by the merge thread to the new merge commit before the gate runs; `None` without one.
    pub prepared: Arc<OnceLock<Option<String>>>,
    /// The trailer lines for the end of the merge commit message, after a blank line (R-151).
    pub trailers: Option<String>,
    /// The quarantined tests and the known red the local merge gate is judged by (R-112).
    pub(crate) from_journal: FromJournal,
}

/// What the thread found; `old` is the commit the merge started from.
#[allow(
    clippy::large_enum_variant,
    reason = "one value per merge run, nearly always the large one"
)]
pub enum Checked {
    Conflict {
        old: String,
    },
    Merged {
        old: String,
        new: String,
        tree: MapTree,
        gate: Gate,
        /// The commands of the gate steps, green when the gate is.
        steps: Vec<String>,
        /// The end of the output of a failed prepare of the gate.
        prepare_output: Option<String>,
        /// The crashed steps of the gate (R-117).
        crashed: Vec<Crashed>,
        /// The tools the gate reported as missing.
        missing_tools: Vec<String>,
        /// The package version of the unit's system when the merge started.
        version: Option<u32>,
    },
}

/// The ask with what the thread found, or why it found nothing.
pub struct Ran {
    pub ask: MergeAsk,
    pub result: Result<Checked, String>,
}

/// How a checked merge was settled: the signals for the build loop, a merge to run again on the
/// moved main branch, why the unit is held, what in the checkout of main stopped the move, or that
/// it left the queue while the merge ran.
#[derive(Debug)]
pub enum Settled {
    Signals(Vec<Signal>),
    Retry(String),
    Held(String),
    /// The refusal and the files of the checkout of main that stopped the move (R-041).
    Dirty(String, Vec<String>),
    /// Nothing is recorded and the unit is not held: it merges after it enters the queue again (R-134).
    Left,
}

/// Merges and runs `steps` on the merged tree in a new thread. The queue, the journal and the
/// main branch are left to the caller: the core cannot be sent into a thread.
pub fn spawn_merge(ask: MergeAsk, steps: Vec<Step>, limiter: Limiter) -> JoinHandle<Ran> {
    spawn_merge_flagged(ask, steps, limiter, None, Arc::default(), (None, BTreeMap::new()))
}

/// [`spawn_merge`] with the package `version` of the unit's system as it is now, where the thread
/// sets `waited` when the limiter is busy (R-072). With a `place` the gate steps run on that
/// device first, and a busy device moves them to this device or a device of the `fleet` (R-064).
pub(crate) fn spawn_merge_flagged(
    ask: MergeAsk,
    steps: Vec<Step>,
    limiter: Limiter,
    version: Option<u32>,
    waited: Arc<AtomicBool>,
    (place, fleet): (Option<Arc<RemoteRepo>>, BTreeMap<String, Arc<RemoteRepo>>),
) -> JoinHandle<Ran> {
    std::thread::spawn(move || {
        let result = check_flagged(&ask, &steps, &limiter, version, &waited, (place.as_ref(), &fleet));
        let result = result.map_err(|error| error.to_string());
        Ran { ask, result }
    })
}

/// Prepares and checks the merge, and removes the merge folder if this run made it.
/// With a `place` the gate steps run on that device (R-064).
pub(crate) fn check(
    ask: &MergeAsk,
    steps: &[Step],
    limiter: &Limiter,
    place: Option<&Arc<RemoteRepo>>,
) -> Result<Checked, MergeRunError> {
    check_flagged(
        ask,
        steps,
        limiter,
        None,
        &AtomicBool::new(false),
        (place, &BTreeMap::new()),
    )
}

fn check_flagged(
    ask: &MergeAsk,
    steps: &[Step],
    limiter: &Limiter,
    version: Option<u32>,
    waited: &AtomicBool,
    (place, fleet): (Option<&Arc<RemoteRepo>>, &BTreeMap<String, Arc<RemoteRepo>>),
) -> Result<Checked, MergeRunError> {
    if let Err(error) = crate::unitsexclude::untrack_units(&ask.repo) {
        eprintln!("kapel merge: unit folders are not untracked: {error}");
    }
    let map = ask.code_map.as_deref();
    let (main, base) = (&ask.main_branch, ask.base.as_deref());
    let prepared = prepare_merge(&ask.repo, &ask.folder, main, &ask.unit, map, base)
        .and_then(|prepared| with_trailers(ask, prepared));
    let commit = match &prepared {
        Ok(Prepared::Merged { new, .. }) => Some(new.clone()),
        Ok(Prepared::Conflict { .. }) | Err(_) => None,
    };
    // An ask that is checked again keeps the commit of its first merge.
    ask.prepared.set(commit).ok();
    let checked = match prepared {
        // Refused before any folder was made: what is at that path is not this run's.
        Err(error @ (MergeRunError::BadName(_) | MergeRunError::FolderExists)) => return Err(error),
        prepared => prepared.and_then(|prepared| match prepared {
            Prepared::Conflict { old } => Ok(Checked::Conflict { old }),
            Prepared::Merged { old, new } => {
                // Read before the gate: nothing the gate writes can freshen a stale map.
                let tree = MapTree::read(&ask.folder, ask.code_map.as_deref())?;
                let run = match merge_sandbox(crate::wingate::sandbox(), &ask.project, &ask.folder) {
                    Some(sandbox) => {
                        let changed = crate::touched::changed(&ask.folder, &old, &new);
                        let known = ask.from_journal.known.as_ref();
                        let lint = known.map(|_| (tracked_files(&ask.folder), changed));
                        let job = SplitRun {
                            repo: &ask.repo,
                            folder: &ask.folder,
                            unit: &ask.unit,
                            commit: &new,
                            suites: &ask.suites,
                            judge: KnownJudge::of(ask.from_journal.clone(), lint),
                        };
                        let local = || run_local(ask, steps, (limiter, &sandbox), (&old, &new));
                        let local: Candidate<'_> = (LOCAL_DEVICE.to_owned(), Box::new(local));
                        let tools = (&job, steps, (limiter, &sandbox));
                        run_over((place, fleet), Some(local), tools, waited)
                    }
                    None => unrun(steps, false),
                };
                let GateRun {
                    gate,
                    prepare_output,
                    crashed,
                    missing_tools,
                    ..
                } = run;
                Ok(Checked::Merged {
                    old,
                    new,
                    tree,
                    gate,
                    steps: steps.iter().map(|step| step.run.clone()).collect(),
                    prepare_output,
                    crashed,
                    missing_tools,
                    version,
                })
            }
        }),
    };
    // A failed removal must not hide how the merge ended.
    remove_merge_folder(&ask.repo, &ask.folder).ok();
    remove_reports(&ask.folder);
    checked
}

/// The local merge gate. A journal with quarantined tests or a known red judges the red steps as the
/// unit gate does, the files the merge changes being those of the linter (R-112). The steps cannot
/// reach the git folder of a worktree, so for the kept outputs its `.git` file is a folder meanwhile.
fn run_local(
    ask: &MergeAsk,
    steps: &[Step],
    (limiter, sandbox): (&Limiter, &Sandbox),
    (old, new): (&str, &str),
) -> GateRun {
    let changed = crate::touched::changed(&ask.folder, old, new);
    run_known(
        &ask.folder,
        steps,
        (&ask.suites, &ask.from_journal),
        (limiter, sandbox, None),
        changed,
    )
}

/// Runs `steps` in `folder` judged by `journal`; `changed` are the files the linter may not excuse,
/// `None` when unknown. A full run has no unit, so for it `changed` is an empty list (R-112).
pub(crate) fn run_known(
    folder: &Path,
    steps: &[Step],
    (suites, journal): (&Suites, &FromJournal),
    (limiter, sandbox, waited): (&Limiter, &Sandbox, Option<&AtomicBool>),
    changed: Option<Vec<String>>,
) -> GateRun {
    let tracked = tracked_files(folder);
    // A clone has its git folder already; only a worktree has a file to open.
    let opened = || {
        let clone = folder.join(".git").is_dir();
        if clone { Some(None) } else { open_git(folder).map(Some) }
    };
    let Some(file) = journal.judges().then(opened).flatten() else {
        return match waited {
            Some(waited) => suites.run_waiting(folder, steps, limiter, sandbox, waited),
            None => suites.run_once(folder, steps, limiter, sandbox),
        };
    };
    let units = folder.parent().unwrap_or(folder);
    let lint = journal.known.is_some().then_some((tracked, changed));
    // A busy limiter is waited out whole, the listing, the steps and the steps after an excused one.
    let judged = || {
        let mut busy = false;
        let expanded = suites.expand(steps.to_vec(), folder, units, limiter, sandbox, &mut busy);
        if busy {
            return unrun(steps, true);
        }
        let kept = keeping_output(expanded);
        let mut run = run_gate_report(folder, &kept, limiter, sandbox);
        judge_merge(&mut run, journal, (folder, &kept, limiter, sandbox), lint.clone());
        run
    };
    let run = match waited {
        Some(waited) => wait_while_busy(judged, std::thread::sleep, waited),
        None => judged(),
    };
    suites.keep_times(folder, units);
    // The worktree is removed by git, which wants its file back.
    if let Some(file) = file {
        drop(std::fs::remove_dir_all(folder.join(".git")));
        drop(std::fs::write(folder.join(".git"), file));
    }
    run
}

/// Makes the `.git` file of the worktree `folder` a folder; the text of the file.
fn open_git(folder: &Path) -> Option<String> {
    let file = folder.join(".git");
    let text = std::fs::read_to_string(&file).ok()?;
    std::fs::remove_file(&file).ok()?;
    if std::fs::create_dir(&file).is_err() {
        drop(std::fs::write(&file, &text));
        return None;
    }
    Some(text)
}

/// The merge commit of `prepared` with the trailer lines of `ask` after a blank line; without
/// trailers it stays as it is.
fn with_trailers(ask: &MergeAsk, prepared: Prepared) -> Result<Prepared, MergeRunError> {
    let (Some(trailers), Prepared::Merged { old, .. }) = (&ask.trailers, &prepared) else {
        return Ok(prepared);
    };
    let message = format!("Merge {}\n\n{trailers}", ask.unit);
    let git = |args: &[&str]| -> Result<String, MergeRunError> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&ask.folder)
            .args(["-c", "user.name=Kapel", "-c", "user.email=kapel@localhost"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args)
            .output()
            .map_err(MergeRunError::Io)?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        if out.status.success() {
            return Ok(text(&out.stdout));
        }
        Err(MergeRunError::Git {
            args: args.join(" "),
            stderr: text(&out.stderr),
        })
    };
    git(&["commit", "-q", "--amend", "-m", &message])?;
    let new = git(&["rev-parse", "HEAD"])?;
    Ok(Prepared::Merged { old: old.clone(), new })
}

/// `base` as the sandbox of the merge gate of `project` in `folder`. Unit gate steps can write
/// the build folder of the project store, so a cargo project gets one of the merge gate's own,
/// made here. `None` means that it cannot be made, and then the gate must not run (R-077).
pub(crate) fn merge_sandbox(base: Sandbox, project: &str, folder: &Path) -> Option<Sandbox> {
    let mut sandbox = Sandbox {
        project: Some(project.to_owned()),
        ..base
    };
    if folder.join("Cargo.toml").exists() {
        let store = ProjectStore::new(&sandbox.host.data_home, project.as_ref())?;
        // Makes the merge build folder too, and refuses symlinked folders.
        store.create().ok()?;
        let path = store.merge_build();
        let var = "CARGO_TARGET_DIR".to_owned();
        sandbox.build = Some(BuildDir { var, path });
    } else {
        // The lists and the report of a missing tool lie in a build folder of their own.
        let path = reports_folder(folder);
        std::fs::create_dir_all(&path).ok()?;
        sandbox.build = Some(BuildDir {
            var: "KAPEL_BUILD".to_owned(),
            path,
        });
    }
    Some(sandbox)
}

fn reports_folder(folder: &Path) -> PathBuf {
    crate::gatejob::beside(folder, "reports")
}

/// Removes the build folder that [`merge_sandbox`] made for a folder without a cargo manifest.
pub(crate) fn remove_reports(folder: &Path) {
    // A failed removal must not change the result of the gate.
    drop(std::fs::remove_dir_all(reports_folder(folder)));
}

/// Settles what the merge thread found, on the thread of the loop: a green merge moves the main
/// branch, a conflict or a red gate fails the unit (R-041, R-049, R-076, R-077).
pub fn settle(core: &mut Core, ran: Ran) -> Settled {
    settle_on(core, ran, &BTreeMap::new(), None, &on_local_os(Requirements::default()))
}

/// [`settle`] with the devices a further try of the merge gate may run on and what it needs there.
pub(crate) fn settle_on(
    core: &mut Core,
    ran: Ran,
    fleet: &BTreeMap<String, Arc<RemoteRepo>>,
    capacity: Option<&Placer>,
    needs: &Requirements,
) -> Settled {
    // A faulted journal cannot record the end of the merge: it runs again after recovery, and is never held.
    if let Some(fault) = core.journal_fault() {
        return Settled::Retry(fault.to_owned());
    }
    settled(core, ran, fleet, capacity, needs).unwrap_or_else(Settled::Held)
}

/// [`settle`], where the error is why the unit is held.
fn settled(
    core: &mut Core,
    ran: Ran,
    fleet: &BTreeMap<String, Arc<RemoteRepo>>,
    capacity: Option<&Placer>,
    needs: &Requirements,
) -> Result<Settled, String> {
    let Ran { ask, result } = ran;
    let checked = result?;
    if let Checked::Merged {
        prepare_output: Some(output),
        ..
    } = &checked
    {
        let data = serde_json::json!({"output": output, "gate": "merge"});
        // A failed write is only printed, the fault stays set in the core (R-041).
        if let Err(error) = record(core, &ask, "prepare_failed", data, None) {
            eprintln!("kapel: an event is not recorded: {error}");
        }
    }
    if let Checked::Merged {
        crashed,
        missing_tools,
        version,
        ..
    } = &checked
    {
        crate::wire_guard::record_crashes(core, &ask.project, &ask.unit, *version, crashed);
        crate::wire_toolmiss::record_missing_tools(core, &ask.project, missing_tools);
    }
    let branch = format!("refs/heads/unit/{}", ask.unit);
    if rev_parse(&ask.repo, &branch)? != ask.change {
        return Err("the unit branch is not at the queued change".to_owned());
    }
    let (old, merged) = match checked {
        Checked::Conflict { old } => (old, None),
        Checked::Merged {
            old,
            new,
            tree,
            gate,
            steps,
            ..
        } => (old, Some((new, tree, gate, steps))),
    };
    let mut queue = Queue::new(&old);
    let entry = Entry {
        unit: ask.unit.clone(),
        change: ask.change.clone(),
    };
    queue.push(entry).map_err(|error| format!("{error:?}"))?;
    let stack = vec![ask.change.clone()];
    let check = Check { base: old, stack };
    let green = match merged {
        Some((new, tree, gate, steps)) => match gate.outcome() {
            RunOutcome::Green => Some((new, tree, steps)),
            RunOutcome::Red => None,
            RunOutcome::NoResult => return no_result(core, &ask, fleet, capacity, needs),
        },
        None => None,
    };
    let Some((new, tree, green_steps)) = green else {
        let failed = queue.fail(&check, &ask.change);
        let failed = failed.map_err(|error| format!("{error:?}"))?;
        return Ok(Settled::Signals(vec![Signal::MergeFailed(failed)]));
    };
    // The branch may have moved between the merge and the look at it above.
    if rev_parse(&ask.repo, &format!("{new}^2"))? != ask.change {
        return Err("the merge commit does not hold the queued change".to_owned());
    }
    let (repo, main) = (&ask.repo, &ask.main_branch);
    match admit_and_move(core, &ask.project, &mut queue, &check, &tree, repo, main, &new) {
        Ok(admitted) => {
            // A failed write only means that the full run cannot reuse this check (R-055).
            record_merge_checked(core, &ask.project, &new, &ask.env_version, &green_steps);
            record_removals(core, &ask.project, &ask.unit, repo, &new);
            let codemap_built = ask.code_map.is_some();
            let merged = Signal::Merged {
                admitted,
                codemap_built,
            };
            Ok(Settled::Signals(vec![merged]))
        }
        Err(error @ MergeRunError::MainMoved) => Ok(Settled::Retry(error.to_string())),
        Err(MergeRunError::JournalFault(why)) => Ok(Settled::Retry(why)),
        Err(MergeRunError::Admit(MergeAdmitError::LeftQueue(_))) => Ok(Settled::Left),
        Err(ref error @ MergeRunError::DirtyMain(ref files)) => Ok(Settled::Dirty(error.to_string(), files.clone())),
        Err(error) => Err(error.to_string()),
    }
}

/// A merge gate with no result runs again for the same hand-in, journaled as `merge_retried`, as
/// often as the setting device_loss_retries allows; then the unit is held. The record names the
/// device of the next try (R-064).
fn no_result(
    core: &mut Core,
    ask: &MergeAsk,
    fleet: &BTreeMap<String, Arc<RemoteRepo>>,
    capacity: Option<&Placer>,
    needs: &Requirements,
) -> Result<Settled, String> {
    let why = "the merge gate gave no result";
    let limit = device_loss_retries(core.events_after(0), &ask.project);
    let done = retries(core.events_after(0), &ask.project, &ask.unit);
    if done >= limit {
        return Err(why.to_owned());
    }
    let data = serde_json::json!({"try": done + 1});
    // A faulted journal is never a hold: the merge runs again after recovery.
    let next = place_fit(fleet, local_os(), done + 1, capacity, needs);
    let device = device_name(next.as_deref());
    let written = record(core, ask, "merge_retried", data, Some(device.to_owned()));
    Ok(Settled::Retry(written.err().unwrap_or_else(|| why.to_owned())))
}

/// The `merge_retried` tries of `unit` since its hand-in.
pub(crate) fn retries(events: &[Recorded], project: &str, unit: &str) -> u64 {
    let events = events.iter().rev().map(Recorded::event);
    let own = events.filter(|e| e.project == project && e.unit.as_deref() == Some(unit));
    // Counted from the hand-in, not by commit: each try of a rollback makes a new revert commit.
    let since = own.take_while(|e| e.kind != "result_handed_in");
    since.filter(|e| e.kind == "merge_retried").count() as u64
}

/// Records the program event `kind` of the merge of `ask`.
fn record(
    core: &mut Core,
    ask: &MergeAsk,
    kind: &str,
    data: serde_json::Value,
    device: Option<String>,
) -> Result<(), String> {
    let event = Event {
        seq: 0,
        kind: kind.to_owned(),
        project: ask.project.clone(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: Some(ask.unit.clone()),
        attempt: None,
        run: None,
        device,
        commit: Some(ask.change.clone()),
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(data),
    };
    core.record(event).map(drop).map_err(|error| error.to_string())
}

/// The commit that `rev` names in `repo`.
fn rev_parse(repo: &Path, rev: &str) -> Result<String, String> {
    let mut git = Command::new("git");
    git.arg("-C").arg(repo).args(["rev-parse", "--verify", rev]);
    let output = git.output().map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git rev-parse {rev} failed: {}", stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use super::*;
    use crate::gatejob::gate_steps;
    use crate::limiterwait::{GIVE_UP, LONGEST_PAUSE, wait_while_busy};
    use crate::placer::Offer;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_device::DeviceId;
    use kapel_journal::Recorded;
    use kapel_model::testdir::TestDir;
    use kapel_project::localproject::parse_project;
    use kapel_runs::device::DeviceView;
    use kapel_runs::run::Os as RunOs;
    use std::error::Error;
    use std::fs;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    type Outcome = Result<(), Box<dyn Error>>;

    /// A temp folder with a repository `repo` on `main` and a branch `unit/U-1` that adds
    /// `unit_file`, while `main` adds `shared`; removed on drop.
    pub(crate) struct Temp(pub(crate) TestDir);

    impl Temp {
        pub(crate) fn forked(label: &str, unit_file: &str) -> Result<Self, Box<dyn Error>> {
            let temp = Self(TestDir::new(&format!("mergejob-{label}"))?);
            fs::create_dir_all(temp.0.join("repo"))?;
            temp.git(&["init", "-q"])?;
            temp.git(&["symbolic-ref", "HEAD", "refs/heads/main"])?;
            temp.commit("start")?;
            temp.git(&["checkout", "-q", "-b", "unit/U-1"])?;
            temp.commit(unit_file)?;
            temp.git(&["checkout", "-q", "main"])?;
            temp.commit("shared")?;
            Ok(temp)
        }

        /// Commits `file` with a content that differs between branches.
        fn commit(&self, file: &str) -> Outcome {
            let branch = self.git(&["symbolic-ref", "HEAD"])?;
            fs::write(self.0.join("repo").join(file), branch)?;
            self.git(&["add", file])?;
            self.git(&["commit", "-q", "-m", file])?;
            Ok(())
        }

        pub(crate) fn git(&self, args: &[&str]) -> Result<String, Box<dyn Error>> {
            let output = Command::new("git")
                .arg("-C")
                .arg(self.0.join("repo"))
                .args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"])
                .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args)
                .output()?;
            assert!(
                output.status.success(),
                "git {args:?} {}",
                String::from_utf8_lossy(&output.stderr)
            );
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        }

        /// Merges `U-1` in the folder `merge` with one step that needs both sides of the merge.
        pub(crate) fn merge(&self, timeout_secs: u64) -> Result<Ran, Box<dyn Error>> {
            self.merge_running("test -f unit.rs && test -f shared", timeout_secs, None)
        }

        /// [`Temp::merge`] with the step `run`.
        fn merge_running(&self, run: &str, secs: u64, map: Option<&str>) -> Result<Ran, Box<dyn Error>> {
            let ask = MergeAsk {
                project: "demo".to_owned(),
                repo: self.0.join("repo"),
                folder: self.0.join("merge"),
                main_branch: "main".to_owned(),
                env_version: "1".to_owned(),
                unit: "U-1".to_owned(),
                change: self.git(&["rev-parse", "unit/U-1"])?,
                code_map: map.map(PathBuf::from),
                base: None,
                prepared: Arc::default(),
                suites: Suites::default(),
                trailers: None,
                from_journal: Default::default(),
            };
            let step = Step {
                name: "both".to_owned(),
                run: run.to_owned(),
                heavy: false,
                timeout_secs: secs,
            };
            let thread = spawn_merge(ask, vec![step], Limiter::default());
            thread.join().map_err(|_| "the merge thread panicked".into())
        }
    }

    impl Temp {
        /// Settles `ran` with a core on a journal in the temp folder.
        fn settle(&self, ran: Ran) -> Result<Settled, Box<dyn Error>> {
            let mut core = Core::open(&self.0.join("journal.jsonl"))?;
            Ok(settle(&mut core, ran))
        }
    }

    const MODULE: &str = "crates/demo/src/lib.rs";
    const MAP: &str = "docs/code-map.md";

    /// Commits `files` on `branch` of the repository of `temp`.
    fn put(temp: &Temp, branch: &str, files: &[(&str, &str)]) -> Outcome {
        temp.git(&["checkout", "-q", branch])?;
        for (file, text) in files {
            let path = temp.0.join("repo").join(file);
            fs::create_dir_all(path.parent().ok_or("no folder")?)?;
            fs::write(path, text)?;
        }
        temp.git(&["add", "."])?;
        temp.git(&["commit", "-q", "-m", branch])?;
        Ok(())
    }

    /// A repository with a module and a map, whose unit changes the module header.
    fn mapped(label: &str, unit_map: &str) -> Result<Temp, Box<dyn Error>> {
        let temp = Temp::forked(label, "unit.rs")?;
        put(&temp, "main", &[(MODULE, "//! Demo.\n"), (MAP, "start\n")])?;
        temp.git(&["branch", "-f", "unit/U-1", "main"])?;
        put(&temp, "unit/U-1", &[(MODULE, "//! Changed.\n"), (MAP, unit_map)])?;
        temp.git(&["checkout", "-q", "main"])?;
        Ok(temp)
    }

    /// Merges the unit of `temp` with the map configured; main must get a map that holds `rows`.
    fn merges_with_a_rebuilt_map(temp: &Temp, rows: &[&str]) -> Outcome {
        let parents = temp.git(&["rev-parse", "main", "unit/U-1"])?.replace('\n', " ");
        let ran = temp.merge_running("grep -q Changed docs/code-map.md", 30, Some(MAP))?;
        let Settled::Signals(signals) = temp.settle(ran)? else {
            return Err("expected signals".into());
        };
        assert!(matches!(
            signals.as_slice(),
            [Signal::Merged {
                codemap_built: true,
                ..
            }]
        ));
        let map = temp.git(&["show", &format!("main:{MAP}")])?;
        let found: Vec<&str> = map.lines().filter(|line| line.starts_with("| `")).collect();
        assert_eq!(found, rows);
        let commit = temp.git(&["show", "-s", "--format=%an|%P|%s", "main"])?;
        assert_eq!(commit, format!("Kapel|{parents}|Merge U-1"));
        Ok(())
    }

    #[test]
    fn two_forked_folders_of_one_label_are_apart() -> Outcome {
        let first = Temp::forked("twice", "unit.rs")?;
        let second = Temp::forked("twice", "unit.rs")?;
        assert_ne!(*second.0, *first.0);
        Ok(())
    }

    #[test]
    fn a_changed_header_without_a_rebuilt_map_merges_with_the_new_map() -> Outcome {
        let temp = mapped("map-stale", "start\n")?;
        merges_with_a_rebuilt_map(&temp, &["| `crates/demo/src/lib.rs` | Changed. |"])
    }

    #[test]
    fn two_branches_that_both_edited_the_map_merge() -> Outcome {
        let temp = mapped("map-both", "unit map\n")?;
        let other = "crates/demo/src/other.rs";
        put(&temp, "main", &[(other, "//! Other.\n"), (MAP, "main map\n")])?;
        let rows = [
            "| `crates/demo/src/lib.rs` | Changed. |",
            "| `crates/demo/src/other.rs` | Other. |",
        ];
        merges_with_a_rebuilt_map(&temp, &rows)
    }

    #[test]
    fn a_green_merge_moves_main_and_records_merge_checked() -> Outcome {
        let temp = Temp::forked("settle-green", "unit.rs")?;
        let ran = temp.merge(30)?;
        let Ok(Checked::Merged { new, .. }) = &ran.result else {
            return Err("expected a merge".into());
        };
        let new = new.clone();
        let Settled::Signals(signals) = temp.settle(ran)? else {
            return Err("expected signals".into());
        };
        let [
            Signal::Merged {
                admitted,
                codemap_built,
            },
        ] = signals.as_slice()
        else {
            return Err("expected only Merged".into());
        };
        assert_eq!(admitted.merged.len(), 1);
        assert_eq!(admitted.merged[0].unit, "U-1");
        assert!(!codemap_built);
        assert_eq!(temp.git(&["rev-parse", "main"])?, new);
        Ok(())
    }

    #[test]
    fn a_merge_check_runs_a_listed_suite_in_parts_and_is_red_when_one_fails() -> Outcome {
        let cases = [
            ("true {tests}", false, RunOutcome::Green),
            ("test {tests} != b", false, RunOutcome::Red),
            // The limiter is busy for the first heavy run, which is the list command.
            ("true {tests}", true, RunOutcome::Green),
        ];
        for (number, (run, busy, want)) in cases.into_iter().enumerate() {
            let temp = Temp::forked(&format!("suite-{number}"), "unit.rs")?;
            // At 100 seconds each, the two tests do not fit one part.
            fs::write(temp.0.join("suite.times"), "a 100\nb 100\n")?;
            let project = parse_project(&format!(
                r#"
                name = "demo"
                plan = "plan.toml"
                requirements = "requirements.md"
                main_branch = "main"
                units_folder = "units"
                required_systems = ["linux"]
                env_version = "1"
                roles = {{ executor = {{ model = "a", effort = "medium" }}, reviewer = {{ model = "b", effort = "high" }} }}
                [[gate]]
                name = "test"
                run = "{run}"
                list = "printf 'a\\nb\\n'"
                heavy = true
                timeout = 30
            "#
            ))?;
            let ask = MergeAsk {
                project: "demo".to_owned(),
                repo: temp.0.join("repo"),
                folder: temp.0.join("merge"),
                main_branch: "main".to_owned(),
                env_version: "1".to_owned(),
                unit: "U-1".to_owned(),
                change: temp.git(&["rev-parse", "unit/U-1"])?,
                code_map: None,
                base: None,
                prepared: Arc::default(),
                suites: Suites::of(&project, &[]),
                trailers: None,
                from_journal: Default::default(),
            };
            let mut limiter = Limiter::default();
            if busy {
                let script = r#"[ -e "$0" ] && exec "$@"; touch "$0"; exit 78"#;
                let mark = temp.0.join("asked").display().to_string();
                limiter.prefix = ["bash", "-c", script, &mark].map(str::to_owned).to_vec();
            }
            let waited = Arc::new(AtomicBool::new(false));
            let steps = gate_steps(&project, "", 30);
            let thread = spawn_merge_flagged(ask, steps, limiter, None, Arc::clone(&waited), (None, BTreeMap::new()));
            let ran = thread.join().map_err(|_| "the merge thread panicked")?;
            let Checked::Merged { gate, steps, .. } = ran.result? else {
                return Err("expected a merge".into());
            };
            assert_eq!(gate.outcome(), want);
            assert_eq!(waited.load(Ordering::Acquire), busy);
            let names: Vec<&str> = gate.steps.iter().map(|step| step.name.as_str()).collect();
            assert_eq!(names, ["test part 1/2", "test part 2/2"]);
            // The reuse of a green input compares the commands as the project declares them.
            assert_eq!(steps, [run]);
            let times = fs::read_to_string(temp.0.join("suite.times"))?;
            assert!(!times.contains("a 100"), "{times}");
        }
        Ok(())
    }

    #[test]
    fn a_merge_whose_limiter_is_always_busy_runs_green_on_the_second_device_and_returns_no_busy_report() -> Outcome {
        let temp = Temp::forked("moves", "unit.rs")?;
        let fixture = Fixture::new("moves", LOCAL_SH);
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let ask = MergeAsk {
            project: "demo".to_owned(),
            repo: temp.0.join("repo"),
            folder: temp.0.join("merge"),
            main_branch: "main".to_owned(),
            env_version: "1".to_owned(),
            unit: "U-1".to_owned(),
            change: temp.git(&["rev-parse", "unit/U-1"])?,
            code_map: None,
            base: None,
            prepared: Arc::default(),
            suites: Suites::default(),
            trailers: None,
            from_journal: Default::default(),
        };
        let asked = temp.0.join("asked").display().to_string();
        let script = r#"echo x >> "$0"; exit 78"#;
        let prefix = ["sh", "-c", script, &asked].map(str::to_owned).to_vec();
        let limiter = Limiter {
            prefix,
            ..Limiter::default()
        };
        let step = Step {
            name: "both".to_owned(),
            run: "test -f unit.rs".to_owned(),
            heavy: true,
            timeout_secs: 30,
        };
        let waited = AtomicBool::new(false);
        let Checked::Merged { gate, .. } = check_flagged(&ask, &[step], &limiter, None, &waited, (None, &fleet))?
        else {
            return Err("expected a merge".into());
        };
        assert_eq!(gate.outcome(), RunOutcome::Green);
        assert_eq!(fs::read_to_string(&asked)?.lines().count(), 1);
        assert!(waited.load(Ordering::Acquire));
        Ok(())
    }

    #[test]
    fn trailers_follow_the_merge_subject_after_a_blank_line() -> Outcome {
        let temp = Temp::forked("trailers", "unit.rs")?;
        let step = Step {
            name: "both".to_owned(),
            run: "test -f unit.rs".to_owned(),
            heavy: false,
            timeout_secs: 30,
        };
        let trailers = "Unit: U-1\nKind: fix";
        for (number, given) in [None, Some(trailers.to_owned())].into_iter().enumerate() {
            let ask = MergeAsk {
                project: "demo".to_owned(),
                repo: temp.0.join("repo"),
                folder: temp.0.join(format!("merge-{number}")),
                main_branch: "main".to_owned(),
                env_version: "1".to_owned(),
                unit: "U-1".to_owned(),
                change: temp.git(&["rev-parse", "unit/U-1"])?,
                code_map: None,
                base: None,
                prepared: Arc::default(),
                suites: Suites::default(),
                trailers: given.clone(),
                from_journal: Default::default(),
            };
            let Checked::Merged { new, .. } = check(&ask, std::slice::from_ref(&step), &Limiter::default(), None)?
            else {
                return Err("expected a merge".into());
            };
            let message = temp.git(&["show", "-s", "--format=%B", &new])?;
            match given {
                Some(lines) => assert_eq!(message, format!("Merge U-1\n\n{lines}")),
                None => assert_eq!(message, "Merge U-1"),
            }
        }
        Ok(())
    }

    #[test]
    fn a_red_step_fails_the_merge_and_main_stays() -> Outcome {
        // The step of the merge needs `unit.rs`, which this unit does not add.
        let temp = Temp::forked("settle-red", "other.rs")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let settled = temp.settle(temp.merge(30)?)?;
        let Settled::Signals(signals) = settled else {
            return Err("expected signals".into());
        };
        let [Signal::MergeFailed(failed)] = signals.as_slice() else {
            return Err("expected MergeFailed".into());
        };
        assert_eq!(failed.removed.unit, "U-1");
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_merge_gate_is_green_with_only_known_failures_and_red_with_a_new_one() -> Outcome {
        let known = kapel_gate::knownred::KnownRed::from_names(&["a".to_owned()]);
        // The last case answers the step after the excused one busy once: that is a wait, not a lost device.
        let cases = [
            ("a", RunOutcome::Green, false),
            ("a b", RunOutcome::Red, false),
            ("a", RunOutcome::Green, true),
        ];
        for (failing, want, busy) in cases {
            let temp = Temp::forked("known-red", "unit.rs")?;
            let ask = MergeAsk {
                project: "demo".to_owned(),
                repo: temp.0.join("repo"),
                folder: temp.0.join("merge"),
                main_branch: "main".to_owned(),
                env_version: "1".to_owned(),
                unit: "U-1".to_owned(),
                change: temp.git(&["rev-parse", "unit/U-1"])?,
                code_map: None,
                base: None,
                prepared: Arc::default(),
                suites: Suites::default(),
                trailers: None,
                from_journal: FromJournal {
                    known: Some(known.clone()),
                    ..FromJournal::default()
                },
            };
            let script = format!("for n in {failing}; do echo \"test-outcome: $n | fail\"; done; exit 1");
            let step = |name: &str, run: &str| Step {
                name: name.to_owned(),
                run: run.to_owned(),
                heavy: true,
                timeout_secs: 30,
            };
            let steps = vec![step("test", &script), step("after", "test -f unit.rs")];
            let mut limiter = Limiter::default();
            if busy {
                let script = r#"n=$(cat "$0" 2>/dev/null || echo 0); echo $((n + 1)) > "$0"; [ "$n" = 1 ] && exit 78; exec "$@""#;
                let mark = temp.0.join("asked").display().to_string();
                limiter.prefix = ["bash", "-c", script, &mark].map(str::to_owned).to_vec();
            }
            let ran = spawn_merge(ask, steps, limiter).join();
            let Ok(Ran {
                result: Ok(Checked::Merged { gate, .. }),
                ..
            }) = ran
            else {
                return Err("the merge did not run".into());
            };
            assert_eq!(gate.outcome(), want, "{failing}");
            // The worktree is gone with its git file put back.
            assert!(!temp.0.join("merge").exists(), "{failing}");
        }
        Ok(())
    }

    /// `U-1` merged, and a new unit `U-2` merged on top of that merge, with both checks green.
    fn stacked(label: &str) -> Result<(Temp, Ran, Ran), Box<dyn Error>> {
        let temp = Temp::forked(label, "unit.rs")?;
        temp.git(&["checkout", "-q", "-b", "unit/U-2"])?;
        temp.commit("second.rs")?;
        temp.git(&["checkout", "-q", "main"])?;
        let first = temp.merge(30)?;
        let ask = MergeAsk {
            project: "demo".to_owned(),
            repo: temp.0.join("repo"),
            folder: temp.0.join("merge-second"),
            main_branch: "main".to_owned(),
            env_version: "1".to_owned(),
            unit: "U-2".to_owned(),
            change: temp.git(&["rev-parse", "unit/U-2"])?,
            code_map: None,
            base: first.ask.prepared.get().cloned().flatten(),
            prepared: Arc::default(),
            suites: Suites::default(),
            trailers: None,
            from_journal: Default::default(),
        };
        let step = Step {
            name: "both".to_owned(),
            run: "test -f unit.rs && test -f second.rs".to_owned(),
            heavy: false,
            timeout_secs: 30,
        };
        let thread = spawn_merge(ask, vec![step], Limiter::default());
        let second = thread.join().map_err(|_| "the merge thread panicked")?;
        Ok((temp, first, second))
    }

    /// The merge commit of a green check, which is also what the thread announced.
    fn green(ran: &Ran) -> Result<(String, String), Box<dyn Error>> {
        let Ok(Checked::Merged { old, new, gate, .. }) = &ran.result else {
            return Err("expected a merge".into());
        };
        assert_eq!(gate.outcome(), RunOutcome::Green);
        assert_eq!(ran.ask.prepared.get(), Some(&Some(new.clone())));
        Ok((old.clone(), new.clone()))
    }

    #[test]
    fn a_stacked_merge_is_checked_with_both_changes_and_main_moves_twice() -> Outcome {
        let (temp, first, second) = stacked("stack-order")?;
        let (_, below) = green(&first)?;
        let (old, top) = green(&second)?;
        assert_eq!(old, below);
        for (ran, new) in [(first, below), (second, top)] {
            assert!(matches!(temp.settle(ran)?, Settled::Signals(_)));
            assert_eq!(temp.git(&["rev-parse", "main"])?, new);
        }
        Ok(())
    }

    #[test]
    fn a_stacked_merge_settled_first_is_a_retry_and_main_stays() -> Outcome {
        let (temp, _, second) = stacked("stack-early")?;
        let main = temp.git(&["rev-parse", "main"])?;
        assert!(matches!(temp.settle(second)?, Settled::Retry(_)));
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        Ok(())
    }

    #[test]
    fn main_moved_after_the_check_is_a_retry() -> Outcome {
        let temp = Temp::forked("settle-moved", "unit.rs")?;
        let ran = temp.merge(30)?;
        temp.commit("later")?;
        let main = temp.git(&["rev-parse", "main"])?;
        assert!(matches!(temp.settle(ran)?, Settled::Retry(_)));
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        Ok(())
    }

    #[test]
    fn a_faulted_journal_is_a_retry_and_main_stays() -> Outcome {
        let temp = Temp::forked("settle-fault", "unit.rs")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let ran = temp.merge(30)?;
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        core.fail_journal_for_tests("disk full");
        assert!(matches!(settle(&mut core, ran), Settled::Retry(why) if why == "disk full"));
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        Ok(())
    }

    #[test]
    fn a_merge_of_a_unit_that_left_the_queue_is_left_and_main_stays() -> Outcome {
        let temp = Temp::forked("settle-left", "unit.rs")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let ran = temp.merge(30)?;
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let left = r#"{"seq":0,"kind":"queue_left","project":"demo","who":{"role":"program"},"unit":"U-1"}"#;
        core.record(serde_json::from_str(left)?)?;
        let recorded = core.events_after(0).len();
        assert!(matches!(settle(&mut core, ran), Settled::Left));
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        assert_eq!(core.events_after(0).len(), recorded);
        Ok(())
    }

    #[test]
    fn a_conflict_fails_the_unit_and_main_stays() -> Outcome {
        let temp = Temp::forked("settle-conflict", "shared")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let settled = temp.settle(temp.merge(30)?)?;
        let Settled::Signals(signals) = settled else {
            return Err("expected signals".into());
        };
        let [Signal::MergeFailed(failed)] = signals.as_slice() else {
            return Err("expected MergeFailed".into());
        };
        assert_eq!(failed.removed.unit, "U-1");
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        Ok(())
    }

    #[test]
    fn a_unit_branch_moved_after_the_queueing_is_held() -> Outcome {
        let temp = Temp::forked("settle-branch", "unit.rs")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let ran = temp.merge(30)?;
        temp.git(&["branch", "-f", "unit/U-1", "main"])?;
        let settled = temp.settle(ran)?;
        let why = "the unit branch is not at the queued change";
        assert!(matches!(settled, Settled::Held(held) if held == why));
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        Ok(())
    }

    #[test]
    fn a_gate_with_no_result_every_time_is_held_after_the_retries_and_main_stays() -> Outcome {
        let temp = Temp::forked("settle-no-result", "unit.rs")?;
        let main = temp.git(&["rev-parse", "main"])?;
        // A step with a zero limit is not run and gives no result.
        assert!(matches!(temp.settle(temp.merge(0)?)?, Settled::Retry(_)));
        assert!(matches!(temp.settle(temp.merge(0)?)?, Settled::Retry(_)));
        let settled = temp.settle(temp.merge(0)?)?;
        let why = "the merge gate gave no result";
        assert!(matches!(settled, Settled::Held(held) if held == why));
        let core = Core::open(&temp.0.join("journal.jsonl"))?;
        let events = core.events_after(0).iter().map(Recorded::event);
        let tries: Vec<_> = events
            .filter(|e| e.kind == "merge_retried" && e.unit.as_deref() == Some("U-1"))
            .filter_map(|e| e.data.clone())
            .collect();
        assert_eq!(tries, [1, 2].map(|n| serde_json::json!({"try": n})));
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        Ok(())
    }

    #[test]
    fn a_merge_without_a_result_goes_on_to_this_device_when_the_fleet_device_is_busy() -> Outcome {
        let temp = Temp::forked("settle-fit", "unit.rs")?;
        let fixture = Fixture::new("settle-fit", LOCAL_SH);
        let mut remote = fixture.remote();
        remote.device.id = DeviceId::new("b").map_err(|error| format!("{error:?}"))?;
        let fleet = BTreeMap::from([("b".to_owned(), Arc::new(remote))]);
        let placer = Placer::default();
        let busy = DeviceView {
            name: "b".to_owned(),
            os: RunOs::Linux,
            programs: Default::default(),
            total_memory_mb: 1024,
            free_memory_mb: 1024,
            free_cpu_percent: 5,
        };
        placer.publish(Offer {
            views: vec![busy],
            min_free_cpu: 10,
            ..Offer::default()
        });
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let settled = settle_on(
            &mut core,
            temp.merge(0)?,
            &fleet,
            Some(&placer),
            &Requirements::default(),
        );
        assert!(matches!(settled, Settled::Retry(_)));
        let events = core.events_after(0).iter().map(Recorded::event);
        let device = events
            .filter(|e| e.kind == "merge_retried")
            .find_map(|e| e.device.as_deref());
        assert_eq!(device, Some(device_name(None)));
        Ok(())
    }

    #[test]
    fn the_merge_gate_has_its_own_build_folder_under_the_project_store() -> Outcome {
        let temp = Temp::forked("own-build", "unit.rs")?;
        let folder = temp.0.join("repo");
        fs::write(folder.join("Cargo.toml"), "")?;
        let mut base = Sandbox::default();
        base.host.data_home = temp.0.join("data");
        let store = ProjectStore::new(&base.host.data_home, "demo".as_ref()).ok_or("no store")?;
        let sandbox = merge_sandbox(base, "demo", &folder).ok_or("no sandbox")?;
        assert_eq!(sandbox.project.as_deref(), Some("demo"));
        let build = sandbox.build.ok_or("no build folder")?;
        assert_eq!(build.var, "CARGO_TARGET_DIR");
        assert_eq!(build.path, store.merge_build());
        assert!(build.path.is_dir());
        assert_eq!(sandbox.cargo_home, None);
        Ok(())
    }

    #[test]
    fn two_dotted_merge_folders_get_different_reports_folders() {
        let one = reports_folder(Path::new("/w/merge-fix-0.5.0-1-7-1"));
        let two = reports_folder(Path::new("/w/merge-fix-0.5.0-2-7-1"));
        assert_ne!(one, two);
    }

    #[test]
    fn a_folder_without_a_cargo_manifest_names_no_build_folder() -> Outcome {
        let temp = Temp::forked("no-manifest", "unit.rs")?;
        let mut base = Sandbox::default();
        base.host.data_home = temp.0.join("data");
        let folder = temp.0.join("repo");
        let sandbox = merge_sandbox(base, "demo", &folder).ok_or("no sandbox")?;
        let build = sandbox.build.ok_or("no build folder")?;
        assert_eq!(build.var, "KAPEL_BUILD");
        assert_eq!(build.path, crate::gatejob::beside(&folder, "reports"));
        assert!(build.path.is_dir());
        assert!(!temp.0.join("data").exists());
        remove_reports(&folder);
        assert!(!build.path.exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_merge_gate_of_a_folder_without_a_manifest_gets_the_lists() -> Outcome {
        use kapel_runs::prepare::Prepare;
        use std::os::unix::fs::PermissionsExt;
        let temp = Temp::forked("lists", "unit.rs")?;
        let folder = temp.0.join("repo");
        fs::write(folder.join("requirements.txt"), "requests==2.0.0\n")?;
        let tools = temp.0.join("tools");
        fs::create_dir_all(&tools)?;
        let script = "#!/bin/sh\ncase \"$*\" in\n*querybatch*) printf '{\"results\":[{}]}\\n200';;\n*) printf '{}\\n200';;\nesac\n";
        fs::write(tools.join("curl"), script)?;
        fs::set_permissions(tools.join("curl"), fs::Permissions::from_mode(0o755))?;
        fs::write(tools.join("bandit"), "#!/bin/sh\n")?;
        fs::set_permissions(tools.join("bandit"), fs::Permissions::from_mode(0o755))?;
        let mut base = Sandbox::default();
        let old = std::env::var_os("PATH").unwrap_or_default();
        base.host.path = std::env::join_paths(std::iter::once(tools).chain(std::env::split_paths(&old)))?;
        base.host.data_home = temp.0.join("data");
        base.prepare = vec![Prepare::Lists];
        let sandbox = merge_sandbox(base, "demo", &folder).ok_or("no sandbox")?;
        let run = r#"test -f "$KAPEL_ADVISORY_LIST" && test -f "$KAPEL_REGISTRY_LIST""#;
        let step = Step {
            name: "lists".to_owned(),
            run: run.to_owned(),
            heavy: false,
            timeout_secs: 60,
        };
        let report = run_gate_report(&folder, &[step], &Limiter::default(), &sandbox);
        remove_reports(&folder);
        assert_eq!(report.gate.steps[0].exit, Some(0));
        Ok(())
    }

    #[test]
    fn a_failed_prepare_of_the_merge_gate_is_recorded() -> Outcome {
        let temp = Temp::forked("settle-prepare", "unit.rs")?;
        let mut ran = temp.merge(30)?;
        let Ok(Checked::Merged { prepare_output, .. }) = &mut ran.result else {
            return Err("expected a merge".into());
        };
        *prepare_output = Some("no network".to_owned());
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        settle(&mut core, ran);
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let event = events.find(|event| event.kind == "prepare_failed").ok_or("no event")?;
        assert_eq!((event.who.role, event.project.as_str()), (Role::Program, "demo"));
        assert_eq!(event.unit.as_deref(), Some("U-1"));
        let data = serde_json::json!({"output": "no network", "gate": "merge"});
        assert_eq!(event.data, Some(data));
        Ok(())
    }

    #[test]
    fn a_missing_tool_of_the_merge_gate_is_recorded() -> Outcome {
        let temp = Temp::forked("settle-tool", "unit.rs")?;
        let mut ran = temp.merge(30)?;
        let Ok(Checked::Merged { missing_tools, .. }) = &mut ran.result else {
            return Err("expected a merge".into());
        };
        missing_tools.push("zip".to_owned());
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        settle(&mut core, ran);
        let mut events = core.events_after(0).iter().map(Recorded::event);
        assert!(events.any(|event| event.kind == "tool_missing" && event.project == "demo"));
        Ok(())
    }

    #[test]
    fn a_merge_gate_step_killed_by_sigkill_is_recorded_as_a_crashed_guard() -> Outcome {
        let temp = Temp::forked("settle-crash", "unit.rs")?;
        let ran = temp.merge_running("kill -KILL $$", 30, None)?;
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        settle(&mut core, ran);
        let mut events = core.events_after(0).iter().map(Recorded::event);
        assert!(events.any(|event| event.kind == "guard_crashed" && event.project == "demo"));
        Ok(())
    }

    #[test]
    fn a_busy_gate_runs_again_after_growing_pauses_until_it_is_green() {
        let mut runs = 0;
        let mut pauses = Vec::new();
        let run = || {
            runs += 1;
            let mut gate = Gate::planned(["test"]);
            if runs == 3 {
                gate.steps[0].exit = Some(0);
            }
            GateRun {
                gate,
                prepare_output: None,
                crashed: Vec::new(),
                limiter_busy: runs < 3,
                unstarted: Vec::new(),
                missing_tools: Vec::new(),
                missing_steps: Vec::new(),
            }
        };
        let report = wait_while_busy(run, |pause| pauses.push(pause), &AtomicBool::new(false));
        assert_eq!(report.gate.outcome(), RunOutcome::Green);
        assert_eq!(pauses, [1, 2].map(Duration::from_secs));
        assert_eq!(runs, 3);
    }

    #[test]
    fn a_no_result_that_is_not_busy_is_returned_at_once() {
        let mut runs = 0;
        let run = || {
            runs += 1;
            GateRun {
                gate: Gate::planned(["test"]),
                prepare_output: None,
                crashed: Vec::new(),
                limiter_busy: false,
                unstarted: Vec::new(),
                missing_tools: Vec::new(),
                missing_steps: Vec::new(),
            }
        };
        let mut pauses = Vec::new();
        let report = wait_while_busy(run, |pause| pauses.push(pause), &AtomicBool::new(false));
        assert_eq!(report.gate.outcome(), RunOutcome::NoResult);
        assert!(pauses.is_empty());
        assert_eq!(runs, 1);
    }

    #[test]
    fn a_gate_busy_past_the_hour_is_returned_as_is() {
        let run = || GateRun {
            gate: Gate::planned(["test"]),
            prepare_output: None,
            crashed: Vec::new(),
            limiter_busy: true,
            unstarted: Vec::new(),
            missing_tools: Vec::new(),
            missing_steps: Vec::new(),
        };
        let mut pauses = Vec::new();
        let report = wait_while_busy(run, |pause| pauses.push(pause), &AtomicBool::new(false));
        assert!(report.limiter_busy);
        assert_eq!(report.gate.outcome(), RunOutcome::NoResult);
        assert_eq!(pauses.iter().max(), Some(&LONGEST_PAUSE));
        let slept: Duration = pauses.iter().sum();
        assert!(slept >= GIVE_UP && slept < GIVE_UP + LONGEST_PAUSE);
    }

    #[test]
    fn a_clean_merge_is_checked_and_main_stays() -> Outcome {
        let temp = Temp::forked("clean", "unit.rs")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let Checked::Merged { old, new, gate, .. } = temp.merge(30)?.result? else {
            return Err("expected a merge".into());
        };
        assert_eq!(old, main);
        assert_ne!(new, old);
        assert_eq!(gate.outcome(), RunOutcome::Green);
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        assert!(!temp.0.join("merge").exists());
        Ok(())
    }

    #[test]
    fn a_merge_job_untracks_unit_folders_of_the_primary_folder() -> Outcome {
        let temp = Temp::forked("units", "unit.rs")?;
        let nested = temp.0.join("repo/.kapel/units/U-9");
        fs::create_dir_all(&nested)?;
        fs::write(temp.0.join("repo/.kapel/units/U-9.base"), "b")?;
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&nested).args(args).output();
        git(&["init", "-q"])?;
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        git(&[&who[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat())?;
        temp.git(&["add", "-f", ".kapel/units"])?;
        temp.git(&["commit", "-q", "-m", "units"])?;
        assert!(matches!(temp.merge(30)?.result?, Checked::Merged { .. }));
        assert_eq!(temp.git(&["ls-files", ".kapel/units"])?, "");
        assert_eq!(temp.git(&["status", "--porcelain"])?, "");
        assert!(nested.is_dir());
        Ok(())
    }

    #[test]
    fn a_merge_job_with_no_tracked_unit_folders_adds_no_commit() -> Outcome {
        let temp = Temp::forked("no-units", "unit.rs")?;
        let count = temp.git(&["rev-list", "--count", "main"])?;
        assert!(matches!(temp.merge(30)?.result?, Checked::Merged { .. }));
        assert_eq!(temp.git(&["rev-list", "--count", "main"])?, count);
        Ok(())
    }

    #[test]
    fn a_conflicting_branch_is_a_conflict() -> Outcome {
        let temp = Temp::forked("conflict", "shared")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let ran = temp.merge(30)?;
        assert_eq!(ran.ask.prepared.get(), Some(&None));
        assert!(matches!(ran.result?, Checked::Conflict { old } if old == main));
        assert!(!temp.0.join("merge").exists());
        Ok(())
    }

    #[test]
    fn a_folder_that_exists_is_an_error_and_is_kept() -> Outcome {
        let temp = Temp::forked("taken", "unit.rs")?;
        // A real worktree: removing it would succeed, so only the early return keeps it.
        temp.git(&["worktree", "add", "-q", "--detach", "../merge"])?;
        fs::write(temp.0.join("merge/kept"), "")?;
        let ran = temp.merge(30)?;
        assert_eq!(ran.ask.prepared.get(), Some(&None));
        assert!(ran.result.is_err());
        assert!(temp.0.join("merge/kept").exists());
        Ok(())
    }

    #[test]
    fn a_preparation_that_fails_in_git_prepares_no_commit() -> Outcome {
        let temp = Temp::forked("no-main", "unit.rs")?;
        // Without the main branch git fails, past the refusals that come before it.
        temp.git(&["branch", "-m", "main", "gone"])?;
        let ran = temp.merge(30)?;
        assert_eq!(ran.ask.prepared.get(), Some(&None));
        assert!(ran.result.is_err());
        assert!(!temp.0.join("merge").exists());
        Ok(())
    }
}
