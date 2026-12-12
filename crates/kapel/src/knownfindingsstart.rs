//! One baseline run of the gate checks on the main tip, recorded as known red (R-112).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kapel_core::core::Core;
use kapel_gate::knownfindings::KnownFindings;
use kapel_journal::Recorded;
use kapel_project::card::ProjectKind;
use kapel_project::projectfolders::project_folders;
use kapel_project::projectsystem::current_system;
use kapel_project::registry::registry;
use kapel_project::systemuse::{given_out_event, system_of_unit};
use kapel_runs::local::Limiter;
use kapel_wire::knownredlog::{baseline_recorded, record_baseline_findings};
use kapel_wire::projectflag::project_flag;
use kapel_wire::systemchecks::system_checks_when;

use crate::projectfiles::load_project;
use crate::skeletonrun::failed_checks;
use crate::unitdirs::main_tip;

/// The unit name under which the checks of the project's system are told.
const UNIT: &str = "known-findings";

/// How long after a failed run the project is run again.
const RETRY: Duration = Duration::from_secs(60);

/// The time limit of each check of a baseline run, in seconds.
const SECS: u64 = 600;

/// The ended run of the checks, not yet recorded.
struct Baseline {
    commit: String,
    checks: Vec<String>,
    known: KnownFindings,
}

/// The baseline runs of a running core, each on its own thread.
#[derive(Default)]
pub(crate) struct Reader {
    /// The projects whose run is running or is already recorded: none of them is run again.
    seen: HashSet<String>,
    /// When each project whose run failed may be run again.
    retry_at: HashMap<String, Instant>,
    running: Vec<(String, JoinHandle<Result<Baseline, String>>)>,
}

impl Reader {
    pub(crate) fn waits(&self) -> bool {
        !self.running.is_empty() || !self.retry_at.is_empty()
    }

    /// Records the runs that have ended and starts one for each existing project on a local folder that has
    /// no baseline yet; never waits for a run.
    pub(crate) fn tick(&mut self, core: &mut Core) {
        self.tick_at(core, Instant::now());
    }

    fn tick_at(&mut self, core: &mut Core, now: Instant) {
        self.record_ended(core, now);
        for registration in registry(core.events_after(0)) {
            let name = registration.card.name;
            let waiting = self.retry_at.get(&name).is_some_and(|at| now < *at);
            if registration.card.kind != ProjectKind::Existing || self.seen.contains(&name) || waiting {
                continue;
            }
            let events = core.events_after(0);
            if baseline_recorded(events, &name) {
                self.seen.insert(name);
                continue;
            }
            let primary = project_folders(&name, events).map(|folders| folders.primary);
            let Some(primary) = primary.filter(|primary| primary.device == "local") else {
                continue;
            };
            self.seen.insert(name.clone());
            let given = given_out_event(&name, UNIT, events);
            if let Some(given) = given.filter(|_| needs_give_out(events, &name))
                && let Err(error) = core.record(given)
            {
                eprintln!("kapel serve: no known findings of {name}: {error:?}");
            }
            let (folder, events, project) = (primary.folder, core.events_after(0).to_vec(), name.clone());
            let thread = std::thread::spawn(move || run(Path::new(&folder), &project, &events, SECS));
            self.running.push((name, thread));
        }
    }

    fn record_ended(&mut self, core: &mut Core, now: Instant) {
        let all = std::mem::take(&mut self.running).into_iter();
        let (ended, still): (Vec<_>, Vec<_>) = all.partition(|(_, thread)| thread.is_finished());
        self.running = still;
        for (name, thread) in ended {
            let result = thread.join().map_err(|_| "the baseline run panicked".to_owned());
            if let Err(error) = result.and_then(|baseline| record(core, &name, baseline?)) {
                eprintln!("kapel serve: no known findings of {name}: {error}");
                self.seen.remove(&name);
                self.retry_at.insert(name, now + RETRY);
            }
        }
    }
}

/// Whether the current system of `name` is not yet the one the baseline unit was given out under.
fn needs_give_out(events: &[Recorded], name: &str) -> bool {
    system_of_unit(name, UNIT, events) != current_system(name, events)
}

/// Runs the gate checks of the system of `name` on the tip of main in `folder`.
fn run(folder: &Path, name: &str, events: &[Recorded], secs: u64) -> Result<Baseline, String> {
    let files = load_project(folder)?;
    let branch = &files.file.main_branch;
    let commit = main_tip(&files.repo, branch).ok_or_else(|| format!("no tip of branch {branch}"))?;
    let flag = |key: &str| project_flag(&files.repo, &commit, key);
    let checks = system_checks_when(name, UNIT, events, &flag).map_err(|e| e.to_string())?;
    let (mut missing, mut notes) = (Vec::new(), Vec::new());
    let limiter = Limiter::default();
    let (failed, red) = failed_checks(&files, &limiter, &commit, secs, &checks, &mut missing, &mut notes);
    let outputs: Vec<_> = red
        .iter()
        .filter_map(|r| Some((r.check.as_deref()?, r.output.as_str())))
        .collect();
    // A failed check without a red output has no result.
    let ran = checks.iter().map(|check| check.id.clone());
    let ran: Vec<String> = ran
        .filter(|id| !failed.contains(id) || outputs.iter().any(|(check, _)| check == id))
        .collect();
    if ran.is_empty() {
        return Err("no check ran to an outcome".to_owned());
    }
    let known = KnownFindings::from_outputs(outputs);
    Ok(Baseline {
        commit,
        checks: ran,
        known,
    })
}

/// Records the baseline of `run` for the project `name`.
fn record(core: &mut Core, name: &str, run: Baseline) -> Result<(), String> {
    record_baseline_findings(core, name, &run.commit, &run.checks, &run.known).map_err(|e| format!("{e:?}"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_register::register_in;
    use crate::wire_skeleton::tests::commit_skeleton;
    use crate::wire_steps::tests::Dir;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::ProjectKind;
    use kapel_project::projectfolders::project_folders;
    use kapel_system::record::Author;
    use kapel_wire::knownredlog::known_findings;
    use kapel_wire::projectlife::switch_project_system;
    use kapel_wire::systemword::systems_from_journal;
    use kapel_wire::systemword::{Asked, create_system};

    #[test]
    fn a_second_tick_starts_nothing_after_the_baseline_is_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("known-reader")?;
        commit_skeleton(&dir.0, ["true", "true", "true"])?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        register_in(&mut core, &dir.0, ProjectKind::Existing)?;
        let mut reader = Reader::default();
        let now = Instant::now();
        reader.tick_at(&mut core, now);
        assert_eq!(reader.running.len(), 1);
        let deadline = Instant::now() + Duration::from_secs(120);
        while !reader.running.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            reader.tick_at(&mut core, now);
        }
        assert!(baseline_recorded(core.events_after(0), "demo"));
        reader.tick_at(&mut core, now + RETRY);
        assert!(reader.running.is_empty());
        Ok(())
    }

    #[test]
    fn the_findings_of_a_red_check_are_recorded_once_as_the_baseline() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("known-findings")?;
        commit_skeleton(&dir.0, ["true", "true", "true"])?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        register_in(&mut core, &dir.0, ProjectKind::Existing)?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let mut system = store
            .get(kapel_system::shipped::DEFAULT_SYSTEM)
            .ok_or("no system")?
            .system()
            .clone();
        system.name = "stand-in".into();
        system.package.elements = vec![Element {
            id: "stand-in-check".into(),
            kind: ElementKind::Check,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "#kapel step: gate\necho 'finding: a.py:3 | B404 text'\nexit 1".into(),
        }];
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        switch_project_system(&mut core, "demo", who(Role::Owner), "stand-in").map_err(|e| format!("{e:?}"))?;
        let given = given_out_event("demo", UNIT, core.events_after(0)).ok_or("no event")?;
        core.record(given).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0).to_vec();
        let primary = project_folders("demo", &events).ok_or("no folders")?.primary;
        let run = run(Path::new(&primary.folder), "demo", &events, 60)?;
        record(&mut core, "demo", run)?;
        let entries = known_findings(core.events_after(0), "demo").entries();
        let [entry] = entries.as_slice() else {
            return Err(format!("not one entry: {entries:?}").into());
        };
        assert_eq!(
            (entry.check.as_str(), entry.path.as_str(), entry.rule.as_str()),
            ("stand-in-check", "a.py", "B404")
        );
        Ok(())
    }
}
