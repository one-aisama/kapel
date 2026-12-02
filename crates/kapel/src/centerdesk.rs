//! The center desk: one center session at a time answers the units that wait for it (R-014, R-091, R-039).

use crate::centerlaunch::{CenterParts, launch_center};
use kapel_core::core::Core;
use kapel_core::failures::core_started;
use kapel_journal::Event;
use kapel_plan::{PlanFile, UsageReading};
use kapel_wire::buildloop::Signal;
use kapel_wire::centerapply::give_up;
use kapel_wire::centercase::{Case, open_cases};
use kapel_wire::centerreply::{Reply, handle_answer};
use kapel_wire::session::record_created;
use serde_json::json;

/// Starts a center session for a waiting unit and takes its answer; never more than one at a time.
pub struct CenterDesk {
    parts: CenterParts,
    stop_percent: u32,
    /// The one open call: the session number, its case and whether it was nudged once.
    open: Option<(String, Case, bool)>,
}

impl CenterDesk {
    pub fn new(parts: CenterParts, stop_percent: u32) -> Self {
        Self {
            parts,
            stop_percent,
            open: None,
        }
    }

    /// Replaces the plan the desk reads its cases from.
    pub fn replan(&mut self, plan: &PlanFile) {
        self.parts.plan = plan.clone();
    }

    /// Calls the center for the first open case, unless it is busy, absent or the usage is too high.
    pub fn advance(&mut self, core: &mut Core, reading: UsageReading) {
        let project = self.parts.project.name.clone();
        if self.parts.project.roles.center.is_none() || self.open.is_some() || reading.percent >= self.stop_percent {
            return;
        }
        let events = core.events_after(0).to_vec();
        let Some(case) = open_cases(&events, &project, &self.parts.plan).into_iter().next() else {
            return;
        };
        let started = launch_center(&self.parts, &events, &case).and_then(|record| {
            record_created(core, &record, &project).map_err(|e| e.to_string())?;
            Ok(record.number)
        });
        let number = match started {
            Ok(number) => number,
            Err(reason) => {
                self.record_give_up(core, "", &case, &reason);
                return;
            }
        };
        let called = Event {
            kind: "center_called".into(),
            project,
            unit: Some(case.unit.clone()),
            cause: Some(case.seq),
            data: Some(json!({"case": case.kind.name(), "session": number})),
            ..core_started(false)
        };
        if let Err(e) = core.record(called) {
            eprintln!("kapel: cannot record the call of the center: {e}");
        }
        self.open = Some((number, case, false));
    }

    /// Takes the end of a center turn: applies the answer, nudges once or closes the call.
    pub fn turn_ended(&mut self, core: &mut Core, number: &str, is_error: bool, text: &str) -> Vec<Signal> {
        let Some(call) = self.open.as_mut().filter(|call| call.0 == number) else {
            return Vec::new();
        };
        let project = &self.parts.project.name;
        let plan = &self.parts.plan;
        let reply = handle_answer(core, project, plan, number, &call.1, call.2, is_error, text);
        if let Reply::Retry(message) = reply {
            self.parts.host.send(number, &message);
            call.2 = true;
            return Vec::new();
        }
        self.parts.host.close(number);
        self.open = None;
        match reply {
            Reply::Done(signals) => signals,
            _ => Vec::new(),
        }
    }

    /// The open call's session ended without an answer: the case is given up.
    pub fn dropped(&mut self, core: &mut Core, number: &str, why: Option<String>) {
        let open = self.open.take_if(|call| call.0 == number);
        if let Some(call) = open {
            self.record_give_up(core, number, &call.1, &why.unwrap_or("the center session ended".into()));
        }
    }

    fn record_give_up(&self, core: &mut Core, number: &str, case: &Case, reason: &str) {
        if let Err(e) = give_up(core, &self.parts.project.name, number, case, reason) {
            eprintln!("kapel: cannot record the give-up of {}: {e}", case.unit);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Host;
    use kapel_model::Role;
    use kapel_model::UnitStatus::{InList, Running, Stuck};
    use kapel_plan::MoveProof;
    use kapel_wire::status::record_move_in;
    use std::sync::Arc;

    const PROJECT: &str = "name='demo'\nplan='p'\nrequirements='r'\nmain_branch='main'\nunits_folder='units'\n\
        required_systems=['linux']\nenv_version='3'\nroles.executor={model='a',effort='low'}\n\
        roles.reviewer={model='b',effort='low'}\nroles.center={model='c',effort='low'}\n";
    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    fn called(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    fn stuck_unit(tag: &str) -> Result<(std::path::PathBuf, Core, CenterParts), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-centerdesk-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("units/U-1"))?;
        let claude = dir.join("claude");
        let write = r#"printf '#!/bin/sh\ncat > /dev/null\n' > "$1" && chmod +x "$1""#;
        assert!(
            std::process::Command::new("sh")
                .args(["-c", write, "sh"])
                .arg(&claude)
                .status()?
                .success()
        );
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [InList, Running, Stuck] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let parts = CenterParts {
            repo: dir.join("repo"),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        Ok((dir, core, parts))
    }

    #[test]
    fn one_center_session_runs_and_its_decision_frees_the_desk() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core, parts) = stuck_unit("desk")?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 80 });
        assert_eq!(called(&core, "center_called"), 0);
        desk.advance(&mut core, UsageReading { percent: 10 });
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(called(&core, "center_called"), 1);
        let number = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no call")?;
        assert!(desk.turn_ended(&mut core, "other", false, "x").is_empty() && desk.open.is_some());
        desk.turn_ended(&mut core, &number, false, "DECISION: rework\n{\"note\":\"try again\"}");
        assert_eq!((called(&core, "center_decision"), desk.open.is_none()), (1, true));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_feed_with_a_desk_calls_the_center_for_a_stuck_unit_on_its_second_look()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::drive::Feed;
        use crate::feed::{FeedParts, LocalFeed};
        let (dir, mut core, parts) = stuck_unit("feed")?;
        let feed_parts = FeedParts {
            repo: parts.repo.clone(),
            units: parts.units.clone(),
            project: parts.project.clone(),
            plan: parts.plan.clone(),
            host: parts.host.clone(),
            limiter: toml::from_str("")?,
            assumed: Some(10),
        };
        let mut feed = LocalFeed::new(feed_parts).with_center(CenterDesk::new(parts, 80));
        for _ in 0..2 {
            feed.reading(&mut core);
            feed.signals(&mut core);
            assert_eq!(called(&core, "center_called"), 1);
        }
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
