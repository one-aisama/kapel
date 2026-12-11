//! The restart state of one feed: orphaned units are given out again (R-010, R-015, R-099).
//!
//! Held merges need nothing here: the held set lives in memory only, so a restarted feed tries a queued unit again.
//! A unit handed in before the restart is not orphaned: its commit goes back to the reviews and their gate.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use kapel_core::core::Core;
use kapel_journal::State;
use kapel_model::UnitStatus;
use kapel_plan::{PlanFile, UsageReading};
use kapel_wire::buildloop::Signal;

use crate::quiet::Quiet;
use crate::recover::{give_out, handed_in, recover};
use crate::reviewanswers::{self, Answer};
use crate::reviews::Reviews;
use crate::unitdirs::base_of;

/// The unit, its commit and the first and second answers journaled about it.
type HandIn = (String, String, (Option<Answer>, Option<Answer>));

/// What the feed remembers of its restart.
#[derive(Default)]
pub struct Resume {
    pub(crate) recovered: bool,
    /// The hand-ins the recovery found, until the reviews take them.
    handed: Vec<HandIn>,
    /// The usage percent of the latest reading.
    percent: Option<u32>,
    /// At the last Rework of each unit: the usage percent and the number of its latest `unit_orphaned` event.
    tried: HashMap<String, (Option<u32>, Option<u64>)>,
    /// The journal the last full pass saw: only a moved journal or usage percent can give a new signal.
    quiet: Quiet,
}

impl Resume {
    /// Takes the recovery as done.
    pub fn skip_recovery(&mut self) {
        self.recovered = true;
    }

    pub fn reading(&mut self, reading: Option<&UsageReading>) {
        let percent = reading.map(|r| r.percent);
        if percent != self.percent {
            self.quiet.reset();
        }
        self.percent = percent;
    }

    /// The resume signals of this turn: after a first successful recovery the Rework of every
    /// orphaned unit not tried yet at this usage percent since it was last orphaned (a refused Rework
    /// leaves the unit orphaned).
    pub fn signals(&mut self, core: &mut Core, project: &str, plan: &PlanFile) -> Vec<Signal> {
        let mut signals = Vec::new();
        if self.recovered && !self.quiet.due(core, plan.units.len() as u64, Duration::from_secs(10)) {
            return signals;
        }
        if !self.recovered {
            if let Err(error) = recover(core, project, plan) {
                eprintln!("kapel: the restart recovery failed, it runs again: {error}");
                return signals;
            }
            // Once per start, before any install of this core can exist.
            crate::toolrun::end_lost_installs(core, project);
            self.recovered = true;
            let events = core.events_after(0);
            let state = State::from_events(events);
            let units = plan.units.iter().map(|u| u.id.clone());
            self.handed = units
                .filter(|unit| state.status_in(project, unit) == Some(UnitStatus::Running))
                .filter_map(|unit| {
                    let commit = handed_in(events, project, &unit)?;
                    let answers = reviewanswers::read(events, project, &unit, &commit);
                    Some((unit, commit, answers))
                })
                .collect();
        }
        for (unit, orphaned) in give_out(core.events_of(project), project, plan) {
            let mark = (self.percent, orphaned);
            if self.tried.get(&unit) != Some(&mark) {
                self.tried.insert(unit.clone(), mark);
                signals.push(Signal::Rework { unit });
            }
        }
        self.quiet.done(core, plan.units.len() as u64);
        signals
    }

    /// Gives the reviews each hand-in the recovery found, with the base of its unit folder under `units`.
    pub fn reopen(&mut self, units: &Path, reviews: &mut Reviews) {
        for (unit, commit, answers) in self.handed.drain(..) {
            match base_of(units, &unit) {
                Some(base) => {
                    reviews.handed_in(&unit, &commit, &base);
                    reviews.restore(&unit, answers);
                }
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
    use kapel_journal::Recorded;
    use kapel_journal::state::STATUS_KIND;
    use kapel_runs::local::GateRun;
    use kapel_runs::run::RunId;
    use kapel_wire::runevents::{record_run_queued, record_run_started};
    use serde_json::json;

    #[test]
    fn only_the_first_signals_end_the_installs_a_stop_lost() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-resume-lost-{}.jsonl", std::process::id()));
        drop(std::fs::remove_file(&path));
        let plan = kapel_plan::parse_plan("wave = 1\n").map_err(|e| format!("{e:?}"))?;
        let mut core = Core::open(&path)?;
        let start = |core: &mut Core, tool: &str| -> Result<(), Box<dyn std::error::Error>> {
            let mut event = crate::recover::program_event("p", "tool_install_started", None);
            event.data = Some(json!({"tool": tool}));
            core.record(event)?;
            Ok(())
        };
        let ends = |core: &Core| {
            core.events_after(0)
                .iter()
                .filter(|r| r.event().kind == "tool_install_ended")
                .count()
        };
        start(&mut core, "zip")?;
        let mut resume = Resume::default();
        resume.signals(&mut core, "p", &plan);
        assert_eq!(ends(&core), 1);
        start(&mut core, "tar")?;
        for _ in 0..3 {
            resume.signals(&mut core, "p", &plan);
        }
        assert_eq!(ends(&core), 1, "a live install is not ended");
        drop(std::fs::remove_file(&path));
        Ok(())
    }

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

    #[test]
    fn a_finished_review_is_applied_after_a_restart() -> Result<(), Box<dyn std::error::Error>> {
        let unit = "[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let plan = kapel_plan::parse_plan(&format!("wave = 1\n{unit}")).map_err(|e| format!("{e:?}"))?;
        for answered in [true, false] {
            let dir = std::env::temp_dir().join(format!("kapel-resume-answered-{}-{answered}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("U-1.base"), "b0")?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let mut status = crate::recover::program_event("p", STATUS_KIND, Some("U-1"));
            status.data = Some(json!({"status": "running"}));
            core.record(status)?;
            record_run_queued(&mut core, "p", RunId(1), "U-1")?;
            record_run_started(&mut core, "p", RunId(1), "U-1", "d")?;
            let mut handed = crate::recover::program_event("p", "result_handed_in", Some("U-1"));
            handed.data = Some(json!({"unit": "U-1", "commit": "c1"}));
            core.record(handed)?;
            if answered {
                reviewanswers::record(&mut core, "p", "U-1", "c1", "2", false, true, "fine");
            }
            let (mut resume, mut reviews) = (Resume::default(), Reviews::default());
            assert!(resume.signals(&mut core, "p", &plan).is_empty());
            resume.reopen(&dir, &mut reviews);
            let waits = (core.events_after(0).iter().map(Recorded::event)).any(|e| e.kind == "review_waits_batch");
            assert_eq!((waits, reviews.waits_for_review("U-1")), (!answered, !answered));
            drop(std::fs::remove_dir_all(&dir));
        }
        Ok(())
    }

    #[test]
    fn a_quiet_journal_makes_no_pass_and_two_projects_give_the_same_signals() -> Result<(), Box<dyn std::error::Error>>
    {
        let path = std::env::temp_dir().join(format!("kapel-resume-quiet-{}.jsonl", std::process::id()));
        let unit = "[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let plan = kapel_plan::parse_plan(&format!("wave = 1\n{unit}")).map_err(|e| format!("{e:?}"))?;
        let mut core = Core::open(&path)?;
        for project in ["p", "other"] {
            let mut status = crate::recover::program_event(project, STATUS_KIND, Some("U-1"));
            status.data = Some(json!({"status": "running"}));
            core.record(status)?;
            core.record(crate::recover::program_event(project, "unit_orphaned", Some("U-1")))?;
        }
        let rework = Signal::Rework { unit: "U-1".into() };
        let whole = crate::recover::to_give_out(core.events_after(0), "p", &plan);
        assert_eq!(give_out(core.events_of("p"), "p", &plan).len(), whole.len());
        let mut resume = Resume::default();
        resume.skip_recovery();
        assert_eq!(resume.signals(&mut core, "p", &plan), std::slice::from_ref(&rework));
        // A pass would give the unit out again once its mark is forgotten, but a quiet journal makes none.
        resume.tried.clear();
        assert!(resume.signals(&mut core, "p", &plan).is_empty());
        core.record(crate::recover::program_event("other", "note", None))?;
        assert_eq!(resume.signals(&mut core, "p", &plan), [rework]);
        drop(std::fs::remove_file(&path));
        Ok(())
    }
}
