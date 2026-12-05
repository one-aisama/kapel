//! Rights of one Windows gate run on its folders, given with icacls and removed by a guard (R-077, R-133, R-053).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The folders of one run.
#[derive(Debug, Clone, Copy)]
pub struct RunFolders<'a> {
    pub step: &'a Path,
    pub build: &'a Path,
    /// Holds the runner copy and the folders `temp`, `profile` and `result`.
    pub run_folder: &'a Path,
    pub cargo_home: &'a Path,
}

/// One access entry of a folder, inherited by its files and folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub folder: PathBuf,
    /// The gate user's name, or `*` and the SID of the run.
    pub trustee: String,
    /// Modify rights; read and execute otherwise.
    pub modify: bool,
}

/// Every entry of one run, in the order of granting. The run folder is only read.
pub fn entries(run: &RunFolders<'_>, user: &str, run_sid: &str) -> Vec<Entry> {
    let entry = |folder: &Path, trustee: &str, modify| Entry {
        folder: folder.to_path_buf(),
        trustee: trustee.to_string(),
        modify,
    };
    let mut all = vec![entry(run.run_folder, user, false), entry(run.cargo_home, user, false)];
    let (temp, profile) = (run.run_folder.join("temp"), run.run_folder.join("profile"));
    let sid = format!("*{run_sid}");
    for folder in [run.step, run.build, &temp, &profile] {
        all.extend([entry(folder, user, true), entry(folder, &sid, true)]);
    }
    // The result file of a request lies here. The runner writes it as the gate user; the step runs under a
    // write-restricted token that needs the run SID too, so without that entry it cannot write its own result.
    all.push(entry(&run.run_folder.join("result"), user, true));
    all
}

/// The arguments that grant the entry of an account that has a name.
pub fn grant_args(entry: &Entry) -> [OsString; 3] {
    let rights = if entry.modify { "M" } else { "RX" };
    let grant = format!("{}:(OI)(CI){rights}", entry.trustee);
    [entry.folder.clone().into(), "/grant".into(), grant.into()]
}

/// The arguments that remove the granted entries of an account that has a name.
pub fn remove_args(entry: &Entry) -> [OsString; 3] {
    let trustee = entry.trustee.clone();
    [entry.folder.clone().into(), "/remove:g".into(), trustee.into()]
}

/// The arguments that save the access list of `folder` to the file `list`.
pub fn save_args(folder: &Path, list: &Path) -> [OsString; 3] {
    [folder.into(), "/save".into(), list.into()]
}

/// The arguments that restore a saved list; icacls wants the folder that holds the listed one.
pub fn restore_args(folder: &Path, list: &Path) -> Option<[OsString; 3]> {
    Some([folder.parent()?.into(), "/restore".into(), list.into()])
}

/// A saved list (a name line and an SDDL line) without the entries of `sid`, and with its modify entry when `add`.
/// `icacls /grant` refuses a SID that names no account, as a run's SID does, so its entry goes through such a list.
pub fn edit_list(saved: &str, sid: &str, add: bool) -> Option<String> {
    let mut lines = saved.trim_start_matches('\u{feff}').lines();
    let (name, sddl) = (lines.next()?, lines.next()?);
    let (head, aces) = sddl.split_at(sddl.find('(').unwrap_or(sddl.len()));
    let own = format!(";;;{sid})");
    let kept: String = aces.split_inclusive(')').filter(|ace| !ace.ends_with(&own)).collect();
    let added = if add {
        format!("(A;OICI;0x1301bf;;;{sid})")
    } else {
        String::new()
    };
    Some(format!("{name}\r\n{head}{added}{kept}\r\n"))
}

/// The entries added for one run; dropping it removes them.
///
/// Runs of one device can share folders (the project cargo home, a build folder), and removing the entries of one run
/// would take them from another. So the guard holds an exclusive lock on `grants.lock` in the parent folder of the run
/// folder from before the first grant until after the last removal: only one run at a time holds rights.
#[cfg(windows)]
#[derive(Debug)]
pub struct Grants {
    added: Vec<Entry>,
    /// A field is dropped after `drop` has run, so the lock outlives the removals.
    _lock: std::fs::File,
}

#[cfg(windows)]
impl Grants {
    /// Waits for the lock, then grants every entry of the run. A failure is an error, and what was already added is
    /// removed.
    pub fn new(run: &RunFolders<'_>, user: &str, run_sid: &str) -> std::io::Result<Self> {
        let no_parent = || std::io::Error::other("the run folder has no parent folder");
        let parent = run.run_folder.parent().ok_or_else(no_parent)?;
        let mut options = std::fs::File::options();
        options.read(true).write(true).create(true).truncate(false);
        let lock = options.open(parent.join("grants.lock"))?;
        lock.lock()?;
        let mut grants = Self {
            added: Vec::new(),
            _lock: lock,
        };
        for entry in entries(run, user, run_sid) {
            change(&entry, true)?;
            grants.added.push(entry);
        }
        Ok(grants)
    }
}

#[cfg(windows)]
impl Drop for Grants {
    fn drop(&mut self) {
        for entry in self.added.iter().rev() {
            if let Err(error) = change(entry, false) {
                kapel_journal::corelog::line(format_args!(
                    "rights not removed from {}: {error}",
                    entry.folder.display()
                ));
            }
        }
    }
}

#[cfg(windows)]
fn change(entry: &Entry, add: bool) -> std::io::Result<()> {
    let Some(sid) = entry.trustee.strip_prefix('*') else {
        return icacls(&if add { grant_args(entry) } else { remove_args(entry) });
    };
    let list = std::env::temp_dir().join(format!("kapel-grant-{sid}.sddl"));
    let changed = replace(&entry.folder, &list, sid, add);
    // The list may not exist when saving failed.
    let _ = std::fs::remove_file(&list);
    changed
}

#[cfg(windows)]
fn replace(folder: &Path, list: &Path, sid: &str, add: bool) -> std::io::Result<()> {
    let bad = || std::io::Error::other("the access list cannot be edited");
    icacls(&save_args(folder, list))?;
    let units: Vec<u16> = std::fs::read(list)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let saved = String::from_utf16(&units).map_err(|_| bad())?;
    let edited = edit_list(&saved, sid, add).ok_or_else(bad)?;
    let bytes: Vec<u8> = edited.encode_utf16().flat_map(u16::to_le_bytes).collect();
    std::fs::write(list, bytes)?;
    icacls(&restore_args(folder, list).ok_or_else(bad)?)
}

/// Runs `icacls.exe` of the system folder by its absolute path; any failure is an error.
#[cfg(windows)]
fn icacls(args: &[OsString]) -> std::io::Result<()> {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from);
    let root = root
        .filter(|root| root.is_absolute())
        .ok_or_else(|| std::io::Error::other("SystemRoot is not set"))?;
    let tool = root.join("System32").join("icacls.exe");
    let out = std::process::Command::new(tool).args(args).output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!("icacls.exe failed: {}", out.status)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "S-1-5-21-1801547884-1-2-3";

    fn run(root: &Path) -> [PathBuf; 4] {
        ["step", "build", "run", "cargo"].map(|name| root.join(name))
    }

    fn folders([step, build, run_folder, cargo_home]: &[PathBuf; 4]) -> RunFolders<'_> {
        RunFolders {
            step,
            build,
            run_folder,
            cargo_home,
        }
    }

    #[test]
    fn the_run_sid_writes_four_folders_and_only_the_user_reads_the_rest() {
        let paths = run(Path::new("w"));
        let all = entries(&folders(&paths), "gate", SID);
        let of = |trustee: &str, modify| {
            let found = all.iter().filter(|e| e.trustee == trustee && e.modify == modify);
            found.map(|e| e.folder.clone()).collect::<Vec<_>>()
        };
        let temp = paths[2].join("temp");
        let written = vec![paths[0].clone(), paths[1].clone(), temp, paths[2].join("profile")];
        assert_eq!(of(&format!("*{SID}"), true), written);
        let result = paths[2].join("result");
        assert_eq!(of("gate", true), [written, vec![result]].concat());
        assert_eq!(of("gate", false), vec![paths[2].clone(), paths[3].clone()]);
        assert_eq!(all.len(), 11);
    }

    #[test]
    fn the_argument_lists_are_exact() {
        let mut entry = Entry {
            folder: "w/step".into(),
            trustee: "gate".into(),
            modify: true,
        };
        assert_eq!(grant_args(&entry), ["w/step", "/grant", "gate:(OI)(CI)M"]);
        assert_eq!(remove_args(&entry), ["w/step", "/remove:g", "gate"]);
        entry.modify = false;
        assert_eq!(grant_args(&entry)[2], "gate:(OI)(CI)RX");
        let (folder, list) = (Path::new("w/step"), Path::new("list"));
        assert_eq!(save_args(folder, list), ["w/step", "/save", "list"]);
        let restore = ["w", "/restore", "list"].map(OsString::from);
        assert_eq!(restore_args(folder, list), Some(restore));
    }

    #[test]
    fn a_list_gains_and_loses_only_the_entry_of_the_sid() {
        let saved = "\u{feff}step\r\nD:AI(A;ID;FA;;;SY)\r\n";
        let with = format!("step\r\nD:AI(A;OICI;0x1301bf;;;{SID})(A;ID;FA;;;SY)\r\n");
        assert_eq!(edit_list(saved, SID, true), Some(with.clone()));
        assert_eq!(edit_list(&with, SID, false).as_deref(), Some(&saved[3..]));
        assert_eq!(edit_list("step", SID, true), None);
    }

    #[cfg(windows)]
    #[test]
    fn rights_are_granted_removed_and_rolled_back() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-wingrant-{}", std::process::id()));
        let paths = run(&root);
        for folder in &paths {
            std::fs::create_dir_all(folder)?;
        }
        for name in ["temp", "profile", "result"] {
            std::fs::create_dir_all(paths[2].join(name))?;
        }
        let file = paths[0].join("file");
        std::fs::write(&file, "x")?;
        let list = root.join("list");
        // The saved list is UTF-16 of ASCII text. Only its entries are returned: icacls may add the flag `AI` before them.
        let saved = |path: &Path| -> std::io::Result<String> {
            icacls(&save_args(path, &list))?;
            let ascii = std::fs::read(&list)?.into_iter().filter(|byte| *byte != 0);
            let text: String = ascii.map(char::from).collect();
            Ok(text
                .split_once('(')
                .map_or_else(String::new, |(_, aces)| aces.to_string()))
        };
        let holds = |path: &Path| saved(path).map(|aces| aces.contains(SID));
        // Any account that exists serves as the gate user: the one that runs the test.
        let user = std::env::var("USERNAME").map_err(std::io::Error::other)?;
        // Only the user gets an entry on the cargo home, so its list shows that entry.
        let before = saved(&paths[3])?;
        let lock = root.join("grants.lock");
        let grants = Grants::new(&folders(&paths), &user, SID)?;
        assert!(std::fs::File::open(&lock)?.try_lock().is_err());
        assert_ne!(saved(&paths[3])?, before);
        assert!(holds(&paths[0])? && holds(&file)? && !holds(&paths[3])?);
        drop(grants);
        assert!(std::fs::File::open(&lock)?.try_lock().is_ok());
        assert!(!holds(&paths[0])? && !holds(&file)?);
        assert_eq!(saved(&paths[3])?, before);
        let missing = root.join("missing");
        let broken = RunFolders {
            build: &missing,
            ..folders(&paths)
        };
        assert!(Grants::new(&broken, &user, SID).is_err());
        assert!(!holds(&paths[0])? && !holds(&file)?);
        assert_eq!(saved(&paths[3])?, before);
        std::fs::remove_dir_all(&root)
    }
}
