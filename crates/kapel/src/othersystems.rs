//! The gate results of the other required systems, recorded as marks of a handed-in commit (R-133, R-068).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use kapel_core::core::{Core, CoreError};
use kapel_device::Os;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::required::system_name;
use kapel_gate::results::RunDecision;
use kapel_gate::steps::{Gate, StepResult};
use kapel_gate::systemstore::OsResultStore;
use kapel_journal::Recorded;
use kapel_model::RunOutcome;
use kapel_runs::local::Step;
use kapel_wire::inbox::{record_item, record_withdrawal};
use kapel_wire::settingslog::device_loss_retries;
use kapel_wire::systemgate::{record_system_mark, system_store, unit_releases};
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;

use crate::gatejudge::KnownJudge;
use crate::recover::program_event;
use crate::remoteclone::RemoteRepo;
use crate::reviews::ReviewCtx;
use crate::systemsgate::{pick, spawn_system_gate};
use crate::systemwait::{ask_for_system, is_waiting, withdraw_system_wait};

/// The journal kind of one more try of a gate with no result.
const RETRIED: &str = "system_gate_retried";

/// The steps of a system, each with its mark for Windows.
type StepsOf<'a> = &'a dyn Fn(Os) -> Vec<(Step, bool)>;

/// The gate of one system under one environment key.
struct Gating {
    system: Os,
    fingerprint: Fingerprint,
    progress: Progress,
}

/// How far a gate of another system got.
enum Progress {
    Running(JoinHandle<Gate>),
    /// The result is kept until the journal takes its mark or one more try.
    Ended(Gate),
    /// The mark is recorded at this seq: the gate runs again only after a later release of the unit.
    Recorded(u64),
}

impl Progress {
    /// Takes the result of a thread that finished.
    fn advanced(self) -> Self {
        match self {
            // A panicked thread leaves no steps, which is no result.
            Self::Running(thread) if thread.is_finished() => {
                Self::Ended(thread.join().unwrap_or_else(|_| Gate::planned(Vec::<String>::new())))
            }
            other => other,
        }
    }
}

/// The fleet and the gates running on it, per unit and commit.
#[derive(Default)]
pub struct OtherSystems {
    fleet: BTreeMap<String, Arc<RemoteRepo>>,
    running: BTreeMap<(String, String), Vec<Gating>>,
}

impl OtherSystems {
    pub fn new(fleet: BTreeMap<String, Arc<RemoteRepo>>) -> Self {
        Self {
            fleet,
            running: BTreeMap::new(),
        }
    }

    /// True once every required system but `local` has its mark of `commit` under the environment
    /// key `ctx.env_version`; until then it starts the missing gates, runs again those with no
    /// result while retries are left, records the others that ended,
    /// and asks the owner for a device that is missing. `steps` gives the steps of a system, and
    /// `judge` excuses the known red of a step as the unit gate does (R-112).
    pub(crate) fn ready(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        (unit, commit): (&str, &str),
        (required, local): (&[Os], Os),
        (steps, judge): (StepsOf<'_>, Option<&KnownJudge>),
    ) -> bool {
        let mut all = true;
        for &system in required.iter().filter(|&&system| system != local) {
            match self.collect(core, ctx, (unit, commit), system, (steps, judge)) {
                Ok(marked) => all &= marked,
                Err(error) => {
                    eprintln!("kapel: no gate mark of another system for unit {unit:?}: {error}");
                    all = false;
                }
            }
        }
        all
    }

    /// Whether `system` has its mark; if not, moves its gate one step on.
    fn collect(
        &mut self,
        core: &mut Core,
        ctx: &ReviewCtx,
        (unit, commit): (&str, &str),
        system: Os,
        (steps, judge): (StepsOf<'_>, Option<&KnownJudge>),
    ) -> Result<bool, CoreError> {
        // Ahead of the stored mark: the step may be added while the refused commit is still handed in.
        let refusal = refusal_id(ctx.project, unit, system);
        if is_waiting(core, &refusal) && !steps(system).is_empty() {
            record_withdrawal(
                core,
                ctx.project,
                &refusal,
                "the project has a gate step for the system",
            )?;
        }
        let fingerprint = Fingerprint::of(commit, ctx.env_version);
        let mut store =
            system_store(core.events_after(0)).map_err(|error| CoreError::JournalFault(error.to_string()))?;
        if matches!(store.decide(system, &fingerprint), RunDecision::Reuse(_)) {
            return Ok(true);
        }
        let gates = self.running.entry((unit.to_owned(), commit.to_owned())).or_default();
        gates
            .retain(|gating| !matches!(gating.progress, Progress::Recorded(at) if released_after(core, ctx, unit, at)));
        let found = gates
            .iter()
            .position(|gating| gating.system == system && gating.fingerprint == fingerprint);
        if let Some(index) = found {
            let gating = &mut gates[index];
            gating.progress = std::mem::replace(&mut gating.progress, Progress::Recorded(0)).advanced();
            let Progress::Ended(gate) = &gating.progress else {
                return Ok(false);
            };
            if gate.outcome() != RunOutcome::NoResult || !retry(core, ctx, &self.fleet, (unit, commit), system)? {
                let mark = GateMark::from_gate(gate, fingerprint.clone());
                let at = core.next_seq()?;
                record_system_mark(core, ctx.project, &mut store, unit, system, mark)?;
                gating.progress = Progress::Recorded(at);
                // The store keeps no mark with no result.
                return Ok(matches!(store.decide(system, &fingerprint), RunDecision::Reuse(_)));
            }
            gates.swap_remove(index);
        }
        let planned = steps(system);
        if planned.is_empty() {
            refuse(core, ctx, (unit, commit), system, &mut store, fingerprint)?;
            return Ok(true);
        }
        let further = further_tries(core, ctx, (unit, commit), system);
        let Some(remote) = pick(&self.fleet, system, further) else {
            ask_for_system(core, ctx.project, unit, system)?;
            return Ok(false);
        };
        withdraw_system_wait(core, ctx.project, unit, system)?;
        let (repo, commit) = (ctx.repo.to_path_buf(), commit.to_owned());
        let thread = spawn_system_gate(remote, repo, unit.to_owned(), commit, planned, judge.cloned());
        gates.push(Gating {
            system,
            fingerprint,
            progress: Progress::Running(thread),
        });
        Ok(false)
    }
}

fn released_after(core: &Core, ctx: &ReviewCtx, unit: &str, seq: u64) -> bool {
    unit_releases(core.events_after(0))
        .any(|(at, project, released)| at > seq && project == ctx.project && released == unit)
}

fn refusal_id(project: &str, unit: &str, system: Os) -> String {
    format!("no-gate-step-{project}-{unit}-{}", system_name(system))
}

/// Refuses a required system that has no gate step: no device is asked, the refusal is journalled
/// once per commit, the owner is told once while the item waits, and a red mark with the reason
/// settles the unit as rework instead of a wait (R-064).
fn refuse(
    core: &mut Core,
    ctx: &ReviewCtx,
    (unit, commit): (&str, &str),
    system: Os,
    store: &mut OsResultStore,
    fingerprint: Fingerprint,
) -> Result<(), CoreError> {
    let name = system_name(system);
    let reason = match system {
        Os::Windows => format!("the project requires {name} and no gate step is marked for it"),
        _ => format!("the project requires {name} and has no gate step for it"),
    };
    let journalled = core.events_after(0).iter().map(Recorded::event).any(|e| {
        e.kind == "system_gate_refused"
            && e.project == ctx.project
            && e.unit.as_deref() == Some(unit)
            && e.commit.as_deref() == Some(commit)
            && e.data.as_ref().is_some_and(|data| data["system"] == name)
    });
    if !journalled {
        let mut event = program_event(ctx.project, "system_gate_refused", Some(unit));
        event.commit = Some(commit.to_owned());
        event.data = Some(json!({"system": name, "reason": reason}));
        core.record(event)?;
    }
    let id = refusal_id(ctx.project, unit, system);
    if !is_waiting(core, &id) {
        let item = InboxItem::new(&id, ctx.project, InboxKind::DeviceNeeded, &reason, unit)
            .map_err(|error| CoreError::JournalFault(format!("{error:?}")))?;
        record_item(core, &item)?;
    }
    let steps = vec![StepResult {
        name: reason,
        exit: Some(1),
    }];
    record_system_mark(
        core,
        ctx.project,
        store,
        unit,
        system,
        GateMark::from_gate(&Gate { steps }, fingerprint),
    )?;
    Ok(())
}

/// The further tries of the gate of `system` journalled for the unit and commit under the
/// environment version of `ctx`.
fn further_tries(core: &Core, ctx: &ReviewCtx, (unit, commit): (&str, &str), system: Os) -> u64 {
    let (project, version) = (ctx.project, ctx.env_version);
    let system = system_name(system);
    let events = core.events_after(0).iter().map(Recorded::event);
    let own = events.filter(|e| e.kind == RETRIED && e.project == project);
    let same = own.filter(|e| e.unit.as_deref() == Some(unit) && e.commit.as_deref() == Some(commit));
    same.filter(|e| e.package_version.as_deref() == Some(version))
        .filter(|e| e.data.as_ref().is_some_and(|data| data["system"] == system))
        .count() as u64
}

/// Journals one more try of the gate of `system`, naming the device of `fleet` it goes to; false
/// when the setting device_loss_retries allows no more under this environment version (R-064).
fn retry(
    core: &mut Core,
    ctx: &ReviewCtx,
    fleet: &BTreeMap<String, Arc<RemoteRepo>>,
    (unit, commit): (&str, &str),
    system: Os,
) -> Result<bool, CoreError> {
    let limit = device_loss_retries(core.events_after(0), ctx.project);
    let done = further_tries(core, ctx, (unit, commit), system);
    if done >= limit {
        return Ok(false);
    }
    let device = pick(fleet, system, done + 1).map(|remote| remote.device.id.as_str().to_owned());
    let mut event = program_event(ctx.project, RETRIED, Some(unit));
    event.commit = Some(commit.to_owned());
    event.package_version = Some(ctx.env_version.to_owned());
    event.data = Some(json!({"system": system_name(system), "try": done + 1, "device": device}));
    core.record(event)?;
    Ok(true)
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_device::DeviceId;
    use kapel_wire::inbox::record_answer;
    use kapel_word::{Inbox, Origin, WordRecorder};
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    #[test]
    fn a_mark_is_recorded_at_once_and_no_result_after_the_retries() -> Result<(), Box<dyn std::error::Error>> {
        let cases = [
            ("true", RunOutcome::Green, 1),
            ("false", RunOutcome::Red, 1),
            ("true once", RunOutcome::Green, 2),
            ("exit 255", RunOutcome::NoResult, 3),
        ];
        for (number, (run, expected, runs)) in cases.into_iter().enumerate() {
            check(&number.to_string(), run, expected, runs, false)?;
            // Each ended gate first meets a journal that refuses the write.
            check(&format!("{number}-lost"), run, expected, runs, true)?;
        }
        Ok(())
    }

    fn check(
        name: &str,
        run: &str,
        expected: RunOutcome,
        runs: u64,
        lost: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        // The stand-in loses the connection the first time it is asked to run the step "true once".
        let ssh = format!(
            r#"for last; do :; done; case "$last" in *"true once"*) mkdir "$0.lost" 2>/dev/null && exit 255;; esac; {LOCAL_SH}"#
        );
        let fixture = Fixture::new(&format!("othersystems-{name}"), &ssh);
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
        let mut others = OtherSystems::new(fleet);
        let ctx = ReviewCtx {
            repo: &repo,
            project: "proj-a",
            env_version: "env-1",
            system: Os::Windows,
        };
        let spawned = Cell::new(0);
        let steps = |_| {
            spawned.set(spawned.get() + 1);
            let step = Step {
                name: "s".into(),
                run: run.into(),
                heavy: false,
                timeout_secs: 60,
            };
            vec![(step, false)]
        };
        let required = [Os::Windows, Os::Linux];
        let started = Instant::now();
        let marked = |core: &Core| {
            core.events_after(0)
                .iter()
                .any(|r| r.event().kind == "system_gate_result")
        };
        while !marked(&core) {
            let busy = |gating: &Gating| matches!(&gating.progress, Progress::Running(t) if !t.is_finished());
            while others.running.values().flatten().any(busy) {
                assert!(started.elapsed() < Duration::from_secs(60), "the gate does not end");
                std::thread::sleep(Duration::from_millis(20));
            }
            if lost {
                core.fail_journal_for_tests("disk full");
                others.ready(
                    &mut core,
                    &ctx,
                    ("U-1", &commit),
                    (&required, Os::Windows),
                    (&steps, None),
                );
                core.retry_journal()?;
                assert!(!marked(&core), "{run}");
            }
            others.ready(
                &mut core,
                &ctx,
                ("U-1", &commit),
                (&required, Os::Windows),
                (&steps, None),
            );
            assert!(started.elapsed() < Duration::from_secs(60), "no mark");
        }
        let ready = others.ready(
            &mut core,
            &ctx,
            ("U-1", &commit),
            (&required, Os::Windows),
            (&steps, None),
        );
        assert_eq!(ready, expected != RunOutcome::NoResult, "{run}");
        assert_eq!(spawned.get(), runs, "{run}");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let retried = events.clone().filter(|e| e.kind == RETRIED);
        let tries: Vec<_> = retried.map(|e| (e.unit.clone(), e.data.clone())).collect();
        let wanted = (1..runs).map(|n| {
            (
                Some("U-1".to_owned()),
                Some(json!({"system": "linux", "try": n, "device": "dev-a"})),
            )
        });
        assert_eq!(tries, wanted.collect::<Vec<_>>(), "{run}");
        let marks: Vec<_> = events.filter(|e| e.kind == "system_gate_result").collect();
        assert_eq!(marks.len(), 1, "{run}");
        let data = marks[0].data.as_ref().ok_or("no data")?;
        assert_eq!(data["system"], "linux");
        assert_eq!(data["mark"]["outcome"], json!(expected), "{run}");
        let fingerprint = Fingerprint::of(&commit, "env-1");
        assert_eq!(data["mark"]["fingerprint"], json!(fingerprint));
        Ok(())
    }

    #[test]
    fn a_release_of_the_unit_starts_the_gate_of_a_recorded_mark_again() -> Result<(), Box<dyn std::error::Error>> {
        for (number, script) in ["exit 0", "exit 255"].into_iter().enumerate() {
            let fixture = Fixture::new(&format!("othersystems-released-{number}"), script);
            let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
            let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
            let mut remote = fixture.remote();
            remote.os = Os::Windows;
            let mut others = OtherSystems::new(BTreeMap::from([("dev-a".to_owned(), Arc::new(remote))]));
            let ctx = ReviewCtx {
                repo: &repo,
                project: "proj-a",
                env_version: "env-1",
                system: Os::Linux,
            };
            let spawned = Cell::new(0);
            let steps = |_| {
                spawned.set(spawned.get() + 1);
                let step = Step {
                    name: "s".into(),
                    run: "true".into(),
                    heavy: false,
                    timeout_secs: 60,
                };
                vec![(step, true)]
            };
            let marks = |core: &Core| {
                let events = core.events_after(0).iter().map(Recorded::event);
                events.filter(|e| e.kind == "system_gate_result").count()
            };
            let mut tick = |core: &mut Core| {
                let required = ([Os::Windows].as_slice(), Os::Linux);
                others.ready(core, &ctx, ("U-1", &commit), required, (&steps, None))
            };
            let started = Instant::now();
            let until_marked = |core: &mut Core, count, tick: &mut dyn FnMut(&mut Core) -> bool| {
                while marks(core) < count {
                    assert!(started.elapsed() < Duration::from_secs(60), "no mark {count}: {script}");
                    tick(core);
                    std::thread::sleep(Duration::from_millis(20));
                }
            };
            until_marked(&mut core, 1, &mut tick);
            let first = spawned.get();
            release(&mut core, "q1", "U-2")?;
            let green = script == "exit 0";
            assert_eq!(tick(&mut core), green, "{script}");
            assert_eq!(spawned.get(), first, "{script}");
            release(&mut core, "q2", "U-1")?;
            assert!(!tick(&mut core), "{script}");
            assert_eq!(spawned.get(), first + 1, "{script}");
            until_marked(&mut core, 2, &mut tick);
            assert_eq!(tick(&mut core), green, "{script}");
            assert_eq!(spawned.get(), first + 1, "{script}");
        }
        Ok(())
    }

    fn release(core: &mut Core, id: &str, unit: &str) -> Result<(), Box<dyn std::error::Error>> {
        let options = vec!["a".to_owned(), "b".to_owned()];
        let item = InboxItem::question(id, "proj-a", "Which?", unit, options, 0, Some(unit.into()));
        let item = item.map_err(|error| format!("{error:?}"))?;
        record_item(core, &item)?;
        let mut inbox = Inbox::default();
        inbox.add(item).map_err(|error| format!("{error:?}"))?;
        let origin = Origin::OwnerPanel { panel: "main".into() };
        let mut words = WordRecorder::new();
        let answer = inbox.answer(id, origin, Some(1), "again".into(), 5, None, None, &mut words);
        Ok(record_answer(core, &answer.map_err(|error| format!("{error:?}"))?)?)
    }

    #[test]
    fn a_required_system_with_no_gate_step_is_refused_once_with_the_reason() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("othersystems-nosteps", "exit 99");
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        let mut others = OtherSystems::new(BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]));
        let ctx = ReviewCtx {
            repo: &repo,
            project: "proj-a",
            env_version: "env-1",
            system: Os::Linux,
        };
        for _ in 0..3 {
            let ready = others.ready(
                &mut core,
                &ctx,
                ("U-1", &commit),
                (&[Os::Windows], Os::Linux),
                (&|_| Vec::new(), None),
            );
            assert!(ready);
        }
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let kinds: Vec<_> = events.clone().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds[1..],
            ["system_gate_refused", "inbox_item_added", "system_gate_result"]
        );
        let reason = "the project requires windows and no gate step is marked for it";
        let mark = events.next_back().and_then(|e| e.data.as_ref()).ok_or("no mark")?;
        assert_eq!(
            (&mark["mark"]["outcome"], &mark["mark"]["failed_steps"]),
            (&json!("red"), &json!([reason]))
        );
        Ok(())
    }

    #[test]
    fn each_commit_is_refused_in_the_journal_and_a_new_step_withdraws_the_item()
    -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("othersystems-withdraw", "exit 99");
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        let mut others = OtherSystems::default();
        let ctx = ReviewCtx {
            repo: &fixture.0,
            project: "proj-a",
            env_version: "env-1",
            system: Os::Windows,
        };
        let none = |_| Vec::new();
        let step = |_| {
            let step = Step {
                name: "s".into(),
                run: "true".into(),
                heavy: false,
                timeout_secs: 60,
            };
            vec![(step, false)]
        };
        for commit in ["abc", "abc", "def", "def"] {
            assert!(others.ready(
                &mut core,
                &ctx,
                ("U-1", commit),
                (&[Os::Linux], Os::Windows),
                (&none, None)
            ));
        }
        let count = |core: &Core, kind: &str| core.events_after(0).iter().filter(|r| r.event().kind == kind).count();
        let events = core.events_after(0).iter().map(Recorded::event);
        let refused: Vec<_> = events.filter(|e| e.kind == "system_gate_refused").collect();
        let commits: Vec<_> = refused.iter().map(|e| e.commit.as_deref()).collect();
        assert_eq!(commits, [Some("abc"), Some("def")]);
        let reason = "the project requires linux and has no gate step for it";
        assert_eq!(refused[0].data, Some(json!({"system": "linux", "reason": reason})));
        assert_eq!(count(&core, "inbox_item_added"), 1);
        assert_eq!(count(&core, "inbox_item_withdrawn"), 0);
        // The step is added while the refused commit keeps its mark, then more passes follow.
        for _ in 0..2 {
            assert!(others.ready(
                &mut core,
                &ctx,
                ("U-1", "def"),
                (&[Os::Linux], Os::Windows),
                (&step, None)
            ));
        }
        assert_eq!(count(&core, "inbox_item_withdrawn"), 1);
        assert!(!is_waiting(&core, &refusal_id("proj-a", "U-1", Os::Linux)));
        Ok(())
    }

    #[test]
    fn a_gate_with_no_result_on_one_device_is_green_on_the_next() -> Result<(), Box<dyn std::error::Error>> {
        let lost = Fixture::new("othersystems-lost", "exit 255");
        let fixture = Fixture::new("othersystems-next", LOCAL_SH);
        let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        let mut next = fixture.remote();
        next.device.id = DeviceId::new("dev-b").map_err(|error| format!("{error:?}"))?;
        let fleet = [("dev-a", lost.remote()), ("dev-b", next)];
        let fleet = fleet.map(|(id, remote)| (id.to_owned(), Arc::new(remote)));
        let mut others = OtherSystems::new(BTreeMap::from(fleet));
        let ctx = ReviewCtx {
            repo: &repo,
            project: "proj-a",
            env_version: "env-1",
            system: Os::Windows,
        };
        let steps = |_| {
            let step = Step {
                name: "s".into(),
                run: "true".into(),
                heavy: false,
                timeout_secs: 60,
            };
            vec![(step, false)]
        };
        let started = Instant::now();
        while !others.ready(
            &mut core,
            &ctx,
            ("U-1", &commit),
            (&[Os::Linux], Os::Windows),
            (&steps, None),
        ) {
            assert!(started.elapsed() < Duration::from_secs(60), "no green mark");
            std::thread::sleep(Duration::from_millis(20));
        }
        let events = core.events_after(0).iter().map(Recorded::event);
        let retried: Vec<_> = events.filter(|e| e.kind == RETRIED).map(|e| e.data.clone()).collect();
        assert_eq!(retried, [Some(json!({"system": "linux", "try": 1, "device": "dev-b"}))]);
        Ok(())
    }

    #[test]
    fn a_gate_of_another_system_is_judged_by_the_known_red() -> Result<(), Box<dyn std::error::Error>> {
        let known = KnownJudge {
            known: Some(kapel_gate::knownred::KnownRed::from_names(&["a".to_owned()])),
            ..KnownJudge::default()
        };
        for (number, (judge, want)) in [(Some(known), RunOutcome::Green), (None, RunOutcome::Red)]
            .into_iter()
            .enumerate()
        {
            let fixture = Fixture::new(&format!("othersystems-judged-{number}"), LOCAL_SH);
            let (commit, repo) = (fixture.commit(), fixture.0.join("repo"));
            let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
            let fleet = BTreeMap::from([("dev-a".to_owned(), Arc::new(fixture.remote()))]);
            let mut others = OtherSystems::new(fleet);
            let ctx = ReviewCtx {
                repo: &repo,
                project: "proj-a",
                env_version: "env-1",
                system: Os::Windows,
            };
            let steps = |_| {
                let run = "echo 'test-outcome: a | fail'; false".into();
                let step = Step {
                    name: "test".into(),
                    run,
                    heavy: false,
                    timeout_secs: 60,
                };
                vec![(step, false)]
            };
            let started = Instant::now();
            let required = ([Os::Linux].as_slice(), Os::Windows);
            while !others.ready(&mut core, &ctx, ("U-1", &commit), required, (&steps, judge.as_ref())) {
                if core
                    .events_after(0)
                    .iter()
                    .any(|r| r.event().kind == "system_gate_result")
                {
                    break;
                }
                assert!(started.elapsed() < Duration::from_secs(60), "no mark");
                std::thread::sleep(Duration::from_millis(20));
            }
            let store = system_store(core.events_after(0))?;
            let fingerprint = Fingerprint::of(&commit, "env-1");
            let RunDecision::Reuse(mark) = store.decide(Os::Linux, &fingerprint) else {
                return Err("no mark".into());
            };
            assert_eq!(mark.outcome(), want, "{number}");
        }
        Ok(())
    }

    #[test]
    fn tries_are_counted_under_the_same_environment_version_only() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("othersystems-versions", LOCAL_SH);
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        // The default setting allows two more tries.
        for (version, expected) in [("env-1", [true, true, false]), ("env-2", [true, true, false])] {
            let ctx = ReviewCtx {
                repo: &fixture.0,
                project: "proj-a",
                env_version: version,
                system: Os::Windows,
            };
            for allowed in expected {
                let got = retry(&mut core, &ctx, &BTreeMap::new(), ("U-1", "abc"), Os::Linux)?;
                assert_eq!(got, allowed, "{version}");
            }
        }
        Ok(())
    }
}
