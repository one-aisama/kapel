//! Build loop driver: one scheduled turn answers the pending signals and asks for the next unit (R-010, R-091).

use kapel_core::core::Core;
use kapel_metrics::settings::Settings;
use kapel_plan::{PlanFile, UsageReading};
use kapel_wire::buildloop::{LoopError, Signal, StepOutcome, step};
use kapel_wire::giveout::GiveOutInputs;
use kapel_wire::linestart::Executor;
use kapel_wire::pick::LoopContext;

/// What a turn reads from outside.
pub trait Feed: Send {
    /// The usage meter now; `None` when it cannot be read.
    fn reading(&mut self) -> Option<UsageReading>;
    /// What happened since the last turn, e.g. a finished worker.
    fn signals(&mut self, core: &Core) -> Vec<Signal>;
}

/// Drives the build loop of one project, one scheduled turn at a time.
pub struct Driver {
    plan: PlanFile,
    project: String,
    inputs: GiveOutInputs,
    settings: Settings,
    running_subcenters: Vec<String>,
    executor: Box<dyn Executor + Send>,
    feed: Box<dyn Feed>,
}

impl Driver {
    pub fn new(
        plan: PlanFile,
        project: String,
        inputs: GiveOutInputs,
        settings: Settings,
        running_subcenters: Vec<String>,
        executor: Box<dyn Executor + Send>,
        feed: Box<dyn Feed>,
    ) -> Self {
        Self {
            plan,
            project,
            inputs,
            settings,
            running_subcenters,
            executor,
            feed,
        }
    }

    /// Answers each signal of the feed in order, then asks for the next unit; without a usage reading does nothing.
    pub fn turn(&mut self, core: &mut Core) -> Vec<Result<Vec<StepOutcome>, LoopError>> {
        let Some(reading) = self.feed.reading() else {
            return Vec::new();
        };
        let ctx = LoopContext {
            plan: &self.plan,
            project: &self.project,
            inputs: &self.inputs,
            settings: &self.settings,
            running_subcenters: &self.running_subcenters,
        };
        let executor = self.executor.as_mut();
        let signals = self.feed.signals(core).into_iter().chain([Signal::Next]);
        signals.map(|s| step(core, &ctx, executor, reading, s)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_wire::linestart::ExecutorStart;
    use std::collections::VecDeque;

    const PLAN: &str = r#"
        wave = 1
        item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
        [[unit]]
        id = "U-1"
        item = "P-1"
        title = "t"
        files = ["a.rs"]
        size = 50
        check = "cargo test"
        what = "w"
    "#;

    const SESSION: &str = r#"{"number": "S-1", "device": "dev-a", "folder": "f", "role": "executor",
        "model": "m1", "effort": "low", "permissions": "default",
        "system": {"name": "sys", "package_version": "1.2"}, "variant": "executor", "resumes": null}"#;

    struct StandIn;

    impl Executor for StandIn {
        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            Ok(ExecutorStart {
                session: serde_json::from_str(SESSION).map_err(|e| e.to_string())?,
                device: "dev-a".into(),
            })
        }
    }

    /// One scripted reading per turn; the signals are handed out when first taken.
    struct Script(VecDeque<Option<u32>>, Vec<Signal>);

    impl Feed for Script {
        fn reading(&mut self) -> Option<UsageReading> {
            self.0.pop_front().flatten().map(|percent| UsageReading { percent })
        }

        fn signals(&mut self, _core: &Core) -> Vec<Signal> {
            std::mem::take(&mut self.1)
        }
    }

    #[test]
    fn signals_wait_for_a_reading_and_a_failing_one_does_not_stop_next() {
        let dir = std::env::temp_dir().join(format!("kapel-drive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let readings = [None, Some(10), Some(10)];
        let failing = Signal::Rework { unit: "U-9".into() };
        let mut driver = Driver::new(
            kapel_plan::parse_plan(PLAN).unwrap(),
            "demo".into(),
            inputs,
            Settings::default(),
            Vec::new(),
            Box::new(StandIn),
            Box::new(Script(readings.into(), vec![failing])),
        );
        let mut turn = || {
            let before = core.events_after(0).len();
            let results = format!("{:?}", driver.turn(&mut core));
            (results, core.events_after(0).len() - before)
        };
        assert_eq!(turn(), ("[]".to_string(), 0));
        let started = turn().0;
        assert!(started.starts_with(r#"[Err(NotRunning("U-9")), Ok([Started { unit: "U-1""#));
        assert_eq!(turn(), ("[Ok([Idle])]".to_string(), 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
