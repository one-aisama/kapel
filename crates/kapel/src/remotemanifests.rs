//! The Python manifests of a project folder on an ssh device, read as data into the requirement lists its install takes (R-077, R-110).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use kapel_device::quote_sh;
use kapel_runs::boundedread::MAX_BYTES;
use kapel_runs::{pylock, pyreqs};

use crate::devlife::noted;
use crate::remoteclone::RemoteRepo;
use crate::remoterun::deps_folder;

/// How long reading the manifests may take.
const LIMIT: Duration = Duration::from_secs(120);

/// The manifests the install reads.
const MANIFESTS: &str = "pyproject.toml requirements*.txt tox.ini setup.cfg Pipfile setup.py";

/// The exit code of [`fetch_script`] for a file it refuses; its last error line says which and why.
const REFUSED_EXIT: i32 = 3;

/// What the manifests of a folder declare, as the local install reads them.
#[derive(Debug, Default, PartialEq)]
pub struct Declared {
    /// The requirement lines of every route: requirements files, pyproject, tox, setup.cfg, Pipfile, setup.py.
    pub all: String,
    /// The same without the pyproject, for an install that syncs it with uv.
    pub beside: String,
    /// The pyproject holds what only uv takes, such as sources or a URL requirement.
    pub needs_uv: bool,
    /// The manifests and the lock file as they were read from the device.
    pub(crate) files: Vec<Manifest>,
}

impl Declared {
    /// Whether nothing is declared, so no environment is needed.
    pub fn is_empty(&self) -> bool {
        !self.needs_uv && self.all.trim().is_empty() && self.beside.trim().is_empty()
    }
}

/// Why the manifests could not be read.
#[derive(Debug, PartialEq)]
pub enum Unread {
    /// The device could not be asked or gave no manifests.
    Device,
    /// A manifest declares what the install refuses.
    Refused(String),
}

impl fmt::Display for Unread {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unread::Device => out.write_str("the manifests of the project could not be read on the device"),
            Unread::Refused(why) => write!(out, "the dependencies cannot be installed: {why}"),
        }
    }
}

/// The declarations of the manifests in `folder`; what a requirement line may be is decided by the local reader.
pub fn declared_in(folder: &Path) -> Result<Declared, String> {
    let beside = pyreqs::beside_pyproject(folder)?;
    match pyreqs::list(folder) {
        Ok(all) => Ok(Declared {
            all,
            beside,
            needs_uv: false,
            files: Vec::new(),
        }),
        Err(why) if why.starts_with("pyproject.toml") => Ok(Declared {
            all: beside.clone(),
            beside,
            needs_uv: true,
            files: Vec::new(),
        }),
        Err(why) => Err(why),
    }
}

/// Where the device records the lock it was given in `folder`.
pub(crate) fn given_record(remote: &RemoteRepo, folder: &str) -> String {
    format!("{}-cache/given", deps_folder(remote, folder))
}

/// The shell functions of the record of a given lock. `written` tells the file `$1` apart from any
/// other one with its bytes, `declared` digests the manifests of the current folder, `given` is both.
pub(crate) fn record_functions() -> String {
    format!(
        r#"written() {{ sha256sum "$1" && stat -c '%d %i %y %z' "$1"; }}; declared() {{ for m in {MANIFESTS}; do test -f "$m" && {{ printf '%s %s\n' "$m" "$(wc -c < "$m")"; cat -- "$m"; }}; done | sha256sum; }}; given() {{ written "$1" && declared; }}; "#
    )
}

/// Removes a given lock that git does not track once the manifests changed, so that it is made again;
/// only the very file that was written there, never one written again. Then prints each manifest and the lock file as `name size` and its bytes, and refuses a link or a
/// file over the size limit.
fn fetch_script(folder: &str, record: &str) -> String {
    let lock = quote_sh(&format!("{folder}/{}", pylock::NAME));
    format!(
        r#"{functions}cd {} || exit 1; F={lock}; G={}; if test -f "$F" && test ! -L "$F" && test -f "$G" && test "$(sed -n 1,2p "$G")" = "$(written "$F")" && test "$(sed -n 3p "$G")" != "$(declared)" && ! git -c core.fsmonitor=false ls-files --error-unmatch -- {name} >/dev/null 2>&1; then rm -f "$F" || exit 1; fi; for n in {MANIFESTS} {name}; do
test -L "$n" && {{ echo "$n is a link" >&2; exit {REFUSED_EXIT}; }}; test -f "$n" || continue; s=$(wc -c < "$n"); test "$s" -le {MAX_BYTES} || {{ echo "$n is larger than 4 MiB" >&2; exit {REFUSED_EXIT}; }}; printf '%s %s\n' "$n" "$s"; cat -- "$n"; done"#,
        quote_sh(folder),
        quote_sh(record),
        name = pylock::NAME,
        functions = record_functions(),
    )
}

/// Splits what [`fetch_script`] printed into the name and the bytes of each manifest.
fn split_manifests(mut bytes: &[u8]) -> Option<Vec<(String, &[u8])>> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let end = bytes.iter().position(|byte| *byte == b'\n')?;
        let head = std::str::from_utf8(&bytes[..end]).ok()?;
        let (name, size) = head.rsplit_once(' ')?;
        let size: usize = size.parse().ok()?;
        let body = bytes.get(end + 1..end + 1 + size)?;
        found.push((name.to_owned(), body));
        bytes = &bytes[end + 1 + size..];
    }
    Some(found)
}

/// A manifest name the install reads and that cannot leave its folder.
fn known(name: &str) -> bool {
    pylock::is_manifest(name) || name == pylock::NAME
}

fn scratch() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("kapel-manifests-{}-{number}", std::process::id()))
}

/// A manifest read from the device: its name and its bytes.
pub(crate) type Manifest = (String, Vec<u8>);

/// The manifests of `folder` on the device and its `uv.lock`.
pub(crate) fn fetch(remote: &RemoteRepo, folder: &str) -> Result<Vec<Manifest>, Unread> {
    let script = kapel_device::linux_script(&fetch_script(folder, &given_record(remote, folder)));
    let done = noted(
        &remote.device.id,
        kapel_device::sshrun::run(&remote.device.target, &script, b"", LIMIT),
    )
    .map_err(|_| Unread::Device)?;
    if done.code == REFUSED_EXIT {
        let why = done.stderr.trim().lines().last().unwrap_or_default();
        return Err(Unread::Refused(why.to_owned()));
    }
    if done.code != 0 {
        return Err(Unread::Device);
    }
    let files = split_manifests(&done.stdout).filter(|files| files.iter().all(|(name, _)| known(name)));
    let files = files.ok_or(Unread::Device)?;
    Ok(files.into_iter().map(|(name, body)| (name, body.to_vec())).collect())
}

/// What the manifests in `folder` on the device declare, and the files read, so that one gate reads
/// them once. Nothing of the project runs: the files are read as data.
pub fn read_declared(remote: &RemoteRepo, folder: &str) -> Result<Declared, Unread> {
    let files = fetch(remote, folder)?;
    let local = scratch();
    let written = std::fs::create_dir_all(&local).and_then(|()| {
        files
            .iter()
            .try_for_each(|(name, body)| std::fs::write(local.join(name), body))
    });
    let declared = written
        .map_err(|_| Unread::Device)
        .and_then(|()| declared_in(&local).map_err(Unread::Refused));
    drop(std::fs::remove_dir_all(&local));
    declared.map(|declared| Declared { files, ..declared })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, files: &[(&str, &str)]) -> std::io::Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("kapel-manifests-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        for (file, text) in files {
            std::fs::write(dir.join(file), text)?;
        }
        Ok(dir)
    }

    #[test]
    fn every_route_of_the_local_install_is_read() -> std::io::Result<()> {
        let dir = folder(
            "routes",
            &[
                (
                    "pyproject.toml",
                    "[project]\nname = \"demo\"\ndependencies = [\"tabulate>=0.9\"]\n",
                ),
                ("requirements.txt", "requests==2\n"),
                ("tox.ini", "[testenv]\ndeps =\n    pytest-cov\n"),
                ("setup.cfg", "[options]\ntests_require = hypothesis\n"),
                ("Pipfile", "[dev-packages]\nfreezegun = \"*\"\n"),
                ("setup.py", "setup(tests_require=[\"mock\"])\n"),
            ],
        )?;
        let declared = declared_in(&dir).map_err(std::io::Error::other)?;
        for name in [
            "tabulate>=0.9",
            "requests==2",
            "pytest-cov",
            "hypothesis",
            "freezegun",
            "mock",
        ] {
            assert!(declared.all.contains(name), "{name}: {declared:?}");
        }
        assert!(
            !declared.beside.contains("tabulate") && declared.beside.contains("requests"),
            "{declared:?}"
        );
        assert!(!declared.needs_uv && !declared.is_empty());
        std::fs::remove_dir_all(dir)
    }

    #[test]
    fn a_pyproject_only_uv_takes_needs_uv_and_a_refused_requirements_line_is_refused() -> std::io::Result<()> {
        let sources = "[project]\nname = \"demo\"\ndependencies = [\"a\"]\n[tool.uv.sources]\na = { path = \"x\" }\n";
        let dir = folder("sources", &[("pyproject.toml", sources), ("requirements.txt", "b\n")])?;
        let declared = declared_in(&dir).map_err(std::io::Error::other)?;
        assert!(declared.needs_uv && declared.all == "b \n", "{declared:?}");
        std::fs::remove_file(dir.join("requirements.txt"))?;
        let wheel = "[project]\ndependencies = [\"a @ https://x.test/a-1.0-py3-none-any.whl\"]\n";
        std::fs::write(dir.join("pyproject.toml"), wheel)?;
        let alone = declared_in(&dir).map_err(std::io::Error::other)?;
        assert!(alone.needs_uv && !alone.is_empty(), "{alone:?}");
        std::fs::write(dir.join("requirements.txt"), "-r x\n")?;
        assert!(declared_in(&dir).is_err_and(|why| why.contains("requirements.txt: line 1 cannot be used")));
        let none = folder("none", &[])?;
        assert!(declared_in(&none).map_err(std::io::Error::other)?.is_empty());
        std::fs::remove_dir_all(dir)?;
        std::fs::remove_dir_all(none)
    }

    #[test]
    fn the_printed_manifests_are_split_by_size_and_a_broken_print_is_refused() {
        let printed = b"pyproject.toml 3\nabcrequirements x.txt 2\nd\n";
        let found = split_manifests(printed);
        let expected: Vec<(String, &[u8])> =
            vec![("pyproject.toml".into(), b"abc"), ("requirements x.txt".into(), b"d\n")];
        assert_eq!(found, Some(expected));
        assert!(split_manifests(b"pyproject.toml 9\nabc").is_none());
        assert!(split_manifests(b"pyproject.toml x\nabc").is_none());
        assert!(known("requirements-dev.txt") && !known("../pyproject.toml") && !known("evil.sh"));
        assert!(known("uv.lock") && !known("a/uv.lock"));
        assert!(!known("requirements/../x.txt") && !known("/requirements.txt"));
    }
}
