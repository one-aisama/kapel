//! Tests: a journal write that fails part way through a build loop step starts nothing further (R-091, R-099).

use crate::base::draft;
use crate::buildloop::tests::StandIn;
use crate::buildloop::{LoopError, Signal, step};
use crate::giveout::GiveOutInputs;
use crate::linestart::{Executor, ExecutorStart};
use crate::pick::LoopContext;
use crate::status::MoveRecordError;
use crate::testdir::TestDir;
use kapel_core::core::{Core, CoreError};
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::{ReviewerFacts, Verdict};
use kapel_gate::steps::{Gate, StepResult};
use kapel_journal::State;
use kapel_merge::queue::{Admitted, Entry, Failed};
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{UsageReading, parse_plan};
use serde_json::json;

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Counts the executor sessions it launches.
struct Counting(usize);

impl Executor for Counting {
    fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
        self.0 += 1;
        StandIn(None).start(unit)
    }
}

/// Next, Worked, Merged and FullRun of U-1; with `merge_fails` the third signal is MergeFailed.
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
        return Ok(vec![Signal::Next, worked, Signal::MergeFailed(failed)]);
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
fn a_failed_write_launches_no_further_session_and_appends_nothing_more() -> R<()> {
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
    };
    // Name, whether the merge fails, the index of the signal under test, and the events it writes unharmed.
    for (name, merge_fails, at, writes) in [
        ("next", false, 0, 8),
        ("worked", false, 1, 6),
        ("merged", false, 2, 4),
        ("mergefailed", true, 2, 2),
        ("fullrun", false, 3, 11),
    ] {
        let mut full: Vec<String> = Vec::new();
        // The first round fails nothing that the step writes and gives the full list of its events.
        for n in std::iter::once(writes).chain(0..writes) {
            let dir = TestDir::new("buildloop-faults", &format!("{name}-{n}"))?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let mut executor = Counting(0);
            let mut script = signals(merge_fails)?.into_iter();
            let reading = UsageReading { percent: 10 };
            for signal in script.by_ref().take(at) {
                step(&mut core, &ctx, &mut executor, reading, signal).map_err(|e| format!("{e:?}"))?;
            }
            let mut note = draft("note", Role::Program, None, json!({}));
            note.seq = u64::MAX - n;
            core.append(note)?;
            let recorded = core.events_after(0).len();
            let launched = executor.0;
            let signal = script.next().ok_or("no signal")?;
            let done = step(&mut core, &ctx, &mut executor, reading, signal);
            let after = core.events_after(0).iter().skip(recorded);
            let written: Vec<String> = after.map(|r| r.event().kind.clone()).collect();
            if n == writes {
                done.map_err(|e| format!("{e:?}"))?;
                assert_eq!(written.len() as u64, writes, "{name}");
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
            assert_eq!(Some(written.as_slice()), full.get(..written.len()), "{name} {n}");
            assert_eq!(written.len() as u64, n, "{name} {n}");
            // A session is launched right after its `run_queued` is written, and only then.
            let queued = written.iter().filter(|k| *k == "run_queued").count();
            assert_eq!(executor.0 - launched, queued, "{name} {n}");
            if name == "fullrun" && n == 0 {
                let state = State::from_events(core.events_after(0));
                for unit in ["U-2", "U-3"] {
                    assert_eq!(state.status(unit), Some(UnitStatus::InList), "{unit}");
                }
            }
        }
    }
    Ok(())
}
