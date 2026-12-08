//! End-to-end test of the build loop: two dependent units go from give-out to done with no center (R-091).

use kapel_core::core::Core;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::{ReviewerFacts, Verdict};
use kapel_gate::steps::{Gate, StepResult};
use kapel_journal::Recorded;
use kapel_merge::queue::{Admitted, Entry};
use kapel_metrics::MetricValue;
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{UsageReading, parse_plan};
use kapel_runs::run::RunId;
use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef};
use kapel_wire::buildloop::{Signal, StepOutcome, step};
use kapel_wire::giveout::GiveOutInputs;
use kapel_wire::linestart::{Executor, ExecutorStart};
use kapel_wire::pick::LoopContext;
use std::path::PathBuf;

type R = Result<(), Box<dyn std::error::Error>>;

const PLAN: &str = r#"
    wave = 1
    item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
    unit = [
        { id = "U-1", item = "P-1", title = "t", files = ["a.rs"], size = 50, check = "cargo test", what = "w" },
        { id = "U-2", item = "P-1", title = "t", files = ["b.rs"], size = 50, check = "cargo test", what = "w", deps = ["U-1"] },
    ]
"#;

/// A temp folder that is removed when dropped.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct StandIn;

impl Executor for StandIn {
    fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
        let session = SessionRecord {
            number: format!("S-{unit}"),
            device: "dev-a".into(),
            folder: "f".into(),
            role: Role::Executor,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: Some("S-0".into()),
            connection: None,
        };
        Ok(ExecutorStart {
            session,
            device: "dev-a".into(),
        })
    }
}

/// A green and accepted result of the unit's run.
fn worked(unit: &str) -> Result<Signal, Box<dyn std::error::Error>> {
    let tip = Fingerprint::of(unit, "1");
    let green = StepResult {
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
    Ok(Signal::Worked {
        unit: unit.into(),
        mark: GateMark::from_gate(&Gate { steps: vec![green] }, tip.clone()),
        verdict,
        tip,
    })
}

fn statuses(core: &Core) -> Vec<(String, Option<UnitStatus>)> {
    core.units().into_iter().map(|u| (u.id, u.status)).collect()
}

#[test]
fn two_dependent_units_go_from_give_out_to_done_without_the_center() -> R {
    let dir = Folder(std::env::temp_dir().join(format!("kapel-wire-loop-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0)?;
    let journal = dir.0.join("journal.jsonl");
    let mut core = Core::open(&journal)?;
    let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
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
    let mut send = |signal| {
        let reading = UsageReading { percent: 10 };
        step(&mut core, &ctx, &mut StandIn, reading, signal).map_err(|e| format!("{e:?}"))
    };
    let started = |unit: &str, run| StepOutcome::Started {
        unit: unit.into(),
        run: RunId(run),
    };
    // Every outcome of every step is compared in full, so a NeedsCenter cannot appear unnoticed.
    assert_eq!(send(Signal::Next)?, [started("U-1", 1)]);
    for unit in ["U-1", "U-2"] {
        let name = || unit.to_string();
        assert_eq!(send(worked(unit)?)?, [StepOutcome::Queued { unit: name() }]);
        let entry = Entry {
            unit: name(),
            change: format!("c-{unit}"),
        };
        let merged = Signal::Merged {
            admitted: Admitted { merged: vec![entry] },
            codemap_built: true,
        };
        assert_eq!(send(merged)?, [StepOutcome::Merged { unit: name() }]);
        let full = Signal::FullRun {
            unit: name(),
            green: true,
        };
        let mut want = vec![StepOutcome::Done { unit: name() }];
        if unit == "U-1" {
            want.push(started("U-2", 2));
        }
        assert_eq!(send(full)?, want);
    }
    let done = ["U-1", "U-2"].map(|u| (u.to_string(), Some(UnitStatus::Done)));
    assert_eq!(statuses(&core), done);

    let events = core.events_after(0);
    let times = kapel_metrics::run_times(events);
    assert_eq!(times.len(), 2);
    assert!(times.iter().all(|t| t.started_ms.is_some() && t.finished_ms.is_some()));
    let spans = kapel_metrics::run_spans(events);
    assert_eq!(spans.len(), 2);
    assert!(spans.iter().all(|s| s.device == "dev-a" && s.finished_ms.is_some()));
    let map = kapel_metrics::codemap_times(events, "demo");
    assert_eq!((map.built_ms.len(), map.merged_ms.len()), (2, 2));
    let now = events.last().map(Recorded::at_ms).ok_or("no event")?;
    let stale = kapel_metrics::code_map_staleness(&map.built_ms, &map.merged_ms, now);
    assert_eq!(stale, MetricValue::Number(0.0));
    assert_eq!(kapel_metrics::finished_runs(events), ["demo", "demo"]);

    drop(core);
    let core = Core::open(&journal)?;
    assert_eq!(statuses(&core), done);
    Ok(())
}
