//! The hot spots of a registered existing project, read from its history and recorded (R-111).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kapel_code::hotspots::{from_log_at, log_command, read_log};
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
use kapel_wire::inbox::{record_item, waiting_from_events};
use kapel_wire::safetyheld::safety_nets_on;
use kapel_wire::systemword::systems_from_journal;
use kapel_word::{InboxItem, InboxKind};

use crate::remoteclone::RemoteRepo;

/// How many files are kept.
const TOP: usize = 20;

/// How long after a failed read the project is read again.
const RETRY: Duration = Duration::from_secs(60);

/// How many failed reads in a row raise an item for the owner.
const FAILURES: u32 = 10;

/// The id of the owner's item about an unreadable history starts with this.
const ITEM_PREFIX: &str = "hot-spots-";

/// The history of a project and its commit, not yet recorded.
struct History {
    log: String,
    commit: String,
    /// The files of the commit, one path per line.
    tree: String,
}

/// The history reads of a running core, each on its own thread.
#[derive(Default)]
pub(crate) struct Reader {
    /// The local config text that names the ssh devices; `None` reads that of this machine.
    pub(crate) config: Option<String>,
    /// The projects whose read is running, succeeded or is already recorded: none of them is read again.
    seen: HashSet<String>,
    /// When each project whose read failed may be read again.
    retry_at: HashMap<String, Instant>,
    /// The failed reads of each project in a row.
    failures: HashMap<String, u32>,
    running: Vec<(String, JoinHandle<Result<History, String>>)>,
}

impl Reader {
    pub(crate) fn waits(&self) -> bool {
        !self.running.is_empty() || !self.retry_at.is_empty()
    }

    /// Records the reads that have ended and starts one for each existing project that has no hot spots
    /// yet, on the device of its primary folder; never waits for a read.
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
            let asked = waiting_from_events(events)
                .iter()
                .any(|i| i.id.starts_with(ITEM_PREFIX) && i.project == card.name);
            if asked || !safety_nets_on(events, &card.name) {
                continue;
            }
            let primary = project_folders(&card.name, events).map(|folders| folders.primary);
            let Some(primary) = primary else {
                continue;
            };
            let remote = (primary.device != "local").then(|| self.remote(&primary.device, &card.name, events));
            self.seen.insert(card.name.clone());
            let folder = primary.folder;
            let thread = std::thread::spawn(move || match remote {
                None => read(Path::new(&folder)),
                Some(remote) => read_there(&*remote?, &folder),
            });
            self.running.push((card.name, thread));
        }
    }

    /// The connection to `device` for `project`, as the fleet has it.
    fn remote(&self, device: &str, project: &str, events: &[Recorded]) -> Result<Arc<RemoteRepo>, String> {
        let config = match &self.config {
            Some(config) => config.clone(),
            None => crate::localconfig::local_config_text(&|name| std::env::var(name).ok())?,
        };
        let mut fleet = crate::fleet::fleet(&config, events, project)?;
        let remote = fleet.remove(device);
        remote.ok_or_else(|| format!("device {device} is not connected"))
    }

    fn record_ended(&mut self, core: &mut Core, now: Instant) {
        let all = std::mem::take(&mut self.running).into_iter();
        let (ended, still): (Vec<_>, Vec<_>) = all.partition(|(_, thread)| thread.is_finished());
        self.running = still;
        for (name, thread) in ended {
            let history = thread.join().map_err(|_| "the history read panicked".to_owned());
            let Err(error) = history.and_then(|history| record(core, &name, history?)) else {
                self.failures.remove(&name);
                continue;
            };
            eprintln!("kapel serve: no hot spots of {name}: {error}");
            self.seen.remove(&name);
            let failed = self.failures.entry(name.clone()).or_default();
            *failed += 1;
            if *failed >= FAILURES {
                match ask_owner(core, &name, &error) {
                    // The answer starts a new count, and the read does not wait for the interval.
                    Ok(()) => {
                        self.failures.remove(&name);
                        self.retry_at.remove(&name);
                        continue;
                    }
                    Err(error) => eprintln!("kapel serve: no item about {name}: {error}"),
                }
            }
            self.retry_at.insert(name, now + RETRY);
        }
    }
}

/// Records the owner's item about the history of `name`, which could not be read for `reason`.
fn ask_owner(core: &mut Core, name: &str, reason: &str) -> Result<(), String> {
    let id = format!("{ITEM_PREFIX}{name}-{}", core.events_after(0).len());
    let title = format!("The history of {name} cannot be read: {reason}");
    let mut item = InboxItem::new(&id, name, InboxKind::CenterQuestion, &title, name).map_err(|e| format!("{e:?}"))?;
    item.options = ["read the history again", "build without safety nets"]
        .map(String::from)
        .to_vec();
    record_item(core, &item).map_err(|e| format!("{e:?}"))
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
    let mut git = Command::new("git");
    git.arg("-C").arg(folder).args(tree_args(&commit));
    let listed = git.output().map_err(|e| format!("cannot run git: {e}"))?;
    if !listed.status.success() {
        let error = String::from_utf8_lossy(&listed.stderr);
        return Err(format!("cannot list the files: {}", error.trim()));
    }
    let tree = String::from_utf8_lossy(&listed.stdout).into_owned();
    Ok(History { log, commit, tree })
}

/// What git is given after `-C <repository>` to list the files of `commit`.
fn tree_args(commit: &str) -> [&str; 6] {
    ["-c", "core.quotepath=false", "ls-tree", "-r", "--name-only", commit]
}

/// Like `read`, for a `folder` on the device of `remote`.
fn read_there(remote: &RemoteRepo, folder: &str) -> Result<History, String> {
    let run = |args: &[&str]| {
        let output = remote.git(args, &[], b"")?;
        if output.code == 0 {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        // What ssh prints may name the address, and the reason goes to the journal.
        let device = remote.device.id.as_str();
        Err(format!("git on device {device} failed with exit code {}", output.code))
    };
    let command = log_command();
    let mut args = vec!["-C", folder];
    args.extend(command.iter().map(String::as_str));
    let log = run(&args)?;
    let commit = run(&["-C", folder, "rev-parse", "HEAD"])?.trim().to_owned();
    let mut args = vec!["-C", folder];
    args.extend(tree_args(&commit));
    let tree = run(&args)?;
    Ok(History { log, commit, tree })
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
    let spots = from_log_at(&history.log, TOP, &extensions, &history.tree)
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
    use kapel_env::change::Actor;
    use kapel_env::declared::Value;
    use kapel_wire::declaredlog::override_setting;
    use kapel_wire::declaredvalue::effective_settings;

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
    fn the_tenth_failed_read_in_a_row_asks_the_owner_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("hot-asks")?;
        commit_skeleton(&dir.0, ["true", "true", "true"])?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        register_in(&mut core, &dir.0, ProjectKind::Existing)?;
        std::fs::rename(dir.0.join(".git"), dir.0.join("git-away"))?;
        let mut reader = Reader::default();
        let mut now = Instant::now();
        let mut try_read = |reader: &mut Reader, core: &mut Core| {
            now += RETRY;
            reader.tick_at(core, now);
            let started = !reader.running.is_empty();
            let deadline = Instant::now() + Duration::from_secs(60);
            while !reader.running.is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                reader.tick_at(core, now);
            }
            started
        };
        for _ in 1..FAILURES {
            assert!(try_read(&mut reader, &mut core));
        }
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        assert!(try_read(&mut reader, &mut core));
        assert!(!try_read(&mut reader, &mut core));
        let waiting = waiting_from_events(core.events_after(0));
        let [item] = waiting.as_slice() else {
            return Err(format!("not one item: {waiting:?}").into());
        };
        assert!(item.id.starts_with(ITEM_PREFIX));
        assert_eq!((item.kind.as_str(), &item.waits_unit), ("center_question", &None));
        assert!(item.title.contains(&item.project) && item.title.contains("git"));
        let added = core.events_after(0).iter().map(Recorded::event);
        let options = added
            .filter(|e| e.kind == "inbox_item_added")
            .find_map(|e| e.data.as_ref().map(|data| data["options"].clone()));
        let expected = serde_json::json!(["read the history again", "build without safety nets"]);
        assert_eq!(options, Some(expected));
        let (name, id) = (item.project.clone(), item.id.clone());
        kapel_wire::inbox::record_withdrawal(&mut core, &name, &id, "answered")?;
        assert!(try_read(&mut reader, &mut core));
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        let all = effective_settings(core.events_after(0), &name)?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let off = Value::Text("off".into());
        override_setting(&mut core, &name, &settings, "safety_nets", off, &Actor::Center, "test")?;
        assert!(!try_read(&mut reader, &mut core));
        Ok(())
    }

    #[test]
    fn a_remote_project_is_read_on_its_device_once_it_is_connected() -> Result<(), Box<dyn std::error::Error>> {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        let fixture = Fixture::new("hot-remote", LOCAL_SH);
        std::fs::write(fixture.0.join("repo/\u{e9}.rs"), "one")?;
        crate::remoteclone::core_git(&fixture.0.join("repo"), &["init", "-q"])?;
        crate::remoteclone::core_git(&fixture.0.join("repo"), &["add", "-A"])?;
        let head = fixture.commit();
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        let folder = fixture.0.join("repo").display().to_string();
        crate::wire_register::register_at(&mut core, "demo", ProjectKind::Existing, "dev-a", folder)?;
        let config = format!(
            "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nkey = '/k/test-key'\n\
             ssh = '{}'\nroot = '/work'\nprojects = ['demo']\nenv_version = '0.1'\n",
            fixture.0.join("ssh").display()
        );
        let mut reader = Reader {
            config: Some(config),
            ..Reader::default()
        };
        let start = Instant::now();
        let finish = |reader: &mut Reader, core: &mut Core, now| {
            reader.tick_at(core, now);
            let deadline = Instant::now() + Duration::from_secs(60);
            while !reader.running.is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                reader.tick_at(core, now);
            }
        };
        finish(&mut reader, &mut core, start);
        assert_eq!(reader.failures.get("demo"), Some(&1));
        let card = serde_json::json!({"os": "linux", "os_version": "6.1", "memory_mib": 4096, "cores": 8,
            "cpu_model": "cpu-x", "programs": {}, "env_version": "0.1", "projects": ["demo"], "kind": "own"});
        let id = kapel_device::DeviceId::new("dev-a").map_err(|e| format!("{e:?}"))?;
        core.record(kapel_wire::device::device_event("device_added", &id, card))?;
        finish(&mut reader, &mut core, start + RETRY);
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let data = events.find(|e| e.kind == HOT_SPOTS_FOUND).and_then(|e| e.data.clone());
        let found: HotSpotsFound = serde_json::from_value(data.ok_or("no event")?)?;
        let ranked: Vec<_> = found.spots.iter().map(|s| (s.path.as_str(), s.changes)).collect();
        assert_eq!((ranked, found.commit), (vec![("\u{e9}.rs", 1)], head));
        Ok(())
    }

    #[test]
    fn a_renamed_file_is_recorded_by_its_new_name_and_a_deleted_one_not() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("hot-renamed")?;
        let steps: [&[&str]; 8] = [
            &["init", "-q", "-b", "main"],
            &["commit", "-q", "--allow-empty", "-m", "start"],
            &["add", "-A"],
            &["commit", "-q", "-m", "files"],
            &["mv", "a.rs", "c.rs"],
            &["rm", "-q", "b.rs"],
            &["add", "-A"],
            &["commit", "-q", "-m", "rename and delete"],
        ];
        for (number, args) in steps.into_iter().enumerate() {
            if number == 2 {
                std::fs::write(dir.0.join("a.rs"), "a")?;
                std::fs::write(dir.0.join("b.rs"), "b")?;
            }
            let mut git = Command::new("git");
            git.arg("-C").arg(&dir.0);
            git.args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"]);
            git.args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]);
            assert!(git.args(args).status()?.success(), "git {args:?}");
        }
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        record(&mut core, "demo", read(&dir.0)?)?;
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let data = events.find(|e| e.kind == HOT_SPOTS_FOUND).and_then(|e| e.data.clone());
        let found: HotSpotsFound = serde_json::from_value(data.ok_or("no event")?)?;
        let ranked: Vec<_> = found.spots.iter().map(|s| (s.path.as_str(), s.changes)).collect();
        assert_eq!(ranked, [("c.rs", 2)]);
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
