//! The restart state of one feed: orphaned units are given out again (R-010, R-015, R-099).
//!
//! Held merges need nothing here: the held set lives in memory only, so a restarted feed tries a queued unit again.
//! A review in progress needs nothing either: the orphaned unit is given out again and its new executor hands in.

use std::collections::HashMap;

use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_plan::{PlanFile, UsageReading};
use kapel_wire::buildloop::Signal;

use crate::recover::{recover, to_give_out};

/// What the feed remembers of its restart.
#[derive(Default)]
pub struct Resume {
    recovered: bool,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_journal::state::STATUS_KIND;
    use kapel_runs::run::RunId;
    use kapel_wire::runevents::record_run_queued;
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
}
