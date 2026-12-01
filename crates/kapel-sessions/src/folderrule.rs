//! Folder rule: the working folder of a restricted session holds no write root of its own (R-057).

use crate::writeguard::check_write_on;
use kapel_device::card::Os;
use std::path::{Path, PathBuf};

/// A working folder that is outside every write root and contains one.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the working folder {folder} holds the write root {root}: give the session a folder of its own")]
pub struct RootInFolder {
    pub folder: PathBuf,
    pub root: PathBuf,
}

/// Passes a folder that is a write root or inside one, or that contains no write root,
/// read by the rules of the OS of the session's device.
pub fn check_folder_on(os: Os, folder: &Path, roots: &[PathBuf]) -> Result<(), RootInFolder> {
    if check_write_on(os, folder, roots).is_ok() {
        return Ok(());
    }
    let own = [folder.to_path_buf()];
    match roots.iter().find(|root| check_write_on(os, root, &own).is_ok()) {
        Some(root) => Err(RootInFolder {
            folder: folder.to_path_buf(),
            root: root.clone(),
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(os: Os, folder: &str, roots: &[&str]) -> Result<(), RootInFolder> {
        let roots: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
        check_folder_on(os, Path::new(folder), &roots)
    }

    fn refusal(folder: &str, root: &str) -> Result<(), RootInFolder> {
        Err(RootInFolder {
            folder: folder.into(),
            root: root.into(),
        })
    }

    #[test]
    fn folder_that_is_a_root_or_inside_one_passes() {
        assert_eq!(check(Os::Linux, "/p/wt", &["/p/wt"]), Ok(()));
        assert_eq!(check(Os::Linux, "/p/wt/src", &["/p/wt"]), Ok(()));
        assert_eq!(check(Os::Linux, "/p", &["/p/wt", "/p"]), Ok(()));
    }

    #[test]
    fn separate_folder_sibling_prefix_and_no_roots_pass() {
        assert_eq!(check(Os::Linux, "/own", &["/p/wt"]), Ok(()));
        assert_eq!(check(Os::Linux, "/p/wt", &["/p/wt-2"]), Ok(()));
        assert_eq!(check(Os::Linux, "/p", &[]), Ok(()));
    }

    #[test]
    fn root_below_the_folder_is_refused_for_every_os() {
        for os in [Os::Linux, Os::Macos] {
            let got = check(os, "/p", &["/other", "/p/wt", "/p/wt-2"]);
            assert_eq!(got, refusal("/p", "/p/wt"));
            assert_eq!(check(os, "/p", &["/P/wt"]), Ok(()));
        }
        let got = check(Os::Windows, r"C:\p", &[r"C:\p\wt"]);
        assert_eq!(got, refusal(r"C:\p", r"C:\p\wt"));
        let got = check(Os::Windows, r"C:\p", &[r"c:\P\wt"]);
        assert_eq!(got, refusal(r"C:\p", r"c:\P\wt"));
    }

    #[test]
    fn dot_dot_root_that_lands_below_the_folder_is_refused() {
        let got = check(Os::Linux, "/p", &["/other/../p/wt"]);
        assert_eq!(got, refusal("/p", "/other/../p/wt"));
    }

    #[test]
    fn reason_names_the_folder_and_the_root() {
        let got = check(Os::Linux, "/p", &["/p/wt"]).map_err(|e| e.to_string());
        let reason = "the working folder /p holds the write root /p/wt: give the session a folder of its own";
        assert_eq!(got, Err(reason.to_string()));
    }
}
