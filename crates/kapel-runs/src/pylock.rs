//! The uv lock of a Python project kept in its store, one per dependency fingerprint of its manifests without it (R-077, R-110).

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use toml::{Table, Value};

use crate::boundedread;
use crate::host::Host;
use crate::prepare::{finish, isolated};
use crate::pyreqs;
use crate::pyuv::{fresh, step, system_python};

/// The name of the lock file in a project folder.
pub const NAME: &str = "uv.lock";

/// The flags that make the requirement list of a lock.
const EXPORT: [&str; 7] = [
    "--frozen",
    "--all-groups",
    "--all-extras",
    "--no-emit-project",
    "--no-emit-workspace",
    "--no-hashes",
    "--output-file",
];

/// What the name of the record of a stale committed lock starts with; the digest of its content follows.
pub const STALE: &str = "pylock-stale-";

/// What uv says of a lock that no longer matches its manifests.
const OUTDATED: &str = "needs to be updated";

/// Whether `name` is one plain file name of a manifest that decides the dependencies of a Python project.
pub fn is_manifest(name: &str) -> bool {
    let requirements = name.starts_with("requirements") && name.ends_with(".txt") && !name.contains(['/', '\\']);
    requirements || ["pyproject.toml", "tox.ini", "setup.cfg", "setup.py", "Pipfile"].contains(&name)
}

/// The manifests of `folder` by name, its lock file left out.
fn read_manifests(folder: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let unread = |error: std::io::Error| format!("cannot read the manifests: {error}");
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).map_err(unread)? {
        let name = entry.map_err(unread)?.file_name().to_string_lossy().into_owned();
        if is_manifest(&name) {
            names.push(name);
        }
    }
    names.sort();
    let read = |name: String| Ok((boundedread::read(&folder.join(&name)).map_err(unread)?, name));
    let files: Result<Vec<_>, String> = names.into_iter().map(read).collect();
    Ok(files?.into_iter().map(|(bytes, name)| (name, bytes)).collect())
}

/// The manifests of `folder` and, if it has one, its lock file.
pub fn manifests(folder: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut files = read_manifests(folder)?;
    let lock = folder.join(NAME);
    if fs::symlink_metadata(&lock).is_ok() {
        let bytes = boundedread::read(&lock).map_err(|error| format!("cannot read the lock file: {error}"))?;
        files.push((NAME.to_owned(), bytes));
    }
    Ok(files)
}

fn digest(files: &[(String, Vec<u8>)]) -> String {
    let mut hash = Sha256::new();
    for (name, bytes) in files {
        hash.update(format!("{name}\0{}\0", bytes.len()));
        hash.update(bytes);
    }
    format!("{:x}", hash.finalize())
}

/// The fingerprint of the manifests in `folder`, its lock file left out.
pub fn key(folder: &Path) -> Result<String, String> {
    Ok(digest(&read_manifests(folder)?))
}

fn kept_name(key: &str) -> String {
    format!("pylock-{key}.uv-lock")
}

/// The place of one stored lock, held so that the lock is made once.
pub struct Slot {
    file: PathBuf,
    _held: File,
}

impl Slot {
    /// The place in the `deps` folder of a project store of the lock of `key`.
    pub fn hold(deps: &Path, key: &str, deadline: Instant) -> Result<Self, String> {
        let file = deps.join(kept_name(key));
        let lock = deps.join(format!("pylock-{key}.lock"));
        let written = [deps, &file, &lock];
        if let Some(link) = written.into_iter().find(|path| path.is_symlink()) {
            return Err(format!("{} is a link", link.display()));
        }
        let failed = |error| unkept(&file, error);
        fs::create_dir_all(deps).map_err(failed)?;
        let held = File::options().create(true).truncate(false).write(true).open(lock);
        let held = held.map_err(failed)?;
        while held.try_lock().is_err() {
            if Instant::now() >= deadline {
                return Err("no time left: the lock file is being made".to_owned());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(Self { file, _held: held })
    }

    pub fn read(&self) -> Result<Option<Vec<u8>>, String> {
        match boundedread::read(&self.file) {
            Ok(lock) => Ok(Some(lock)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(unkept(&self.file, error)),
        }
    }

    /// Stores `lock` atomically; a lock already stored stays.
    pub fn keep(&self, lock: &[u8]) -> Result<(), String> {
        if self.file.exists() {
            return Ok(());
        }
        let new = self.file.with_extension("new");
        // Removed first and made anew, so that nothing is written through a link.
        let _ = fs::remove_file(&new);
        File::create_new(&new)
            .and_then(|mut file| file.write_all(lock).and_then(|()| file.sync_all()))
            .and_then(|()| fs::rename(&new, &self.file))
            .and_then(|()| sync_folder(&self.file))
            .map_err(|error| unkept(&self.file, error))
    }
}

/// Makes the rename of `file` last through a power loss.
#[cfg(unix)]
fn sync_folder(file: &Path) -> std::io::Result<()> {
    file.parent().map_or(Ok(()), |folder| File::open(folder)?.sync_all())
}

#[cfg(not(unix))]
fn sync_folder(_: &Path) -> std::io::Result<()> {
    Ok(())
}

fn unkept(file: &Path, error: std::io::Error) -> String {
    format!("cannot keep {}: {error}", file.display())
}

/// Writes `lock` into a `folder` that has no lock file; whether it was written.
pub fn give(folder: &Path, lock: &[u8]) -> Result<bool, String> {
    let path = folder.join(NAME);
    // `create_new` writes neither over a file nor through a link.
    let written = match File::create_new(&path) {
        Ok(mut file) => file.write_all(lock).map(|()| true),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    };
    written.map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn given_record(folder: &Path, deps: &Path) -> PathBuf {
    let place = Sha256::digest(folder.as_os_str().as_encoded_bytes());
    deps.join(format!("pylock-given-{place:x}"))
}

/// Records that the lock of `folder` is one the store gave or keeps, not one of the project.
pub fn note_given(folder: &Path, deps: &Path, lock: &[u8]) -> Result<(), String> {
    let record = given_record(folder, deps);
    // Removed first and made anew, so that nothing is written through a link.
    let _ = fs::remove_file(&record);
    File::create_new(&record)
        .and_then(|mut file| file.write_all(format!("{:x}", Sha256::digest(lock)).as_bytes()))
        .map_err(|error| unkept(&record, error))
}

fn was_given(folder: &Path, deps: &Path, lock: &[u8]) -> bool {
    let record = boundedread::read_text(&given_record(folder, deps));
    record.is_ok_and(|record| record == format!("{:x}", Sha256::digest(lock)))
}

/// Whether git tracks the lock file of `folder`.
fn is_tracked(folder: &Path) -> bool {
    // No monitor: the config of a folder an agent writes must not run a program here.
    Command::new("git")
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(folder)
        .args(["ls-files", "--error-unmatch", "--", NAME])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Removes the lock file of `folder` when the store in `deps` gave it there for other manifests
/// and git does not track it.
pub fn drop_outdated(folder: &Path, deps: &Path) -> Result<(), String> {
    let path = folder.join(NAME);
    let plain = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
    if !folder.is_absolute() || !deps.is_absolute() || !plain || deps.is_symlink() {
        return Ok(());
    }
    let unread = |error: std::io::Error| format!("cannot read the lock file: {error}");
    let own = boundedread::read(&path).map_err(unread)?;
    if !was_given(folder, deps, &own) || is_tracked(folder) {
        return Ok(());
    }
    let current = kept_name(&key(folder)?);
    let mut outdated = false;
    for entry in fs::read_dir(deps).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let stored = name.starts_with("pylock-") && name.ends_with(".uv-lock");
        if !stored || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        if boundedread::read(&entry.path()).map_err(unread)? == own {
            if name == current {
                return Ok(());
            }
            outdated = true;
        }
    }
    if outdated {
        fs::remove_file(&path).map_err(|error| format!("cannot remove {}: {error}", path.display()))?;
    }
    Ok(())
}

/// [`judge`] for the lock file of `folder`, when it is one of the project.
pub fn judge_committed(folder: &Path, deps: &Path, host: &Host, deadline: Instant) {
    let Ok(files) = manifests(folder) else {
        return;
    };
    let lock = files.iter().find(|(name, _)| name == NAME);
    if lock.is_some_and(|(_, lock)| is_tracked(folder) || !was_given(folder, deps, lock)) {
        judge(&files, deps, host, deadline);
    }
}

/// Records in `deps` when uv judges the lock among `files` as outdated; each content is judged once.
/// A failure for any other reason, such as no network, says nothing and is judged again later.
pub fn judge(files: &[(String, Vec<u8>)], deps: &Path, host: &Host, deadline: Instant) {
    let content = digest(files);
    let judged = deps.join(format!("pylock-judged-{content}"));
    if judged.exists() {
        return;
    }
    let Ok(bench) = Bench::new(files, deps, host) else {
        return;
    };
    let flags = ["--locked", "--no-build", "--no-python-downloads"];
    let record = match bench.uv("lock", &flags, None, deadline) {
        Ok(()) => Ok(()),
        Err(why) if why.contains(OUTDATED) => fs::write(deps.join(format!("{STALE}{content}")), ""),
        Err(_) => return,
    };
    if let Err(error) = record.and_then(|()| fs::write(&judged, "")) {
        eprintln!("kapel: the lock file is not judged: {error}");
    }
}

/// The lock uv resolves for the manifests among `files`, from the lock among them if there is one.
pub fn resolve(files: &[(String, Vec<u8>)], deps: &Path, host: &Host, deadline: Instant) -> Result<Vec<u8>, String> {
    let bench = Bench::new(files, deps, host)?;
    bench.uv("lock", &["--no-build", "--no-python-downloads"], None, deadline)?;
    bench.lock()
}

/// A lock of a project and the requirement list exported from it.
#[derive(Debug, PartialEq, Eq)]
pub struct Locked {
    pub lock: Vec<u8>,
    pub list: String,
}

/// A folder under the store, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(deps: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = deps.join(format!("pylock-scratch-{}-{number}", std::process::id()));
        let failed = |error| format!("cannot make {}: {error}", dir.display());
        fs::create_dir_all(deps).map_err(failed)?;
        fs::create_dir(&dir).map_err(failed)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Whether the pyproject names files that lie outside a folder of the manifests alone.
fn needs_files(text: &str, document: &Table) -> bool {
    let uv = document.get("tool").and_then(|tool| tool.get("uv"));
    let sources = uv.and_then(|uv| uv.get("sources")).and_then(Value::as_table);
    let path = |source: &Value| match source {
        Value::Array(each) => each.iter().any(|one| one.get("path").is_some()),
        one => one.get("path").is_some(),
    };
    text.contains("file:")
        || sources.is_some_and(|sources| sources.values().any(path))
        || uv.is_some_and(|uv| uv.get("workspace").is_some() || uv.get("find-links").is_some())
}

/// A scratch folder under the store that holds only the manifests of one project, for uv.
struct Bench<'a> {
    scratch: Scratch,
    project: PathBuf,
    cache: PathBuf,
    host: &'a Host,
}

impl<'a> Bench<'a> {
    fn new(files: &[(String, Vec<u8>)], deps: &Path, host: &'a Host) -> Result<Self, String> {
        let cache = deps.join("uv-cache");
        if let Some(link) = [deps, &cache].into_iter().find(|path| path.is_symlink()) {
            return Err(format!("{} is a link", link.display()));
        }
        if !std::env::split_paths(&host.path).any(|path| path.join("uv").is_file()) {
            return Err("there is no uv on this device".to_owned());
        }
        let scratch = Scratch::new(deps)?;
        let project = scratch.0.join("project");
        let failed = |error: std::io::Error| format!("cannot use {}: {error}", project.display());
        fs::create_dir(&project).map_err(failed)?;
        for (name, bytes) in files {
            if !is_manifest(name) && name != NAME {
                return Err(format!("{name} is not a manifest"));
            }
            fs::write(project.join(name), bytes).map_err(failed)?;
        }
        let text = boundedread::read_text(&project.join("pyproject.toml")).map_err(|_| "there is no project table")?;
        let document: Table = text.parse().map_err(|_| "pyproject.toml is not valid")?;
        if !document.contains_key("project") {
            return Err("there is no project table".to_owned());
        }
        if needs_files(&text, &document) {
            return Err("resolution needs a file the scratch folder lacks".to_owned());
        }
        Ok(Self {
            scratch,
            project,
            cache,
            host,
        })
    }

    fn uv(&self, verb: &str, flags: &[&str], output: Option<&Path>, deadline: Instant) -> Result<(), String> {
        let run = self.scratch.0.join(verb);
        let log = fresh(&run)?;
        let mut command = isolated("uv", self.host, deadline, Some(&log)).ok_or("no time left for the lock file")?;
        command
            .args(["--no-config", verb, "--project"])
            .arg(&self.project)
            .args(flags)
            .args(output)
            .env("UV_CACHE_DIR", &self.cache);
        if let Some(system) = system_python() {
            command.args(["--python", system]);
        }
        step(&format!("uv {verb}"), &mut command, deadline, &run, &mut finish)
    }

    fn lock(&self) -> Result<Vec<u8>, String> {
        boundedread::read(&self.project.join(NAME)).map_err(|error| format!("cannot use the lock file: {error}"))
    }
}

/// The lock and requirement list of the project made of the manifests `files`: its own lock if
/// they hold one, else the stored one, else one resolved here and stored in `deps`. The work is
/// done in a folder under `deps` that holds only `files`, with prebuilt packages' metadata only,
/// so no project code runs.
pub fn locked(files: &[(String, Vec<u8>)], deps: &Path, host: &Host, deadline: Instant) -> Result<Locked, String> {
    let bench = Bench::new(files, deps, host)?;
    let project = &bench.project;
    if !project.join(NAME).exists() {
        let slot = Slot::hold(deps, &key(project)?, deadline)?;
        match slot.read()? {
            Some(lock) => {
                give(project, &lock)?;
            }
            None => {
                bench.uv("lock", &["--no-build", "--no-python-downloads"], None, deadline)?;
                slot.keep(&bench.lock()?)?;
            }
        }
    }
    let listed = bench.scratch.0.join("listed");
    let failed = |error: std::io::Error| format!("cannot use {}: {error}", listed.display());
    fs::create_dir(&listed).map_err(failed)?;
    bench.uv("export", &EXPORT, Some(&listed.join("requirements.txt")), deadline)?;
    let list = pyreqs::list(&listed).map_err(|why| format!("the exported list cannot be used: {why}"))?;
    Ok(Locked {
        lock: bench.lock()?,
        list,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const PROJECT: &str = "[project]\nname = \"app\"\nversion = \"1\"\ndependencies = [\"demo\"]\n";

    fn temp(test: &str) -> std::io::Result<PathBuf> {
        let root = std::env::temp_dir().join(format!("kapel-pylock-{}-{test}", std::process::id()));
        fs::create_dir_all(root.join("bin"))?;
        fs::create_dir_all(root.join("unit"))?;
        Ok(root)
    }

    /// A host whose `uv` notes each run, locks `resolved` and exports the line `exported`.
    fn host(root: &Path, exported: &str) -> std::io::Result<Host> {
        let body = format!(
            "#!/bin/sh\necho \"$*\" >> '{0}/runs'\ncase \"$2\" in lock) printf resolved > \"$4/uv.lock\";; \
             export) while [ $# -gt 1 ]; do [ \"$1\" = --output-file ] && printf '# made\\n%s\\n    # via app\\n' '{exported}' > \"$2\"; shift; done;; esac\n",
            root.display()
        );
        fs::write(root.join("bin/uv"), body)?;
        fs::set_permissions(root.join("bin/uv"), fs::Permissions::from_mode(0o755))?;
        let path = format!("{}:/usr/bin:/bin", root.join("bin").display());
        Ok(Host::from_vars(|name| match name {
            "PATH" => Some(path.clone().into()),
            "HOME" => Some(root.into()),
            _ => None,
        }))
    }

    fn files(project: &str) -> Vec<(String, Vec<u8>)> {
        vec![("pyproject.toml".to_owned(), project.as_bytes().to_vec())]
    }

    fn lock(root: &Path, files: &[(String, Vec<u8>)], host: &Host) -> Result<Locked, String> {
        let deadline = Instant::now() + Duration::from_secs(120);
        locked(files, &root.join("deps"), host, deadline)
    }

    fn runs(root: &Path) -> Vec<String> {
        let runs = fs::read_to_string(root.join("runs")).unwrap_or_default();
        runs.lines().map(str::to_owned).collect()
    }

    #[test]
    fn a_project_is_resolved_once_exported_each_time_and_leaves_no_scratch() -> Result<(), Box<dyn std::error::Error>> {
        let root = temp("once")?;
        let host = host(&root, "demo==1.0")?;
        let made = lock(&root, &files(PROJECT), &host)?;
        assert_eq!(
            made,
            Locked {
                lock: b"resolved".to_vec(),
                list: "demo==1.0 \n".to_owned()
            }
        );
        assert_eq!(lock(&root, &files(PROJECT), &host)?, made);
        let runs = runs(&root);
        let verbs: Vec<_> = runs.iter().filter_map(|run| run.split(' ').nth(1)).collect();
        assert_eq!(verbs, ["lock", "export", "export"]);
        assert!(runs[0].starts_with("--no-config lock --project ") && runs[0].contains(" --no-build "));
        for flag in EXPORT {
            assert!(runs[1].contains(flag), "{flag}: {}", runs[1]);
        }
        let left = fs::read_dir(root.join("deps"))?
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().contains("scratch"));
        assert!(!left);
        lock(&root, &files(&PROJECT.replace("demo", "other")), &host)?;
        assert_eq!(runs_of(&root, "lock"), 2);
        Ok(fs::remove_dir_all(root)?)
    }

    fn runs_of(root: &Path, verb: &str) -> usize {
        runs(root)
            .iter()
            .filter(|run| run.split(' ').nth(1) == Some(verb))
            .count()
    }

    #[test]
    fn the_own_lock_of_a_project_is_exported_and_not_stored() -> Result<(), Box<dyn std::error::Error>> {
        let root = temp("own")?;
        let host = host(&root, "demo==1.0")?;
        let mut own = files(PROJECT);
        own.push((NAME.to_owned(), b"mine".to_vec()));
        assert_eq!(lock(&root, &own, &host)?.lock, b"mine");
        assert_eq!(runs_of(&root, "lock"), 0);
        assert_eq!(lock(&root, &files(PROJECT), &host)?.lock, b"resolved");
        Ok(fs::remove_dir_all(root)?)
    }

    #[test]
    fn what_cannot_be_locked_or_listed_says_why() -> Result<(), Box<dyn std::error::Error>> {
        let root = temp("why")?;
        let plain = host(&root, "demo @ git+https://x.test/demo")?;
        let why = |files: &[(String, Vec<u8>)], host: &Host| lock(&root, files, host).err().unwrap_or_default();
        let listed = why(&files(PROJECT), &plain);
        assert!(listed.starts_with("the exported list cannot be used"), "{listed}");
        for path in ["./demo", "/srv/demo"] {
            let host = host(&root, path)?;
            assert!(why(&files(PROJECT), &host).starts_with("the exported list cannot be used"));
        }
        assert_eq!(why(&files("[tool.x]\n"), &plain), "there is no project table");
        assert_eq!(why(&[], &plain), "there is no project table");
        for outside in [
            "[tool.uv.sources]\ndemo = { path = \"../demo\" }\n",
            "[tool.uv.workspace]\nmembers = [\"a\"]\n",
            "[dependency-groups]\ndev = [\"a @ file:///srv/a\"]\n",
        ] {
            let project = format!("{PROJECT}{outside}");
            assert_eq!(
                why(&files(&project), &plain),
                "resolution needs a file the scratch folder lacks"
            );
        }
        let mut none = plain.clone();
        none.path = root.join("nothing").into_os_string();
        assert_eq!(why(&files(PROJECT), &none), "there is no uv on this device");
        fs::write(root.join("bin/uv"), "#!/bin/sh\necho needs a build\nexit 1\n")?;
        let failed = why(&files(&PROJECT.replace("demo", "built")), &plain);
        assert!(
            failed.starts_with("uv lock failed") && failed.contains("needs a build"),
            "{failed}"
        );
        Ok(fs::remove_dir_all(root)?)
    }

    #[test]
    fn a_link_in_the_store_is_refused_and_a_lock_is_not_written_through_one() -> Result<(), Box<dyn std::error::Error>>
    {
        let root = temp("link")?;
        let (deps, aside) = (root.join("deps"), root.join("aside"));
        fs::create_dir_all(&deps)?;
        let soon = Instant::now() + Duration::from_secs(60);
        for name in ["pylock-k.uv-lock", "pylock-k.lock"] {
            symlink(&aside, deps.join(name))?;
            assert!(Slot::hold(&deps, "k", soon).is_err_and(|why| why.ends_with("is a link")));
            fs::remove_file(deps.join(name))?;
        }
        symlink(&aside, root.join("unit").join(NAME))?;
        give(&root.join("unit"), b"lock")?;
        assert!(!aside.exists());
        let slot = Slot::hold(&deps, "k", soon)?;
        assert!(Slot::hold(&deps, "k", Instant::now()).is_err());
        slot.keep(b"first")?;
        slot.keep(b"second")?;
        assert_eq!(slot.read()?, Some(b"first".to_vec()));
        assert!(!deps.join("pylock-k.new").exists());
        Ok(fs::remove_dir_all(root)?)
    }

    #[test]
    fn only_a_stored_lock_of_other_manifests_is_dropped() -> Result<(), Box<dyn std::error::Error>> {
        let root = temp("outdated")?;
        let (unit, deps) = (root.join("unit"), root.join("deps"));
        fs::write(unit.join("pyproject.toml"), PROJECT)?;
        let soon = Instant::now() + Duration::from_secs(60);
        Slot::hold(&deps, &key(&unit)?, soon)?.keep(b"given")?;
        let left = |lock: &str| -> Result<bool, Box<dyn std::error::Error>> {
            fs::write(unit.join(NAME), lock)?;
            if lock == "given" {
                note_given(&unit, &deps, b"given")?;
            }
            drop_outdated(&unit, &deps)?;
            Ok(unit.join(NAME).exists())
        };
        assert!(left("given")? && left("own")?);
        let before = key(&unit)?;
        fs::write(unit.join(NAME), "changes nothing")?;
        assert_eq!(key(&unit)?, before);
        fs::write(unit.join("requirements.txt"), "other\n")?;
        assert_ne!(key(&unit)?, before);
        assert!(left("own")? && !left("given")?);
        Ok(fs::remove_dir_all(root)?)
    }

    #[test]
    fn only_one_plain_file_name_is_a_manifest() {
        for name in ["requirements.txt", "requirements-dev.txt", "pyproject.toml"] {
            assert!(is_manifest(name), "{name}");
        }
        for name in [
            "requirements/../x.txt",
            "requirements/dev.txt",
            "requirements\\..\\x.txt",
            "/requirements.txt",
            "../pyproject.toml",
            "..",
        ] {
            assert!(!is_manifest(name), "{name}");
        }
    }

    #[test]
    fn a_large_or_linked_manifest_or_lock_is_an_error_naming_it() -> Result<(), Box<dyn std::error::Error>> {
        let root = temp("bounded")?;
        let (unit, deps) = (root.join("unit"), root.join("deps"));
        let large = vec![b'a'; boundedread::MAX_BYTES as usize + 1];
        fs::write(unit.join("pyproject.toml"), PROJECT)?;
        fs::write(unit.join(NAME), "given")?;
        fs::create_dir_all(&deps)?;
        note_given(&unit, &deps, b"given")?;
        fs::write(deps.join("pylock-old.uv-lock"), &large)?;
        let why = drop_outdated(&unit, &deps).err().unwrap_or_default();
        assert!(why.contains("pylock-old.uv-lock is larger than 4 MiB"), "{why}");
        fs::write(unit.join(NAME), &large)?;
        for why in [drop_outdated(&unit, &deps).err(), manifests(&unit).err()] {
            let why = why.unwrap_or_default();
            assert!(why.contains("uv.lock is larger than 4 MiB"), "{why}");
        }
        fs::write(unit.join("requirements.txt"), &large)?;
        assert!(key(&unit).is_err_and(|why| why.contains("requirements.txt is larger than 4 MiB")));
        fs::remove_file(unit.join("requirements.txt"))?;
        fs::write(root.join("outside"), "a\n")?;
        symlink(root.join("outside"), unit.join("requirements.txt"))?;
        assert!(key(&unit).is_err_and(|why| why.contains("requirements.txt is not a plain file")));
        Ok(fs::remove_dir_all(root)?)
    }

    #[test]
    fn a_kept_lock_syncs_its_folder() -> Result<(), Box<dyn std::error::Error>> {
        let root = temp("synced")?;
        let deps = root.join("deps");
        let slot = Slot::hold(&deps, "k", Instant::now() + Duration::from_secs(60))?;
        fs::set_permissions(&deps, fs::Permissions::from_mode(0o300))?;
        let unsynced = slot.keep(b"lock");
        fs::set_permissions(&deps, fs::Permissions::from_mode(0o755))?;
        assert!(unsynced.is_err_and(|why| why.starts_with("cannot keep ")));
        assert_eq!(slot.read()?, Some(b"lock".to_vec()));
        Ok(fs::remove_dir_all(root)?)
    }

    fn git(folder: &Path, args: &[&str]) -> std::io::Result<()> {
        let status = Command::new("git").arg("-C").arg(folder).args(args).status()?;
        assert!(status.success(), "{args:?}");
        Ok(())
    }

    #[test]
    fn a_tracked_lock_and_one_the_store_did_not_give_here_are_never_dropped() -> Result<(), Box<dyn std::error::Error>>
    {
        let root = temp("committed")?;
        let (unit, deps) = (root.join("unit"), root.join("deps"));
        fs::write(unit.join("pyproject.toml"), PROJECT)?;
        let soon = Instant::now() + Duration::from_secs(60);
        Slot::hold(&deps, &key(&unit)?, soon)?.keep(b"stored")?;
        fs::write(unit.join(NAME), "stored")?;
        fs::write(unit.join("requirements.txt"), "other\n")?;
        drop_outdated(&unit, &deps)?;
        assert!(unit.join(NAME).exists());
        note_given(&unit, &deps, b"stored")?;
        git(&unit, &["init", "-q"])?;
        git(&unit, &["add", NAME])?;
        drop_outdated(&unit, &deps)?;
        assert!(unit.join(NAME).exists());
        git(&unit, &["rm", "-q", "--cached", NAME])?;
        drop_outdated(&unit, &deps)?;
        assert!(!unit.join(NAME).exists());
        Ok(fs::remove_dir_all(root)?)
    }

    #[test]
    fn only_a_lock_uv_calls_outdated_is_recorded_and_each_content_is_judged_once()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = temp("judge")?;
        let host = host(&root, "demo==1.0")?;
        let deps = root.join("deps");
        let body = format!(
            "#!/bin/sh\necho \"$*\" >> '{0}/runs'\ncat '{0}/says'\ntest ! -s '{0}/says'\n",
            root.display()
        );
        fs::write(root.join("bin/uv"), body)?;
        let judged = |lock: &str, says: &str| -> std::io::Result<usize> {
            fs::write(root.join("says"), says)?;
            let mut own = files(PROJECT);
            own.push((NAME.to_owned(), lock.as_bytes().to_vec()));
            judge(&own, &deps, &host, Instant::now() + Duration::from_secs(60));
            let stale = |entry: &fs::DirEntry| entry.file_name().to_string_lossy().starts_with(STALE);
            Ok(fs::read_dir(&deps)?.flatten().filter(stale).count())
        };
        assert_eq!(judged("fresh", "")?, 0);
        assert_eq!(judged("offline", "network is unreachable")?, 0);
        let outdated = "The lockfile at `uv.lock` needs to be updated, but `--locked` was provided.";
        assert_eq!(judged("old", outdated)?, 1);
        assert_eq!(judged("old", outdated)?, 1);
        assert_eq!(judged("fresh", outdated)?, 1);
        assert_eq!(judged("offline", outdated)?, 2);
        assert_eq!(runs_of(&root, "lock"), 4);
        assert!(runs(&root)[0].contains(" --locked --no-build "));
        Ok(fs::remove_dir_all(root)?)
    }
}
