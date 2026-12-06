//! The restart state of one feed: orphaned units are given out again (R-010, R-015, R-099).
//!
//! Held merges need nothing here: the held set lives in memory only, so a restarted feed tries a queued unit again.
//! A unit handed in before the restart is not orphaned: its commit goes back to the reviews and their gate.

use std::collections::HashMap;
use std::path::Path;

use kapel_core::core::Core;
use kapel_journal::{Recorded, State};
use kapel_model::UnitStatus;
use kapel_plan::{PlanFile, UsageReading};
use kapel_wire::buildloop::Signal;

use crate::recover::{handed_in, recover, to_give_out};
use crate::reviews::Reviews;
use crate::unitdirs::base_of;

/// What the feed remembers of its restart.
#[derive(Default)]
pub struct Resume {
    recovered: bool,
    /// The units and commits whose hand-in the recovery found, until the reviews take them.
    handed: Vec<(String, String)>,
    /// The usage percent of the latest reading.
    percent: Option<u32>,
    /// At the last Rework of each unit: the usage percent and the number of its latest `unit_orphaned` event.
    tried: HashMap<String, (Option<u32>, Option<u64>)>,
}

impl Resume {
    /// Takes the recovery as done.
    pub fn skip_recovery(&mut self) {
        self.recovered = true;
    }

    pub fn reading(&mut self, reading: Option<&UsageReading>) {
        self.percent = reading.map(|r| r.percent);
    }

    /// The resume signals of this turn: after a first successful recovery the Rework of every
    /// orphaned unit not tried yet at this usage percent since it was last orphaned (a refused Rework
    /// leaves the unit orphaned).
    pub fn signals(&mut self, core: &mut Core, project: &str, plan: &PlanFile) -> Vec<Signal> {
        let mut signals = Vec::new();
        if !self.recovered {
            if let Err(error) = recover(core, project, plan) {
                eprintln!("kapel: the restart recovery failed, it runs again: {error}");
                return signals;
            }
            self.recovered = true;
            let events = core.events_after(0);
            let state = State::from_events(events);
            let units = plan.units.iter().map(|u| u.id.clone());
            self.handed = units
                .filter(|unit| state.status_in(project, unit) == Some(UnitStatus::Running))
                .filter_map(|unit| handed_in(events, project, &unit).map(|commit| (unit, commit)))
                .collect();
        }
        for unit in to_give_out(core.events_after(0), project, plan) {
            let orphaned = (core.events_after(0).iter().rev().map(Recorded::event))
                .find(|e| e.kind == "unit_orphaned" && e.project == project && e.unit.as_deref() == Some(&unit))
                .map(|e| e.seq);
            let mark = (self.percent, orphaned);
            if self.tried.get(&unit) != Some(&mark) {
                self.tried.insert(unit.clone(), mark);
                signals.push(Signal::Rework { unit });
            }
        }
        signals
    }

    /// Gives the reviews each hand-in the recovery found, with the base of its unit folder under `units`.
    pub fn reopen(&mut self, units: &Path, reviews: &mut Reviews) {
        for (unit, commit) in self.handed.drain(..) {
            match base_of(units, &unit) {
                Some(base) => reviews.handed_in(&unit, &commit, &base),
                None => eprintln!("kapel: unit {unit} has no base, its hand-in is not gated"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reviews::ReviewCtx;
    use kapel_device::card::Os;
    use kapel_gate::steps::Gate;
    use kapel_journal::state::STATUS_KIND;
    use kapel_runs::local::GateRun;
    use kapel_runs::run::RunId;
    use kapel_wire::runevents::{record_run_queued, record_run_started};
    use serde_json::json;

    #[test]
    fn a_restart_gives_out_orphans_again() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-resume-{}.jsonl", std::process::id()));
        let units = ["U-1", "U-2", "U-3"]
            .map(|id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n"));
        let plan = kapel_plan::parse_plan(&format!("wave = 1\n{}", units.concat())).map_err(|e| format!("{e:?}"))?;
        let mut core = Core::open(&path)?;
        for (project, unit, status) in [
            ("p", "U-1", "running"),
            ("p", "U-2", "merged"),
            ("other", "U-3", "merged"),
        ] {
            for (kind, data) in [
                ("result_handed_in", json!({})),
                (STATUS_KIND, json!({"status": status})),
            ] {
                let mut event = crate::recover::program_event(project, kind, Some(unit));
                event.data = Some(data);
                core.record(event)?;
            }
        }
        let rework = |u: &str| Signal::Rework { unit: u.into() };
        let mut resume = Resume::default();
        resume.reading(Some(&UsageReading { percent: 10 }));
        assert_eq!(resume.signals(&mut core, "p", &plan), [rework("U-1")]);
        assert!(resume.signals(&mut core, "p", &plan).is_empty());
        resume.reading(Some(&UsageReading { percent: 20 }));
        assert_eq!(resume.signals(&mut core, "p", &plan), [rework("U-1")]);
        assert!(resume.signals(&mut core, "p", &plan).is_empty());
        // The unit loses its device again at the same percent.
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        core.record(crate::recover::program_event("p", "unit_orphaned", Some("U-1")))?;
        assert_eq!(resume.signals(&mut core, "p", &plan), [rework("U-1")]);
        assert!(resume.signals(&mut core, "p", &plan).is_empty());
        record_run_queued(&mut core, "p", RunId(2), "U-1")?;
        resume.reading(Some(&UsageReading { percent: 30 }));
        assert!(resume.signals(&mut core, "p", &plan).is_empty());
        drop(std::fs::remove_file(&path));
        Ok(())
    }

    #[test]
    fn a_handed_in_unit_goes_to_its_gate_and_gets_no_new_executor() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-resume-handed-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("U-1.base"), "b0")?;
        std::fs::write(dir.join("U-3.base"), "b0")?;
        let units = ["U-1", "U-2", "U-3"]
            .map(|id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n"));
        let plan = kapel_plan::parse_plan(&format!("wave = 1\n{}", units.concat())).map_err(|e| format!("{e:?}"))?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (run, unit) in [(1, "U-1"), (2, "U-2"), (3, "U-3")] {
            let mut status = crate::recover::program_event("p", STATUS_KIND, Some(unit));
            status.data = Some(json!({"status": "running"}));
            core.record(status)?;
            record_run_queued(&mut core, "p", RunId(run), unit)?;
            record_run_started(&mut core, "p", RunId(run), unit, "d")?;
        }
        let mut handed = crate::recover::program_event("p", "result_handed_in", Some("U-1"));
        handed.data = Some(json!({"unit": "U-1", "commit": "c1"}));
        core.record(handed)?;
        // U-3 is handed in too, then withdrawn during its review.
        let mut handed = crate::recover::program_event("p", "result_handed_in", Some("U-3"));
        handed.data = Some(json!({"unit": "U-3", "commit": "c3"}));
        core.record(handed)?;
        let mut dropped = crate::recover::program_event("p", STATUS_KIND, Some("U-3"));
        dropped.data = Some(json!({"status": "dropped"}));
        core.record(dropped)?;
        let (mut resume, mut reviews) = (Resume::default(), Reviews::default());
        let signals = resume.signals(&mut core, "p", &plan);
        assert_eq!(signals, [Signal::Rework { unit: "U-2".into() }]);
        resume.reopen(&dir, &mut reviews);
        let waits = (core.events_after(0).iter().map(Recorded::event))
            .filter(|e| e.kind == "review_waits_batch")
            .map(|e| e.unit.as_deref());
        assert_eq!(waits.collect::<Vec<_>>(), [Some("U-1")]);
        let ctx = ReviewCtx {
            repo: &dir,
            project: "p",
            env_version: "1",
            system: Os::Linux,
        };
        let mut spawned = Vec::new();
        reviews.advance(&mut core, &ctx, &mut |_, unit, commit, _| {
            spawned.push(format!("{unit} {commit}"));
            std::thread::spawn(|| GateRun {
                gate: Gate { steps: Vec::new() },
                prepare_output: None,
                crashed: Vec::new(),
                limiter_busy: false,
                unstarted: Vec::new(),
                missing_tools: Vec::new(),
            })
        });
        assert_eq!(spawned, ["U-1 c1"]);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
