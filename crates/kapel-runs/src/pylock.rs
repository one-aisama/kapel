//! The uv lock of a Python project kept in its store, one per dependency fingerprint of its manifests without it (R-077, R-110).

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use toml::{Table, Value};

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

/// Whether `name` is a manifest that decides the dependencies of a Python project.
fn is_manifest(name: &str) -> bool {
    let requirements = name.starts_with("requirements") && name.ends_with(".txt");
    requirements || ["pyproject.toml", "tox.ini", "setup.cfg", "setup.py", "Pipfile"].contains(&name)
}

/// The fingerprint of the manifests in `folder`, its lock file left out.
pub fn key(folder: &Path) -> Result<String, String> {
    let unread = |error: std::io::Error| format!("cannot read the manifests: {error}");
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).map_err(unread)? {
        let name = entry.map_err(unread)?.file_name().to_string_lossy().into_owned();
        if is_manifest(&name) {
            names.push(name);
        }
    }
    names.sort();
    let mut hash = Sha256::new();
    for name in names {
        let path = folder.join(&name);
        if !fs::symlink_metadata(&path).map_err(unread)?.is_file() {
            return Err(format!("{name} is not a plain file"));
        }
        let bytes = fs::read(&path).map_err(unread)?;
        hash.update(format!("{name}\0{}\0", bytes.len()));
        hash.update(&bytes);
    }
    Ok(format!("{:x}", hash.finalize()))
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
        match fs::read(&self.file) {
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
            .and_then(|mut file| file.write_all(lock))
            .and_then(|()| fs::rename(&new, &self.file))
            .map_err(|error| unkept(&self.file, error))
    }
}

fn unkept(file: &Path, error: std::io::Error) -> String {
    format!("cannot keep {}: {error}", file.display())
}

/// Writes `lock` into a `folder` that has no lock file.
pub fn give(folder: &Path, lock: &[u8]) -> Result<(), String> {
    let path = folder.join(NAME);
    // `create_new` writes neither over a file nor through a link.
    let written = match File::create_new(&path) {
        Ok(mut file) => file.write_all(lock),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    };
    written.map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Removes the lock file of `folder` when the store in `deps` gave it for other manifests.
pub fn drop_outdated(folder: &Path, deps: &Path) -> Result<(), String> {
    let path = folder.join(NAME);
    let plain = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
    if !folder.is_absolute() || !deps.is_absolute() || !plain || deps.is_symlink() {
        return Ok(());
    }
    let (Ok(entries), Ok(key), Ok(own)) = (fs::read_dir(deps), key(folder), fs::read(&path)) else {
        return Ok(());
    };
    let current = kept_name(&key);
    let mut outdated = false;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let stored = name.starts_with("pylock-") && name.ends_with(".uv-lock");
        if !stored || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        if fs::read(entry.path()).is_ok_and(|lock| lock == own) {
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

/// The lock and requirement list of the project made of the manifests `files`: its own lock if
/// they hold one, else the stored one, else one resolved here and stored in `deps`. The work is
/// done in a folder under `deps` that holds only `files`, with prebuilt packages' metadata only,
/// so no project code runs.
pub fn locked(files: &[(String, Vec<u8>)], deps: &Path, host: &Host, deadline: Instant) -> Result<Locked, String> {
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
    let text = fs::read_to_string(project.join("pyproject.toml")).map_err(|_| "there is no project table")?;
    let document: Table = text.parse().map_err(|_| "pyproject.toml is not valid")?;
    if !document.contains_key("project") {
        return Err("there is no project table".to_owned());
    }
    if needs_files(&text, &document) {
        return Err("resolution needs a file the scratch folder lacks".to_owned());
    }
    let uv = |verb: &str, flags: &[&str], output: Option<&Path>| {
        let run = scratch.0.join(verb);
        let log = fresh(&run)?;
        let mut command = isolated("uv", host, deadline, Some(&log)).ok_or("no time left for the lock file")?;
        command
            .args(["--no-config", verb, "--project"])
            .arg(&project)
            .args(flags)
            .args(output)
            .env("UV_CACHE_DIR", &cache);
        if let Some(system) = system_python() {
            command.args(["--python", system]);
        }
        step(&format!("uv {verb}"), &mut command, deadline, &run, &mut finish)
    };
    let resolved = project.join(NAME);
    let read = || fs::read(&resolved).map_err(failed);
    if !resolved.exists() {
        let slot = Slot::hold(deps, &key(&project)?, deadline)?;
        match slot.read()? {
            Some(lock) => give(&project, &lock)?,
            None => {
                uv("lock", &["--no-build", "--no-python-downloads"], None)?;
                slot.keep(&read()?)?;
            }
        }
    }
    let listed = scratch.0.join("listed");
    fs::create_dir(&listed).map_err(failed)?;
    uv("export", &EXPORT, Some(&listed.join("requirements.txt")))?;
    let list = pyreqs::list(&listed).map_err(|why| format!("the exported list cannot be used: {why}"))?;
    Ok(Locked { lock: read()?, list })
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
}
