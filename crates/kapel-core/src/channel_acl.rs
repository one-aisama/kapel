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
pub(crate) fn system_tool(
    tool: &str,
    args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
) -> std::io::Result<String> {
    let out = system_command(tool)?.args(args).output()?;
    if !out.status.success() {
        return Err(std::io::Error::other(format!("{tool} failed: {}", out.status)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The command of a tool of `%SystemRoot%\System32`, so that no file of the same name elsewhere can run instead.
#[cfg(windows)]
fn system_command(tool: &str) -> std::io::Result<std::process::Command> {
    let root = std::env::var_os("SystemRoot").map(std::path::PathBuf::from);
    let root = root
        .filter(|r| r.is_absolute())
        .ok_or_else(|| std::io::Error::other("SystemRoot is not set"))?;
    Ok(std::process::Command::new(root.join("System32").join(tool)))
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

        /// The access entries of the file as SDDL, which names accounts by SID. `icacls /save` writes them to a
        /// UTF-16 file, so neither the console code page nor the user name (also part of the path) matters.
        fn entries(path: &Path) -> io::Result<Vec<String>> {
            let saved = path.with_extension("sddl");
            let args = [path.as_os_str(), "/save".as_ref(), saved.as_os_str()];
            system_tool("icacls.exe", args)?;
            let bytes = std::fs::read(&saved)?;
            let pairs = bytes.as_chunks::<2>().0.iter();
            let units: Vec<u16> = pairs.map(|pair| u16::from_le_bytes(*pair)).collect();
            // The first line is the file name, the second its security descriptor.
            let text = String::from_utf16(&units).map_err(io::Error::other)?;
            let sddl = text.lines().nth(1).ok_or_else(|| io::Error::other("no SDDL saved"))?;
            let listed = sddl.split('(').skip(1);
            Ok(listed
                .filter_map(|e| e.split_once(')'))
                .map(|e| e.0.to_owned())
                .collect())
        }

        fn own_sid() -> io::Result<String> {
            let row = system_tool("whoami.exe", ["/user", "/fo", "csv", "/nh"])?;
            let sid = parse_sid(&row).ok_or_else(|| io::Error::other("no SID"))?;
            Ok(sid.to_owned())
        }

        /// The only entry that must be left: allow, not inherited, full access, the current user.
        fn own_entry() -> io::Result<String> {
            let sid = own_sid()?;
            // SDDL writes the built-in Administrator account (RID 500) by its alias.
            let builtin = sid.starts_with("S-1-5-21-") && sid.ends_with("-500");
            let account = if builtin { "LA" } else { &sid };
            Ok(format!("A;;FA;;;{account}"))
        }

        #[test]
        fn a_system_tool_is_addressed_by_its_absolute_path_under_system32() -> R {
            let root = std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("no SystemRoot"))?;
            let system32 = Path::new(&root).join("System32");
            for tool in ["fsutil.exe", "icacls.exe", "whoami.exe"] {
                let command = system_command(tool)?;
                let program = Path::new(command.get_program());
                assert!(program.is_absolute(), "{tool}");
                assert_eq!(program, system32.join(tool));
                assert!(program.is_file(), "{tool}");
            }
            Ok(())
        }

        #[test]
        fn a_failing_system_tool_is_an_error() -> R {
            let (_dir, path) = file("failing")?;
            // An ordinary file has no reparse point to query.
            let args = ["reparsepoint".as_ref(), "query".as_ref(), path.as_os_str()];
            assert!(system_tool("fsutil.exe", args).is_err());
            Ok(())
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
            icacls(&path, "/deny", &format!("*{}:(R)", own_sid()?))?;
            let opened = std::fs::File::open(&path).map(drop).map_err(|e| e.kind());
            // Lift the deny entry before the assert, so that the folder can be removed.
            system_tool("icacls.exe", [path.as_os_str(), "/reset".as_ref()])?;
            assert_eq!(opened, Err(io::ErrorKind::PermissionDenied));
            Ok(())
        }
    }
}
