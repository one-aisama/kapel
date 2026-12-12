//! A committed uv.lock that no longer matches its manifests is the owner's to decide: update and commit it, or keep it (R-077).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use kapel_core::core::Core;
use kapel_project::projectfolders::project_folders;
use kapel_runs::boundedread;
use kapel_runs::host::Host;
use kapel_runs::pylock::{self, NAME, STALE};
use kapel_runs::pylockmarks::{self, Busy};
use kapel_runs::store::ProjectStore;
use serde_json::json;

use crate::corehold::unhandled;
use crate::dirtyaction::{Place, commit_files, git};
use crate::feed::FeedParts;
use crate::gatenotice::raise_choice;
use crate::recover::program_event;
use crate::remoteclone::RemoteRepo;
use crate::remotefile;
use crate::remotemanifests::{Manifest, fetch};

const UPDATE: &str = "Update the lock file and commit it";
const KEEP: &str = "Keep the committed lock file";
const HANDLED: &str = "lock_answer_handled";

/// How long resolving the new lock may take.
const LIMIT: Duration = Duration::from_secs(600);

/// The main checkout of a project: on this device, or on the primary device of the project.
#[derive(Clone)]
enum Main {
    Local(PathBuf),
    Device(Arc<RemoteRepo>, String),
}

impl Main {
    fn place(&self) -> Place<'_> {
        match self {
            Main::Local(repo) => Place::Local(repo),
            Main::Device(remote, folder) => Place::Device(remote, folder),
        }
    }

    fn manifests(&self) -> Result<Vec<Manifest>, String> {
        match self {
            Main::Local(repo) => pylock::manifests(repo),
            Main::Device(remote, folder) => fetch(remote, folder).map_err(|unread| unread.to_string()),
        }
    }

    fn write_lock(&self, lock: &[u8]) -> Result<(), String> {
        match self {
            Main::Local(repo) => {
                let path = repo.join(NAME);
                if path.is_symlink() {
                    return Err(format!("{NAME} is a link"));
                }
                fs::write(path, lock).map_err(|error| format!("cannot write {NAME}: {error}"))
            }
            Main::Device(remote, folder) => remotefile::put(remote, &format!("{folder}/{NAME}"), lock),
        }
    }

    fn refuse_changed(&self) -> Result<(), String> {
        let status = ["status", "--porcelain", "--untracked-files=all", "--"];
        let args = [&status[..], &[NAME, "pyproject.toml"]].concat();
        let changed = git(&self.place(), &args)?;
        match changed.is_empty() {
            true => Ok(()),
            false => Err(format!(
                "the main checkout has changes that are not committed:\n{changed}"
            )),
        }
    }

    fn commit(&self, lock: &[u8]) -> Result<(), String> {
        self.refuse_changed()?;
        let files = self.manifests()?;
        let current = files.iter().find(|(name, _)| name == NAME);
        let (_, current) = current.ok_or_else(|| format!("the main checkout has no committed {NAME}"))?;
        if current == lock {
            return Ok(());
        }
        self.write_lock(lock)?;
        commit_files(&self.place(), &[NAME.to_owned()])
            .map(drop)
            .or_else(|why| self.write_lock(current).and(Err(why)))
    }
}

/// Asks the owner about each stale lock the gates recorded and carries out one answer.
pub(crate) fn turn(core: &mut Core, parts: &FeedParts, fleet: &BTreeMap<String, Arc<RemoteRepo>>) {
    let name = &parts.project.name;
    let main = |core: &Core| {
        let folders = project_folders(name, core.events_after(0));
        let device = folders.and_then(|folders| {
            let primary = folders.primary;
            Some(Main::Device(fleet.get(&primary.device)?.clone(), primary.folder))
        });
        device.unwrap_or_else(|| Main::Local(parts.repo.clone()))
    };
    turn_with(core, name, main, &Host::from_env());
}

fn turn_with(core: &mut Core, project: &str, main: impl FnOnce(&Core) -> Main, host: &Host) {
    let Some(store) = ProjectStore::new(&host.data_home, OsStr::new(project)) else {
        return;
    };
    let deps = store.root().join("deps");
    pylockmarks::sweep(&deps, SystemTime::now());
    ask(core, project, &deps);
    let head = format!("lock/{project}/");
    let Some((id, option)) = unhandled(core.events_after(0), &head, HANDLED) else {
        return;
    };
    let done = match option == UPDATE {
        true => {
            let content = id[head.len()..].split('/').next().unwrap_or_default();
            let Some(done) = update(&main(core), &deps, host, content) else {
                return;
            };
            done
        }
        false => Ok(()),
    };
    let mut event = program_event(project, HANDLED, None);
    event.data = Some(json!({"item_id": id, "failed": done.as_ref().err()}));
    if let Err(error) = core.record(event) {
        eprintln!("kapel: {project}: {HANDLED} is not recorded: {error}");
        return;
    }
    if let Err(why) = done {
        let title = format!("{}\nThe lock file was not updated: {why}", title(project));
        raise(core, project, &format!("{id}/again"), &title);
    }
}

fn title(project: &str) -> String {
    format!(
        "The committed {NAME} of {project} no longer matches its pyproject.toml. The gates run with the committed file."
    )
}

fn raise(core: &mut Core, project: &str, id: &str, title: &str) {
    raise_choice(core, project, id, title, &[UPDATE.to_owned(), KEEP.to_owned()]);
}

/// A record goes once the journal holds its item.
fn ask(core: &mut Core, project: &str, deps: &Path) {
    let Ok(entries) = fs::read_dir(deps) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(content) = name.strip_prefix(STALE) else {
            continue;
        };
        let id = format!("lock/{project}/{content}");
        raise(core, project, &id, &title(project));
        let mut events = core.events_after(0).iter().map(|recorded| recorded.event());
        let held = events.any(|e| e.kind == "inbox_item_added" && e.data.as_ref().is_some_and(|d| d["id"] == id));
        if held && let Err(error) = fs::remove_file(entry.path()) {
            eprintln!("kapel: {project}: a stale lock record stays: {error}");
        }
    }
}

/// Resolves the lock in a thread of its own, then writes and commits it; `None` while it runs.
fn update(main: &Main, deps: &Path, host: &Host, content: &str) -> Option<Result<(), String>> {
    let at = |kind: &str| deps.join(format!("pylock-update-{content}.{kind}"));
    let (made, why, busy) = (at("made"), at("why"), at("busy"));
    if let Ok(why_not) = boundedread::read_text(&why) {
        let _ = fs::remove_file(why);
        return Some(Err(why_not));
    }
    if let Ok(lock) = boundedread::read(&made) {
        let _ = fs::remove_file(made);
        return Some(main.commit(&lock));
    }
    let held = match Busy::hold(busy) {
        Ok(held) => held?,
        Err(error) => return Some(Err(format!("the project store cannot be used: {error}"))),
    };
    if made.exists() || why.exists() {
        return None;
    }
    if let Err(changed) = main.refuse_changed() {
        return Some(Err(changed));
    }
    let (main, deps, host, part) = (main.clone(), deps.to_owned(), host.clone(), at("part"));
    thread::spawn(move || {
        let _held = held;
        let resolved = main
            .manifests()
            .and_then(|files| pylock::resolve(&files, &deps, &host, Instant::now() + LIMIT));
        let (to, bytes) = match resolved {
            Ok(lock) => (made, lock),
            Err(error) => (why, error.into_bytes()),
        };
        if let Err(error) = pylockmarks::publish(&part, &to, &bytes) {
            eprintln!("kapel: the new lock file is not kept: {error}");
        }
    });
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::mergejob::tests::Temp;
    use kapel_wire::inbox::waiting_from_events;
    use std::error::Error;
    use std::os::unix::fs::PermissionsExt;

    type Outcome = Result<(), Box<dyn Error>>;

    struct Bench {
        temp: Temp,
        core: Core,
        host: Host,
    }

    impl Bench {
        fn new(name: &str) -> Result<Self, Box<dyn Error>> {
            let temp = Temp::forked(name, "unit.rs")?;
            temp.git(&["config", "user.name", "test"])?;
            temp.git(&["config", "user.email", "test@example.invalid"])?;
            let repo = temp.0.join("repo");
            fs::write(
                repo.join("pyproject.toml"),
                "[project]\nname = \"app\"\nversion = \"1\"\n",
            )?;
            fs::write(repo.join(NAME), "old")?;
            temp.git(&["add", "pyproject.toml", NAME])?;
            temp.git(&["commit", "-q", "-m", "project"])?;
            let bin = temp.0.join("bin");
            fs::create_dir_all(&bin)?;
            fs::write(bin.join("uv"), "#!/bin/sh\nprintf new > \"$4/uv.lock\"\n")?;
            fs::set_permissions(bin.join("uv"), fs::Permissions::from_mode(0o755))?;
            let path = format!("{}:/usr/bin:/bin", bin.display());
            let host = Host::from_vars(|name| match name {
                "PATH" => Some(path.clone().into()),
                "HOME" => Some(temp.0.join("home").into()),
                "XDG_DATA_HOME" => Some(temp.0.join("data").into()),
                _ => None,
            });
            let core = Core::open(&temp.0.join("journal.jsonl"))?;
            Ok(Self { temp, core, host })
        }

        fn stale(&self, content: &str) -> Outcome {
            let store = ProjectStore::new(&self.host.data_home, OsStr::new("demo")).ok_or("no store")?;
            fs::create_dir_all(store.root().join("deps"))?;
            Ok(fs::write(store.root().join(format!("deps/{STALE}{content}")), "")?)
        }

        fn turn(&mut self) {
            let repo = self.temp.0.join("repo");
            turn_with(&mut self.core, "demo", |_| Main::Local(repo), &self.host);
        }

        fn waiting(&self) -> Vec<(String, String)> {
            let items = waiting_from_events(self.core.events_after(0));
            items.into_iter().map(|item| (item.id, item.title)).collect()
        }

        fn handled(&self) -> usize {
            let events = self.core.events_after(0).iter();
            events.filter(|recorded| recorded.event().kind == HANDLED).count()
        }

        /// Answers the item `id` and turns until the answer is carried out.
        fn answer(&mut self, id: &str, choice: u64) -> Outcome {
            let mut event = program_event("demo", "inbox_item_answered", None);
            event.data = Some(json!({"item_id": id, "choice": choice}));
            self.core.record(event)?;
            let before = self.handled();
            let deadline = Instant::now() + Duration::from_secs(120);
            while self.handled() == before && Instant::now() < deadline {
                self.turn();
                thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(self.handled(), before + 1);
            Ok(())
        }
    }

    #[test]
    fn one_item_per_content_and_the_update_commits_exactly_the_lock() -> Outcome {
        let mut bench = Bench::new("lock-update")?;
        bench.stale("aa")?;
        bench.turn();
        bench.stale("aa")?;
        bench.turn();
        let ids: Vec<_> = bench.waiting().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["lock/demo/aa"]);
        fs::write(bench.temp.0.join("repo/other.txt"), "untouched")?;
        bench.answer("lock/demo/aa", 0)?;
        assert_eq!(fs::read_to_string(bench.temp.0.join("repo").join(NAME))?, "new");
        assert_eq!(bench.temp.git(&["show", "--name-only", "--format=", "HEAD"])?, NAME);
        assert_eq!(bench.temp.git(&["status", "--porcelain"])?, "?? other.txt");
        assert!(bench.waiting().is_empty());
        let store = ProjectStore::new(&bench.host.data_home, OsStr::new("demo")).ok_or("no store")?;
        let busy = store.root().join("deps/pylock-update-aa.busy");
        let deadline = Instant::now() + Duration::from_secs(120);
        while busy.exists() && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(!busy.exists() && !busy.with_extension("part").exists());
        Ok(())
    }

    #[test]
    fn a_changed_lock_is_refused_with_the_reason_and_keeping_asks_no_more() -> Outcome {
        let mut bench = Bench::new("lock-keep")?;
        bench.stale("bb")?;
        bench.turn();
        let lock = bench.temp.0.join("repo").join(NAME);
        fs::write(&lock, "mine")?;
        let head = bench.temp.git(&["rev-parse", "HEAD"])?;
        bench.answer("lock/demo/bb", 0)?;
        let waiting = bench.waiting();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].0, "lock/demo/bb/again");
        assert!(waiting[0].1.contains("not committed"), "{}", waiting[0].1);
        bench.answer("lock/demo/bb/again", 1)?;
        bench.stale("bb")?;
        bench.turn();
        assert!(bench.waiting().is_empty());
        assert_eq!(fs::read_to_string(lock)?, "mine");
        assert_eq!(bench.temp.git(&["rev-parse", "HEAD"])?, head);
        Ok(())
    }
}
