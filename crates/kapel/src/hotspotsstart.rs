//! The hot spots of a registered existing project, read from its history and recorded (R-111).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kapel_code::hotspots::{from_log_of, read_log};
use kapel_code::signsdata::{builtin_rust, parse_signs};
use kapel_core::core::Core;
use kapel_env::class::ElementKind;
use kapel_journal::event::{HOT_SPOTS_FOUND, HotSpotsFound, Spot};
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::projectfolders::project_folders;
use kapel_project::projectsystem::current_system;
use kapel_project::registry::registry;
use kapel_wire::systemword::systems_from_journal;

/// How many files are kept.
const TOP: usize = 20;

/// How long after a failed read the project is read again.
const RETRY: Duration = Duration::from_secs(60);

/// The history of a project and its commit, not yet recorded.
struct History {
    log: String,
    commit: String,
}

/// The history reads of a running core, each on its own thread.
#[derive(Default)]
pub(crate) struct Reader {
    /// The projects whose read is running, succeeded or is already recorded: none of them is read again.
    seen: HashSet<String>,
    /// When each project whose read failed may be read again.
    retry_at: HashMap<String, Instant>,
    running: Vec<(String, JoinHandle<Result<History, String>>)>,
}

impl Reader {
    /// Records the reads that have ended and starts one for each existing project on this device that has no hot
    /// spots yet; never waits for a read.
    pub(crate) fn tick(&mut self, core: &mut Core) {
        self.tick_at(core, Instant::now());
    }

    fn tick_at(&mut self, core: &mut Core, now: Instant) {
        self.record_ended(core, now);
        for registration in registry(core.events_after(0)) {
            let card = registration.card;
            let waiting = self.retry_at.get(&card.name).is_some_and(|at| now < *at);
            if card.kind != ProjectKind::Existing || self.seen.contains(&card.name) || waiting {
                continue;
            }
            let events = core.events_after(0);
            let mut all = events.iter().map(Recorded::event);
            if all.any(|e| e.kind == HOT_SPOTS_FOUND && e.project == card.name) {
                self.seen.insert(card.name);
                continue;
            }
            let primary = project_folders(&card.name, events).map(|folders| folders.primary);
            let Some(primary) = primary.filter(|primary| primary.device == "local") else {
                continue;
            };
            self.seen.insert(card.name.clone());
            let folder = PathBuf::from(primary.folder);
            self.running
                .push((card.name, std::thread::spawn(move || read(&folder))));
        }
    }

    fn record_ended(&mut self, core: &mut Core, now: Instant) {
        let all = std::mem::take(&mut self.running).into_iter();
        let (ended, still): (Vec<_>, Vec<_>) = all.partition(|(_, thread)| thread.is_finished());
        self.running = still;
        for (name, thread) in ended {
            let history = thread.join().map_err(|_| "the history read panicked".to_owned());
            if let Err(error) = history.and_then(|history| record(core, &name, history?)) {
                eprintln!("kapel serve: no hot spots of {name}: {error}");
                self.seen.remove(&name);
                self.retry_at.insert(name, now + RETRY);
            }
        }
    }
}

/// Reads the history of `folder` and the commit it is at.
fn read(folder: &Path) -> Result<History, String> {
    let log = read_log(folder)?;
    let mut git = Command::new("git");
    git.arg("-C").arg(folder).args(["rev-parse", "HEAD"]);
    let head = git.output().map_err(|e| format!("cannot run git: {e}"))?;
    if !head.status.success() {
        let error = String::from_utf8_lossy(&head.stderr);
        return Err(format!("cannot read the commit: {}", error.trim()));
    }
    let commit = String::from_utf8_lossy(&head.stdout).trim().to_owned();
    Ok(History { log, commit })
}

/// The extensions of the enabled signs elements of the project's current system, or of Rust if it has none.
fn stack_extensions(project: &str, events: &[Recorded]) -> Vec<String> {
    let store = systems_from_journal(events).ok();
    let entry = current_system(project, events).and_then(|name| store?.get(&name).cloned());
    let elements = entry
        .map(|entry| entry.system().package.elements.clone())
        .unwrap_or_default();
    let signs = elements.iter().filter(|e| e.kind == ElementKind::Signs && e.enabled);
    let extensions: Vec<String> = signs
        .filter_map(|e| parse_signs(&e.text).ok())
        .flat_map(|signs| signs.extensions)
        .collect();
    if extensions.is_empty() {
        return builtin_rust().extensions;
    }
    extensions
}

/// Records the most changed stack files of `history` for the project `name`.
fn record(core: &mut Core, name: &str, history: History) -> Result<(), String> {
    let extensions = stack_extensions(name, core.events_after(0));
    let spots = from_log_of(&history.log, TOP, &extensions)
        .into_iter()
        .map(|spot| Spot {
            path: spot.path,
            changes: spot.changes,
        });
    let found = HotSpotsFound {
        spots: spots.collect(),
        commit: history.commit,
    };
    let event = Event {
        seq: 0,
        kind: HOT_SPOTS_FOUND.into(),
        project: name.into(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::to_value(found).map_err(|e| e.to_string())?),
    };
    core.record(event).map(drop).map_err(|e| format!("{e:?}"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_register::register_in;
    use crate::wire_skeleton::tests::commit_skeleton;
    use crate::wire_steps::tests::Dir;

    #[test]
    fn only_an_existing_project_gets_its_ranked_hot_spots() -> Result<(), Box<dyn std::error::Error>> {
        let rust_only: &[(&str, u32)] = &[("a.rs", 2)];
        for (kind, label, with_system, expected) in [
            (
                ProjectKind::Existing,
                "hot-signs",
                true,
                &[("a.rs", 2), ("b.py", 1)][..],
            ),
            (ProjectKind::Existing, "hot-rust", false, rust_only),
            (ProjectKind::New, "hot-new", true, &[]),
        ] {
            let dir = Dir::new(label)?;
            commit_skeleton(&dir.0, ["true", "true", "true"])?;
            for (message, files) in [("second", &["a.rs", "b.py"][..]), ("third", &["a.rs"])] {
                for file in files {
                    std::fs::write(dir.0.join(file), message)?;
                }
                let plan = dir.0.join("plan.toml");
                std::fs::write(&plan, std::fs::read_to_string(&plan)? + "\n")?;
                for args in [&["add", "-A"][..], &["commit", "-q", "-m", message]] {
                    let mut git = Command::new("git");
                    git.arg("-C").arg(&dir.0);
                    git.args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"]);
                    git.args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]);
                    assert!(git.args(args).status()?.success());
                }
            }
            let mut core = Core::open(&dir.0.join("j.jsonl"))?;
            if with_system {
                crate::firststart::prepare(&mut core)?;
            }
            register_in(&mut core, &dir.0, kind)?;
            let recorded = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == HOT_SPOTS_FOUND);
            assert!(!recorded(&core));
            let mut reader = Reader::default();
            reader.tick(&mut core);
            assert_eq!(reader.running.len(), usize::from(kind == ProjectKind::Existing));
            let deadline = Instant::now() + Duration::from_secs(60);
            while !reader.running.is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                reader.tick(&mut core);
            }
            let mut events = core.events_after(0).iter().map(|r| r.event());
            let data = events.find(|e| e.kind == HOT_SPOTS_FOUND).and_then(|e| e.data.clone());
            if kind == ProjectKind::New {
                assert_eq!(data, None);
                continue;
            }
            let found: HotSpotsFound = serde_json::from_value(data.ok_or("no event")?)?;
            let ranked: Vec<_> = found.spots.iter().map(|s| (s.path.as_str(), s.changes)).collect();
            assert_eq!(ranked, expected);
            assert_eq!(found.commit.len(), 40);
        }
        Ok(())
    }

    #[test]
    fn a_failed_read_is_tried_again_only_after_the_interval() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("hot-retry")?;
        commit_skeleton(&dir.0, ["true", "true", "true"])?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register_in(&mut core, &dir.0, ProjectKind::Existing)?;
        std::fs::rename(dir.0.join(".git"), dir.0.join("git-away"))?;
        let mut reader = Reader::default();
        let start = Instant::now();
        reader.tick_at(&mut core, start);
        assert_eq!(reader.running.len(), 1);
        let deadline = Instant::now() + Duration::from_secs(60);
        while !reader.running.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            reader.tick_at(&mut core, start);
        }
        assert!(reader.running.is_empty());
        reader.tick_at(&mut core, start + RETRY - Duration::from_millis(1));
        assert!(reader.running.is_empty());
        reader.tick_at(&mut core, start + RETRY);
        assert_eq!(reader.running.len(), 1);
        Ok(())
    }

    #[test]
    fn an_unreadable_commit_is_an_error() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("hot-no-commit")?;
        let mut git = Command::new("git");
        git.arg("-C").arg(&dir.0).args(["init", "-q"]);
        assert!(git.status()?.success());
        assert!(read(&dir.0).is_err());
        Ok(())
    }
}
