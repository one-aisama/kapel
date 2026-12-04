//! Access entries of one Windows gate run, as pure data and icacls arguments (R-077, R-133, R-053).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The folders of one run.
#[derive(Debug, Clone, Copy)]
pub struct RunFolders<'a> {
    pub step: &'a Path,
    pub build: &'a Path,
    /// Holds the runner copy and the folders `temp` and `profile`.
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
        assert_eq!(of("gate", true), written);
        assert_eq!(of(&format!("*{SID}"), true), written);
        assert_eq!(of("gate", false), vec![paths[2].clone(), paths[3].clone()]);
        assert_eq!(all.len(), 10);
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
}
