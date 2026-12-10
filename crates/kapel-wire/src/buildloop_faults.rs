//! Tests: a journal write that fails part way through a build loop step leaves only whole batches (R-091, R-099).

use crate::base::draft_in;
use crate::buildloop::tests::StandIn;
use crate::buildloop::{LoopError, Signal, step};
use crate::giveout::GiveOutInputs;
use crate::linestart::{Executor, ExecutorStart, Rejected};
use crate::pick::LoopContext;
use crate::status::MoveRecordError;
use crate::testdir::TestDir;
use kapel_core::core::{Core, CoreError};
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::{ReviewerFacts, Verdict};
use kapel_gate::steps::{Gate, StepResult};
use kapel_journal::{Recorded, State, Who, read_all};
use kapel_merge::queue::{Admitted, Entry, Failed};
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{UsageReading, parse_plan};
use kapel_sessions::NewEvent;
use serde_json::json;

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Counts the executor sessions it launches; in the case `failed` a launch fails, in `refused` no start is admitted.
struct Counting(usize, &'static str);

impl Executor for Counting {
    fn admit(&mut self, _unit: &str, _events: &[Recorded]) -> Result<Option<String>, Rejected> {
        if self.1 != "refused" {
            return Ok(None);
        }
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        let event = NewEvent {
            kind: "start_rejected".into(),
            project: "demo".into(),
            who,
            device: "dev-a".into(),
            package_version: None,
            data: json!({}),
        };
        Err(Rejected {
            reason: "not admitted".into(),
            event: Some(event),
        })
    }

    fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
        self.0 += 1;
        StandIn((self.1 == "failed").then_some("no launch")).start(unit)
    }
}

/// Next, Worked, Merged and FullRun of U-1; with `merge_fails` the third signal is MergeFailed, then Rework.
fn signals(merge_fails: bool) -> R<Vec<Signal>> {
    let tip = Fingerprint::of("abc", "1");
    let passed = StepResult {
        name: "test".into(),
        exit: Some(0),
    };
    let facts = ReviewerFacts {
        reviewer_session: "r".into(),
        executor_session: "e".into(),
        reviewer_started_at: 2,
        commit_at: 1,
        history_items: 0,
    };
    let verdict = Verdict::record(&facts, tip.clone(), true, "text").map_err(|e| format!("{e:?}"))?;
    let worked = Signal::Worked {
        unit: "U-1".into(),
        mark: GateMark::from_gate(&Gate { steps: vec![passed] }, tip.clone()),
        verdict,
        tip,
    };
    let entry = Entry {
        unit: "U-1".into(),
        change: "c1".into(),
    };
    if merge_fails {
        let failed = Failed {
            removed: entry,
            recheck: vec![],
            counter_delta: 1,
        };
        let rework = Signal::Rework { unit: "U-1".into() };
        return Ok(vec![Signal::Next, worked, Signal::MergeFailed(failed), rework]);
    }
    let merged = Signal::Merged {
        admitted: Admitted { merged: vec![entry] },
        codemap_built: true,
    };
    let full = Signal::FullRun {
        unit: "U-1".into(),
        green: true,
    };
    Ok(vec![Signal::Next, worked, merged, full])
}

#[test]
fn a_failed_write_leaves_only_whole_batches_and_launches_no_unqueued_session() -> R<()> {
    let mut text = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n".to_string();
    for (id, file, deps) in [("U-1", "a", ""), ("U-2", "b", "\"U-1\""), ("U-3", "c", "\"U-1\"")] {
        text += &format!(
            "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"{file}.rs\"]\nsize = 50\n\
             check = \"cargo test\"\nwhat = \"w\"\ndeps = [{deps}]\n"
        );
    }
    let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
    let inputs = GiveOutInputs {
        base_tip: Some("abc".into()),
        env_version_checked: true,
        known_requirements: vec!["R-1".into()],
    };
    let ctx = LoopContext {
        plan: &plan,
        project: "demo",
        inputs: &inputs,
        settings: &Settings::default(),
        running_subcenters: &[],
        now_ms: 0,
    };
    // Name, whether the merge fails, the index of the signal under test, and for a failure of each of its writes in
    // turn how many first events of the unharmed list remain: it ends on a batch boundary (the give-out of Next and
    // the line start have batches; Worked, Merged, MergeFailed and the usage stop of Rework are one batch each, so nothing of them remains).
    // In a full run a failed give-out stays its unit's own result, so Done and the earlier give-outs are committed.
    let cases: [(&str, bool, usize, &[usize]); 8] = [
        ("next", false, 0, &[0, 0, 0, 0, 0, 0, 6, 7, 7, 7]),
        ("failed", false, 0, &[0, 0, 0, 0, 0, 0, 6, 7, 7, 7]),
        ("refused", false, 0, &[0, 0, 0, 0, 0, 0, 6, 6]),
        ("worked", false, 1, &[0; 6]),
        ("merged", false, 2, &[0; 4]),
        ("mergefailed", true, 2, &[0; 3]),
        ("rework", true, 3, &[0; 3]),
        ("fullrun", false, 3, &[0, 1, 2, 3, 4, 4, 4, 7, 8, 8, 8]),
    ];
    for (name, merge_fails, at, kept) in cases {
        let writes = kept.len() as u64;
        let mut full: Vec<(String, Option<String>)> = Vec::new();
        // The first round fails nothing that the step writes and gives the full list of its events.
        for n in std::iter::once(writes).chain(0..writes) {
            let dir = TestDir::new("buildloop-faults", &format!("{name}-{n}"))?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let mut executor = Counting(0, name);
            let mut script = signals(merge_fails)?.into_iter();
            let reading = UsageReading { percent: 10 };
            for signal in script.by_ref().take(at) {
                step(&mut core, &ctx, &mut executor, reading, signal).map_err(|e| format!("{e:?}"))?;
            }
            let mut note = draft_in("kapel", "note", Role::Program, None, json!({}));
            note.seq = u64::MAX - n;
            core.append(note)?;
            let recorded = core.events_after(0).len();
            let launched = executor.0;
            let signal = script.next().ok_or("no signal")?;
            // The signal under test of `rework` comes with a reading at the stop threshold.
            let percent = if name == "rework" { 99 } else { reading.percent };
            let done = step(&mut core, &ctx, &mut executor, UsageReading { percent }, signal);
            let after = core.events_after(0).iter().skip(recorded);
            let written: Vec<_> = after
                .map(|r| (r.event().kind.clone(), r.event().unit.clone()))
                .collect();
            if n == writes {
                done.map_err(|e| format!("{e:?}"))?;
                assert_eq!(written.len() as u64, writes, "{name}");
                if name == "fullrun" {
                    // A line with `more` is in one batch with the next: Done and both give-outs, then each line start.
                    let stored = std::fs::read_to_string(dir.join("j.jsonl"))?;
                    let more = stored
                        .lines()
                        .rev()
                        .take(written.len())
                        .map(|l| l.contains("\"more\":true"));
                    let mut more: Vec<_> = more.collect();
                    more.reverse();
                    let line = [false, true, true, false];
                    assert_eq!(more, [&[true, true, false][..], &line, &line].concat());
                }
                if name == "rework" {
                    let kinds: Vec<_> = written.iter().map(|(kind, _)| kind.as_str()).collect();
                    assert_eq!(kinds, ["usage_stop", "waiting_notice", "rework_refused"]);
                }
                full = written;
                continue;
            }
            assert!(
                matches!(
                    done,
                    Err(LoopError::Core(CoreError::SeqExhausted)
                        | LoopError::Move(MoveRecordError::Core(CoreError::SeqExhausted)))
                ),
                "{name} {n}: {done:?}"
            );
            let at_n = usize::try_from(n)?;
            let mut expected = full[..kept[at_n]].to_vec();
            // A full run goes on to the line of U-3 after that of U-2 failed. The seqs freed by the rolled back batch
            // of U-2 let U-3 queue its run (a real write fault closes the journal instead).
            if name == "fullrun" && (n == 5 || n == 6) {
                expected.push(full[7].clone());
            }
            assert_eq!(written, expected, "{name} {n}");
            if ["worked", "merged", "mergefailed", "rework"].contains(&name) {
                // Read as a reopen reads it: `Core::open` refuses the journal whose note has the last seq.
                let reopened = read_all(&dir.join("j.jsonl"))?.events;
                assert_eq!(reopened, core.events_after(0), "{name} {n}");
                assert_eq!(reopened.len(), recorded, "{name} {n}");
            }
            // A session is launched right after its `run_queued` is written, and only then.
            let queued = written.iter().filter(|(kind, _)| kind == "run_queued").count();
            assert_eq!(executor.0 - launched, queued, "{name} {n}");
            if name == "fullrun" && n == 0 {
                let state = State::from_events(core.events_after(0));
                for unit in ["U-2", "U-3"] {
                    assert_eq!(state.status_in("demo", unit), Some(UnitStatus::InList), "{unit}");
                }
            }
        }
    }
    Ok(())
}
