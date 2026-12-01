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

/// A copy of a Windows path as Windows reads it: `.` and `..` are applied first, then the trailing
/// dots and spaces of the names left are dropped, so no name disappears before a `..` removes it.
/// The drive or share and the leading separators stay. A verbatim path, which Windows neither trims
/// nor splits at `/`, is returned unchanged, and so is a path that is not UTF-8.
fn trimmed(path: &Path) -> PathBuf {
    let Some(text) = path.to_str().filter(|text| !text.starts_with(r"\\?\")) else {
        return path.to_path_buf();
    };
    // The pieces `..` never removes: leading separators, then the drive, or the server and share.
    let head = match text.as_bytes() {
        [b'/' | b'\\', b'/' | b'\\', ..] => 4,
        _ => 1,
    };
    let mut left: Vec<&str> = Vec::new();
    for piece in text.split_inclusive(['/', '\\']) {
        match piece.trim_end_matches(['/', '\\']) {
            _ if left.len() < head => left.push(piece),
            "" | "." => {}
            ".." if left.len() > head => {
                left.pop();
            }
            ".." => {}
            _ => left.push(piece),
        }
    }
    let pieces = left.into_iter().map(|piece| {
        let name = piece.trim_end_matches(['/', '\\']);
        let kept = match name {
            "." | ".." => name,
            other => other.trim_end_matches(['.', ' ']),
        };
        format!("{kept}{}", &piece[name.len()..])
    });
    pieces.collect::<String>().into()
}

/// Passes a folder that is a write root or inside one, or that contains no write root,
/// read by the rules of the OS of the session's device.
pub fn check_folder_on(os: Os, folder: &Path, roots: &[PathBuf]) -> Result<(), RootInFolder> {
    if check_write_on(os, folder, roots).is_ok() {
        return Ok(());
    }
    // Windows drops trailing dots and spaces, which the write guard refuses to match.
    // The usual macOS disks ignore letter case; only this refusing step may ignore it too.
    let seen = |path: &Path| match os {
        Os::Windows => trimmed(path),
        Os::Macos => path.as_os_str().to_ascii_lowercase().into(),
        Os::Linux => path.to_path_buf(),
    };
    let own = [seen(folder)];
    match roots.iter().find(|root| check_write_on(os, &seen(root), &own).is_ok()) {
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
        }
        assert_eq!(check(Os::Linux, "/p", &["/P/wt"]), Ok(()));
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
    fn root_in_another_letter_case_below_the_folder_is_refused_on_macos() {
        for root in ["/P/wt", "/other/../P/wt"] {
            assert_eq!(check(Os::Macos, "/p", &[root]), refusal("/p", root));
            assert_eq!(check(Os::Linux, "/p", &[root]), Ok(()));
        }
    }

    #[test]
    fn macos_folder_that_is_a_root_or_inside_one_as_written_passes() {
        assert_eq!(check(Os::Macos, "/P/wt", &["/P/wt"]), Ok(()));
        assert_eq!(check(Os::Macos, "/P/wt/src", &["/P/wt"]), Ok(()));
    }

    #[test]
    fn folder_with_a_trailing_dot_or_space_is_refused_only_on_windows() {
        for folder in [r"C:\p.", r"C:\p "] {
            let got = check(Os::Windows, folder, &[r"C:\p\wt"]);
            assert_eq!(got, refusal(folder, r"C:\p\wt"));
        }
        for folder in ["/p.", "/p "] {
            assert_eq!(check(Os::Linux, folder, &["/p/wt"]), Ok(()));
        }
    }

    #[test]
    fn root_with_a_trailing_dot_in_a_middle_name_is_refused_on_windows() {
        let got = check(Os::Windows, r"C:\p", &[r"C:\p\sub.\wt"]);
        assert_eq!(got, refusal(r"C:\p", r"C:\p\sub.\wt"));
        let got = check(Os::Windows, "C:/p/sub", &["C:/p/sub./wt"]);
        assert_eq!(got, refusal("C:/p/sub", "C:/p/sub./wt"));
        assert_eq!(check(Os::Linux, "/p/sub", &["/p/sub./wt"]), Ok(()));
    }

    #[test]
    fn dot_dot_cancels_a_name_of_dots_or_spaces_before_the_trim() {
        for folder in [
            r"C:\p\q\...\..\r",
            r"C:\p\q\  \..\r",
            r"C:\p\q\r\...",
            r"C:\p\q\r\...\x\..",
        ] {
            let got = check(Os::Windows, folder, &[r"C:\p\q\r\wt"]);
            assert_eq!(got, refusal(folder, r"C:\p\q\r\wt"));
        }
    }

    #[test]
    fn verbatim_folder_holding_a_verbatim_root_is_refused() {
        let got = check(Os::Windows, r"\\?\C:\p", &[r"\\?\C:\p\wt"]);
        assert_eq!(got, refusal(r"\\?\C:\p", r"\\?\C:\p\wt"));
    }

    #[test]
    fn verbatim_folder_with_a_slash_inside_a_name_is_not_split() {
        let got = check(Os::Windows, r"\\?\C:\q\x/..\..\p", &[r"\\?\C:\q\p\wt"]);
        assert_eq!(got, refusal(r"\\?\C:\q\x/..\..\p", r"\\?\C:\q\p\wt"));
    }

    #[test]
    fn separate_windows_folder_passes() {
        for folder in [r"C:\own", r"C:\own.", r"C:\p-2 "] {
            assert_eq!(check(Os::Windows, folder, &[r"C:\p\wt"]), Ok(()), "{folder}");
        }
    }

    #[test]
    fn reason_names_the_folder_and_the_root() {
        let got = check(Os::Linux, "/p", &["/p/wt"]).map_err(|e| e.to_string());
        let reason = "the working folder /p holds the write root /p/wt: give the session a folder of its own";
        assert_eq!(got, Err(reason.to_string()));
    }
}
