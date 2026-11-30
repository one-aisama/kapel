//! Windows access lists: restrict a file to the current user.

/// Gives the file at `path` exactly one access entry: full access for the current user, nothing inherited.
#[cfg(windows)]
pub fn restrict_to_user(path: &std::path::Path) -> std::io::Result<()> {
    let row = system_tool("whoami.exe", ["/user", "/fo", "csv", "/nh"])?;
    let sid = parse_sid(&row).ok_or_else(|| std::io::Error::other("whoami.exe gave no SID"))?;
    // `/inheritance:r` keeps explicit entries of others; `/reset` first leaves only inherited ones, which it removes.
    system_tool("icacls.exe", [path.as_os_str(), "/reset".as_ref()])?;
    let grant = format!("*{sid}:F");
    let args = [
        path.as_os_str(),
        "/inheritance:r".as_ref(),
        "/grant:r".as_ref(),
        grant.as_ref(),
    ];
    system_tool("icacls.exe", args).map(drop)
}

/// Runs a tool of `%SystemRoot%\System32` by its absolute path and returns its output; any failure is an error.
#[cfg(windows)]
fn system_tool(tool: &str, args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>) -> std::io::Result<String> {
    let root = std::env::var_os("SystemRoot").map(std::path::PathBuf::from);
    let root = root
        .filter(|r| r.is_absolute())
        .ok_or_else(|| std::io::Error::other("SystemRoot is not set"))?;
    let out = std::process::Command::new(root.join("System32").join(tool))
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!("{tool} failed: {}", out.status)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The SID in the row of `whoami.exe /user /fo csv /nh`: the last quoted field.
#[cfg(any(windows, test))]
fn parse_sid(row: &str) -> Option<&str> {
    let (_, sid) = row.trim().strip_suffix('"')?.rsplit_once(",\"")?;
    let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    sid.strip_prefix("S-1-")?.split('-').all(number).then_some(sid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whoami_row_gives_a_sid() {
        let row = "\"host\\user\",\"S-1-5-21-10-20-30-1001\"\r\n";
        assert_eq!(parse_sid(row), Some("S-1-5-21-10-20-30-1001"));
        for bad in [
            "",
            "S-1-5-18",
            "\"user\",\"\"",
            "\"user\",\"S-1-\"",
            "\"user\",\"S-1-5-x\"",
            "\"user\",\"S-1-5 /T\"",
        ] {
            assert_eq!(parse_sid(bad), None, "{bad}");
        }
    }

    /// Tests of the real access lists, on ordinary files.
    #[cfg(windows)]
    mod windows {
        use super::*;
        use crate::core::TmpDir;
        use std::io;
        use std::path::{Path, PathBuf};

        type R = io::Result<()>;

        fn file(name: &str) -> io::Result<(TmpDir, PathBuf)> {
            let dir = TmpDir::new("acl", name)?;
            let path = dir.join("f");
            std::fs::write(&path, "data")?;
            Ok((dir, path))
        }

        fn icacls(path: &Path, flag: &str, value: &str) -> R {
            let args = [path.as_os_str(), flag.as_ref(), value.as_ref()];
            system_tool("icacls.exe", args).map(drop)
        }

        /// The entries `icacls <path>` lists: the lines before the first empty one, without the path.
        fn entries(path: &Path) -> io::Result<Vec<String>> {
            let out = system_tool("icacls.exe", [path])?;
            let name = path.display().to_string();
            let listed = out.lines().take_while(|line| !line.trim().is_empty());
            Ok(listed
                .map(|line| line.strip_prefix(&name).unwrap_or(line).trim().to_lowercase())
                .collect())
        }

        /// The only entry that must be left: full access of the current user, by the name `whoami` gives.
        fn own_entry() -> io::Result<String> {
            let row = system_tool("whoami.exe", ["/user", "/fo", "csv", "/nh"])?;
            let user = row.trim().trim_start_matches('"').split('"').next();
            Ok(format!("{}:(f)", user.unwrap_or_default()).to_lowercase())
        }

        #[test]
        fn one_entry_is_left_and_the_file_can_be_read() -> R {
            let (_dir, path) = file("one")?;
            restrict_to_user(&path)?;
            assert_eq!(entries(&path)?, [own_entry()?]);
            assert_eq!(std::fs::read_to_string(&path)?, "data");
            Ok(())
        }

        /// A shared folder may hand the file explicit entries too; here Everyone gets one.
        #[test]
        fn an_explicit_entry_of_others_is_dropped() -> R {
            let (_dir, path) = file("explicit")?;
            restrict_to_user(&path)?;
            icacls(&path, "/grant", "*S-1-1-0:F")?;
            assert_eq!(entries(&path)?.len(), 2);
            restrict_to_user(&path)?;
            assert_eq!(entries(&path)?, [own_entry()?]);
            Ok(())
        }

        #[test]
        fn a_denied_user_cannot_open_the_file() -> R {
            let (_dir, path) = file("deny")?;
            restrict_to_user(&path)?;
            let row = system_tool("whoami.exe", ["/user", "/fo", "csv", "/nh"])?;
            let sid = parse_sid(&row).ok_or_else(|| io::Error::other("no SID"))?;
            icacls(&path, "/deny", &format!("*{sid}:(R)"))?;
            let opened = std::fs::File::open(&path).map(drop).map_err(|e| e.kind());
            // Lift the deny entry before the assert, so that the folder can be removed.
            system_tool("icacls.exe", [path.as_os_str(), "/reset".as_ref()])?;
            assert_eq!(opened, Err(io::ErrorKind::PermissionDenied));
            Ok(())
        }
    }
}
