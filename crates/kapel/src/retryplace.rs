//! Where a further try of a run goes, and its gate on another device of the same system (R-064, R-063, R-133).

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;

use kapel_device::Os;
use kapel_gate::steps::Gate;
use kapel_gate::steps::StepResult;
use kapel_model::RunOutcome as Outcome;
use kapel_runs::local::{GateRun, Limiter, Step, Unstarted};
use kapel_runs::sandbox::Sandbox;
use kapel_wire::unitclone::create_unit_folder;

use crate::gatejob::mutants_step;
use crate::gatejudge::KnownJudge;
use crate::mutantrun::MutantAsk;

use crate::limiterwait::wait_while_busy;
use crate::remoteclone::RemoteRepo;
use crate::suite::{Suites, unrun};
use crate::systemsgate::system_gate;

/// The name run and retry events carry for this device.
pub const LOCAL_DEVICE: &str = "local";

/// The name events carry for the device of a retry placement; `None` is this device.
pub fn device_name(remote: Option<&RemoteRepo>) -> &str {
    remote.map_or(LOCAL_DEVICE, |remote| remote.device.id.as_str())
}

/// The device of the try number `attempt` of a run, where 0 is the first run; `None` is this
/// device. Further tries rotate over the fleet devices with the system `local`, by id, and then
/// this device, so with another device two tries in a row are never on the same one.
pub fn place(fleet: &BTreeMap<String, Arc<RemoteRepo>>, local: Os, attempt: u64) -> Option<Arc<RemoteRepo>> {
    let index = attempt.checked_sub(1)?;
    let others: Vec<_> = fleet.values().filter(|remote| remote.os == local).collect();
    // The turn past the last device is this device.
    let turn = index % (others.len() as u64 + 1);
    others.get(turn as usize).map(|&remote| Arc::clone(remote))
}

/// Runs the plain gate steps of `commit` on `remote`, a device of the local system, in a thread.
/// See [`system_gate`]; the remote gate reports no crashed steps, prepare output or busy
/// limiter. Once `cancel` is set no further step starts. A green gate of a project with
/// `mutants` gets the `mutants` step run here, in a clone of the commit; a survivor is red (R-056).
pub(crate) fn spawn_retry_gate(
    remote: Arc<RemoteRepo>,
    repo: PathBuf,
    unit: String,
    commit: String,
    steps: Vec<Step>,
    (cancel, judge): (Arc<AtomicBool>, Option<KnownJudge>),
    mutants: Option<MutantAsk>,
) -> JoinHandle<GateRun> {
    // The steps are those of the local system, so on Windows all of them are meant for it.
    let windows = remote.os == Os::Windows;
    let steps: Vec<_> = steps.into_iter().map(|step| (step, windows)).collect();
    std::thread::spawn(move || {
        let gate = catch_unwind(AssertUnwindSafe(|| {
            system_gate(&remote, &repo, &unit, &commit, &steps, (&cancel, judge.as_ref()))
        }));
        // A panicked gate leaves no steps, which is no result.
        let (mut gate, mut missing_tools) = gate.unwrap_or_else(|_| (Gate::planned(Vec::<String>::new()), Vec::new()));
        let mut unstarted_all = Vec::new();
        let wanted = |ask: &MutantAsk| {
            let changed = crate::touched::changed(&ask.repo, &ask.base, &ask.commit);
            ask.pick.skipped(changed.as_deref()).is_none()
        };
        if let Some(ask) = mutants.filter(|_| gate.outcome() == Outcome::Green).filter(wanted) {
            let made = create_unit_folder(&ask.repo, &ask.folder, &unit, &commit);
            let (step, unstarted, missing) = made.map_or_else(
                |error| {
                    eprintln!("kapel: no mutants for unit {unit:?}: {error}");
                    let step = StepResult {
                        name: "mutants".to_owned(),
                        exit: None,
                    };
                    let unstarted = Unstarted {
                        step: step.name.clone(),
                        text: error.to_string(),
                    };
                    (step, Some(unstarted), Vec::new())
                },
                |()| mutants_step(&ask, &cancel),
            );
            gate.steps.push(step);
            unstarted_all.extend(unstarted);
            missing_tools.extend(missing);
            missing_tools.sort();
            missing_tools.dedup();
            // A failed removal must not change the result of the gate.
            drop(std::fs::remove_dir_all(&ask.folder));
        }
        GateRun {
            gate,
            prepare_output: None,
            crashed: Vec::new(),
            limiter_busy: false,
            unstarted: unstarted_all,
            missing_tools,
        }
    })
}

/// What a run of gate steps with split suites on another device is made of.
pub(crate) struct SplitRun<'a> {
    pub(crate) repo: &'a Path,
    /// The local clone of the commit, where listed suites are split into their parts.
    pub(crate) folder: &'a Path,
    /// The name the gate folder on the device is made from.
    pub(crate) unit: &'a str,
    pub(crate) commit: &'a str,
    pub(crate) suites: &'a Suites,
    /// What excuses the red steps, as for the local run of the gate (R-112).
    pub(crate) judge: Option<KnownJudge>,
}

/// The gate of `steps` on `remote`. Listed suites are first split into their parts here, as for a
/// local gate; a busy limiter is waited out, and a panic is no result (R-064, R-071).
pub(crate) fn run_split_gate(
    remote: &Arc<RemoteRepo>,
    job: &SplitRun<'_>,
    steps: &[Step],
    (limiter, sandbox): (&Limiter, &Sandbox),
    waited: &AtomicBool,
) -> GateRun {
    let units = job.folder.parent().unwrap_or(job.folder);
    let run = || {
        let mut busy = false;
        let parts = job
            .suites
            .expand(steps.to_vec(), job.folder, units, limiter, sandbox, &mut busy);
        if busy {
            return unrun(&parts, true);
        }
        let (remote, repo) = (Arc::clone(remote), job.repo.to_path_buf());
        let (unit, commit) = (job.unit.to_owned(), job.commit.to_owned());
        let thread = spawn_retry_gate(
            remote,
            repo,
            unit,
            commit,
            parts.clone(),
            (Arc::default(), job.judge.clone()),
            None,
        );
        thread.join().unwrap_or_else(|_| unrun(&parts, false))
    };
    wait_while_busy(run, std::thread::sleep, waited)
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_device::DeviceId;
    use kapel_model::RunOutcome;
    use std::sync::atomic::Ordering;

    #[test]
    fn further_tries_rotate_over_the_devices_of_the_local_system_and_this_one() -> Result<(), Box<dyn std::error::Error>>
    {
        let fixture = Fixture::new("retryplace", LOCAL_SH);
        let mut fleet = BTreeMap::new();
        let cases = [
            ("a", Os::Windows, ["-", "-", "-", "-", "-"]),
            ("c", Os::Linux, ["-", "c", "-", "c", "-"]),
            ("b", Os::Linux, ["-", "b", "c", "-", "b"]),
        ];
        for (id, os, expected) in cases {
            let mut remote = fixture.remote();
            (remote.os, remote.device.id) = (os, DeviceId::new(id).map_err(|error| format!("{error:?}"))?);
            fleet.insert(id.to_owned(), Arc::new(remote));
            let placed: Vec<_> = (0..5)
                .map(|attempt| place(&fleet, Os::Linux, attempt))
                .map(|found| found.map_or("-".to_owned(), |remote| remote.device.id.as_str().to_owned()))
                .collect();
            assert_eq!(placed, expected, "after {id}");
        }
        Ok(())
    }

    #[test]
    fn a_retry_gate_is_green_or_red_and_a_lost_connection_gives_no_result() -> Result<(), Box<dyn std::error::Error>> {
        let cases = [
            (LOCAL_SH, "true", RunOutcome::Green),
            (LOCAL_SH, "false", RunOutcome::Red),
            ("exit 255", "true", RunOutcome::NoResult),
        ];
        for (number, (ssh, run, expected)) in cases.into_iter().enumerate() {
            let fixture = Fixture::new(&format!("retrygate-{number}"), ssh);
            let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
            let step = Step {
                name: "s".into(),
                run: run.into(),
                heavy: false,
                timeout_secs: 60,
            };
            let thread = spawn_retry_gate(
                Arc::new(fixture.remote()),
                repo,
                "U-1".into(),
                commit,
                vec![step],
                (Arc::default(), None),
                None,
            );
            let done = thread.join().map_err(|_| "the gate thread failed")?;
            assert_eq!(done.gate.outcome(), expected, "{ssh} {run}");
            assert_eq!(done.gate.steps.len(), 1);
            assert!(done.crashed.is_empty() && done.prepare_output.is_none() && !done.limiter_busy);
        }
        Ok(())
    }

    #[test]
    fn a_green_retry_gate_runs_the_mutants_here_and_a_survivor_makes_it_red() -> Result<(), Box<dyn std::error::Error>>
    {
        use crate::mutantlist::ListAsk;
        use kapel_project::fastchecks::Mutants;
        let cases = [("true", "true", 1), ("true", "false", 0), ("false", "true", -1)];
        for (number, (step, mutant, want)) in cases.into_iter().enumerate() {
            let fixture = Fixture::new(&format!("retrymutants-{number}"), LOCAL_SH);
            let (base, repo) = (fixture.commit(), fixture.0.join("repo"));
            // The tip adds the covered line 1 of `x` to the base.
            std::fs::write(repo.join("x"), "one\n")?;
            let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
            let commit = ["-c", "commit.gpgsign=false", "commit", "-q", "-m", "two"];
            core_git(&repo, &["add", "x"])?;
            core_git(&repo, &[&identity[..], &commit[..]].concat())?;
            let commit = String::from_utf8(core_git(&repo, &["rev-parse", "HEAD"])?)?
                .trim()
                .to_owned();
            let commands = Mutants {
                coverage: "printf 'x:1\\n'".into(),
                candidates: "printf 'x:1:y\\n'".into(),
                run: mutant.into(),
                timeout: 30,
            };
            let ask = MutantAsk {
                list: ListAsk {
                    project: "demo".into(),
                    limiter: Limiter::default(),
                    timeout: 30,
                },
                repo: repo.clone(),
                folder: fixture.0.join("mutants-clone"),
                base,
                commit: commit.clone(),
                commands,
                store: fixture.0.join("U-1.mutants.json"),
                pick: Default::default(),
            };
            let run = Step {
                name: "s".into(),
                run: step.into(),
                heavy: false,
                timeout_secs: 60,
            };
            let remote = Arc::new(fixture.remote());
            let thread = spawn_retry_gate(
                remote,
                repo,
                "U-1".into(),
                commit,
                vec![run],
                (Arc::default(), None),
                Some(ask),
            );
            let done = thread.join().map_err(|_| "the gate thread failed")?;
            let names: Vec<_> = done.gate.steps.iter().map(|one| one.name.as_str()).collect();
            // A red gate runs no mutants; a survivor is red.
            let expected: &[&str] = if want < 0 { &["s"] } else { &["s", "mutants"] };
            assert_eq!(names, expected, "{step} {mutant}");
            let outcome = if want == 0 { RunOutcome::Green } else { RunOutcome::Red };
            assert_eq!(done.gate.outcome(), outcome, "{step} {mutant}");
            assert!(!fixture.0.join("mutants-clone").exists());
        }
        Ok(())
    }

    #[test]
    fn a_device_retry_of_the_mutants_keeps_its_reason_and_missing_tools() -> Result<(), Box<dyn std::error::Error>> {
        use crate::mutantlist::ListAsk;
        use kapel_project::fastchecks::Mutants;
        let missing = r#"echo 'missing-tool: coverage' > "$KAPEL_TOOL_REPORT"; exit 69"#;
        let cases = [
            (missing, "missing tool: coverage", vec!["coverage".to_owned()]),
            ("exit 69", "a mutant command did not run", Vec::new()),
        ];
        for (number, (coverage, text, tools)) in cases.into_iter().enumerate() {
            let fixture = Fixture::new(&format!("retrywhy-{number}"), LOCAL_SH);
            let (base, repo) = (fixture.commit(), fixture.0.join("repo"));
            std::fs::write(repo.join("x"), "one\n")?;
            let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
            let commit = ["-c", "commit.gpgsign=false", "commit", "-q", "-m", "two"];
            core_git(&repo, &["add", "x"])?;
            core_git(&repo, &[&identity[..], &commit[..]].concat())?;
            let commit = String::from_utf8(core_git(&repo, &["rev-parse", "HEAD"])?)?
                .trim()
                .to_owned();
            let ask = MutantAsk {
                list: ListAsk {
                    project: "demo".into(),
                    limiter: Limiter::default(),
                    timeout: 30,
                },
                repo: repo.clone(),
                folder: fixture.0.join("mutants-clone"),
                base,
                commit: commit.clone(),
                commands: Mutants {
                    coverage: coverage.into(),
                    candidates: "printf 'x:1:y\\n'".into(),
                    run: "true".into(),
                    timeout: 30,
                },
                store: fixture.0.join("U-1.mutants.json"),
                pick: Default::default(),
            };
            let run = Step {
                name: "s".into(),
                run: "true".into(),
                heavy: false,
                timeout_secs: 60,
            };
            let thread = spawn_retry_gate(
                Arc::new(fixture.remote()),
                repo,
                "U-1".into(),
                commit,
                vec![run],
                (Arc::default(), None),
                Some(ask),
            );
            let done = thread.join().map_err(|_| "the gate thread failed")?;
            let last = done.gate.steps.last().map(|one| (one.name.as_str(), one.exit));
            assert_eq!(last, Some(("mutants", None)), "{coverage}");
            assert_eq!(done.missing_tools, tools, "{coverage}");
            let [one] = done.unstarted.as_slice() else {
                return Err(format!("{:?}", done.unstarted).into());
            };
            assert!(one.step == "mutants" && one.text.starts_with(text), "{one:?}");
        }
        Ok(())
    }

    #[test]
    fn a_gate_with_no_result_retried_on_a_device_ends_with_the_mutants_step_only_with_mutants()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::mutantlist::ListAsk;
        use crate::reviews::{ReviewCtx, Reviews};
        use kapel_core::core::Core;
        use kapel_journal::Recorded;
        use kapel_project::fastchecks::Mutants;
        use kapel_wire::buildloop::Signal;
        for (with, want) in [(true, vec!["s", "mutants"]), (false, vec!["s"])] {
            let fixture = Fixture::new(&format!("retryreal-{with}"), LOCAL_SH);
            let (base, repo) = (fixture.commit(), fixture.0.join("repo"));
            // The tip adds the covered line 1 of `x` to the base.
            std::fs::write(repo.join("x"), "one\n")?;
            let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
            let commit = ["-c", "commit.gpgsign=false", "commit", "-q", "-m", "two"];
            core_git(&repo, &["add", "x"])?;
            core_git(&repo, &[&identity[..], &commit[..]].concat())?;
            let tip = String::from_utf8(core_git(&repo, &["rev-parse", "HEAD"])?)?
                .trim()
                .to_owned();
            let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
            let handed = serde_json::json!({"unit": "U-1", "commit": tip, "session": "1"});
            let made = serde_json::json!({"number": "2", "role": "reviewer"});
            for (kind, role, data) in [
                ("result_handed_in", "executor", handed),
                ("session_created", "reviewer", made),
            ] {
                let event =
                    serde_json::json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": role}, "data": data});
                core.record(serde_json::from_value(event)?)?;
            }
            let mut reviews = Reviews::default();
            reviews.set_fleet(BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]));
            reviews.set_mutants(with.then(|| MutantAsk {
                list: ListAsk {
                    project: "demo".into(),
                    limiter: Limiter::default(),
                    timeout: 30,
                },
                repo: repo.clone(),
                folder: fixture.0.join("mutants"),
                base: String::new(),
                commit: String::new(),
                commands: Mutants {
                    coverage: "printf 'x:1\\n'".into(),
                    candidates: "printf 'x:1:y\\n'".into(),
                    run: "true".into(),
                    timeout: 30,
                },
                store: PathBuf::new(),
                pick: Default::default(),
            }));
            reviews.handed_in("U-1", &tip, &base);
            let ctx = ReviewCtx {
                repo: &repo,
                project: "p",
                env_version: "env-1",
                system: Os::Linux,
            };
            reviews.answer(&mut core, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
            let steps = |_, _: &str, _| {
                let run = Step {
                    name: "s".into(),
                    run: "true".into(),
                    heavy: false,
                    timeout_secs: 60,
                };
                vec![(run, false)]
            };
            // The first try on this device gives no result; the retry goes to the fleet device.
            let mut spawn = |_: &[Recorded], _: &str, _: &str, _: Arc<AtomicBool>, _| {
                let steps = vec![StepResult {
                    name: "s".into(),
                    exit: None,
                }];
                let gate = GateRun {
                    gate: Gate { steps },
                    prepare_output: None,
                    crashed: Vec::new(),
                    limiter_busy: false,
                    unstarted: Vec::new(),
                    missing_tools: Vec::new(),
                };
                std::thread::spawn(move || gate)
            };
            let mut signals = Vec::new();
            while signals.is_empty() {
                signals = reviews.advance_reusing(&mut core, &ctx, &|_, _| Vec::new(), &steps, &mut spawn);
                std::thread::yield_now();
            }
            let retried = core
                .events_after(0)
                .iter()
                .map(Recorded::event)
                .find(|e| e.kind == "gate_retried");
            assert_eq!(retried.and_then(|e| e.device.as_deref()), Some("dev-a"));
            let [Signal::Gated { gate, .. }] = signals.as_slice() else {
                return Err("no Gated signal".into());
            };
            let names: Vec<_> = gate.steps.iter().map(|one| one.name.as_str()).collect();
            assert_eq!(names, want, "mutants {with}");
        }
        Ok(())
    }

    #[test]
    fn a_retry_gate_with_a_judgment_excuses_the_known_red() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("retrygate-judged", LOCAL_SH);
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let step = Step {
            name: "s".into(),
            run: "echo 'test-outcome: a | fail'; false".into(),
            heavy: false,
            timeout_secs: 60,
        };
        let known = KnownJudge {
            known: Some(kapel_gate::knownred::KnownRed::from_names(&["a".to_owned()])),
            ..KnownJudge::default()
        };
        for (judge, want) in [(Some(known), RunOutcome::Green), (None, RunOutcome::Red)] {
            let remote = Arc::new(fixture.remote());
            let thread = spawn_retry_gate(
                remote,
                repo.clone(),
                "U-1".into(),
                commit.clone(),
                vec![step.clone()],
                (Arc::default(), judge),
                None,
            );
            let done = thread.join().map_err(|_| "the gate thread failed")?;
            assert_eq!(done.gate.outcome(), want);
        }
        Ok(())
    }

    #[test]
    fn a_split_gate_with_a_judgment_excuses_the_known_red() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("splitgate-judged", LOCAL_SH);
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let step = Step {
            name: "s".into(),
            run: "echo 'test-outcome: a | fail'; false".into(),
            heavy: false,
            timeout_secs: 60,
        };
        let known = KnownJudge {
            known: Some(kapel_gate::knownred::KnownRed::from_names(&["a".to_owned()])),
            ..KnownJudge::default()
        };
        let remote = Arc::new(fixture.remote());
        for (judge, want) in [(Some(known), RunOutcome::Green), (None, RunOutcome::Red)] {
            let job = SplitRun {
                repo: &repo,
                folder: &repo,
                unit: "U-1",
                commit: &commit,
                suites: &Suites::default(),
                judge,
            };
            let sandbox = crate::wingate::sandbox();
            let run = run_split_gate(
                &remote,
                &job,
                std::slice::from_ref(&step),
                (&Limiter::default(), &sandbox),
                &AtomicBool::new(false),
            );
            assert_eq!(run.gate.outcome(), want);
        }
        Ok(())
    }

    #[test]
    fn a_flag_set_during_the_first_step_keeps_the_second_from_starting() -> Result<(), Box<dyn std::error::Error>> {
        // The stand-in holds the first step until the test lets it go, and notes a second one.
        let ssh = format!(
            r#"for last; do :; done; case "$last" in *"true first"*) touch "$0.first"; while test -d "${{0%/*}}" && ! test -e "$0.go"; do sleep 0.02; done;; *"true second"*) touch "$0.second";; esac; {LOCAL_SH}"#
        );
        let fixture = Fixture::new("retrygate-cancel", &ssh);
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let steps = ["true first", "true second"].map(|run| Step {
            name: run.into(),
            run: run.into(),
            heavy: false,
            timeout_secs: 60,
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let remote = Arc::new(fixture.remote());
        let thread = spawn_retry_gate(
            remote,
            repo,
            "U-1".into(),
            commit,
            steps.to_vec(),
            (cancel.clone(), None),
            None,
        );
        while !fixture.0.join("ssh.first").exists() {
            assert!(!thread.is_finished(), "the first step never started");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        cancel.store(true, Ordering::Relaxed);
        std::fs::write(fixture.0.join("ssh.go"), "")?;
        let done = thread.join().map_err(|_| "the gate thread failed")?;
        let exits: Vec<_> = done.gate.steps.iter().map(|step| step.exit).collect();
        assert_eq!(exits, [Some(0), None]);
        assert!(!fixture.0.join("ssh.second").exists());
        assert_eq!(std::fs::read_dir(fixture.0.join("root/proj-a"))?.count(), 0);
        Ok(())
    }
}
