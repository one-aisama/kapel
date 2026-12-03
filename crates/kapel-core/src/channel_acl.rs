//! Windows access lists: restrict a file to the current user.

/// The variable in which the step runner names the synthetic SID of a sandboxed step's run.
#[cfg(windows)]
pub(crate) const STEP_SID_VAR: &str = "KAPEL_STEP_SID";

/// Gives the file at `path` full access for the current user and nothing inherited. The one other entry it may get is
/// that of the sandboxed step's run (`STEP_SID_VAR`): a write-restricted token could not write the file without it.
#[cfg(windows)]
pub fn restrict_to_user(path: &std::path::Path) -> std::io::Result<()> {
    let value = std::env::var(STEP_SID_VAR).ok();
    restrict(path, step_sid(value.as_deref()))
}

/// `restrict_to_user` with the step's SID, already accepted by `step_sid`, as a parameter.
#[cfg(windows)]
fn restrict(path: &std::path::Path, step: Option<&str>) -> std::io::Result<()> {
    let row = system_tool("whoami.exe", ["/user", "/fo", "csv", "/nh"])?;
    let sid = parse_sid(&row).ok_or_else(|| std::io::Error::other("whoami.exe gave no SID"))?;
    if let Some(step) = step {
        return replace_entries(path, &[sid, step]);
    }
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

/// Replaces the whole access list of `path` with full access for `sids`, nothing inherited, in one call.
/// `icacls /grant` refuses a SID that names no account (error 1332), as a step's synthetic SID does; `/restore`
/// takes it from a list in SDDL. The list is a new file in the user's temporary folder, so nobody else can edit it.
#[cfg(windows)]
fn replace_entries(path: &std::path::Path, sids: &[&str]) -> std::io::Result<()> {
    use std::io::Write;
    let path = std::path::absolute(path)?;
    let (Some(folder), Some(name)) = (path.parent(), path.file_name().and_then(std::ffi::OsStr::to_str)) else {
        return Err(std::io::Error::other("the path names no file in a folder"));
    };
    let entries: String = sids.iter().map(|sid| format!("(A;;FA;;;{sid})")).collect();
    let text = format!("{name}\r\nD:P{entries}\r\n");
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let unique = getrandom::u64().map_err(std::io::Error::other)?;
    let list = std::env::temp_dir().join(format!("kapel-acl-{unique:016x}.sddl"));
    let mut file = std::fs::File::create_new(&list)?;
    let written = file.write_all(&bytes);
    drop(file);
    let args = [folder.as_os_str(), "/restore".as_ref(), list.as_os_str()];
    let restored = written.and_then(|()| system_tool("icacls.exe", args).map(drop));
    let removed = std::fs::remove_file(&list);
    restored.and(removed)
}

/// `value` if it is a synthetic SID of a step's run: `S-1-5-21-1801547884-A-B-C` with A, B and C numbers that fit u32.
/// This shape cannot name Everyone, a group or a built-in account, so the variable cannot widen access to them.
#[cfg(any(windows, test))]
pub(crate) fn step_sid(value: Option<&str>) -> Option<&str> {
    let sid = value?;
    let parts = sid.strip_prefix("S-1-5-21-1801547884-")?.split('-');
    let number = |part: &str| part.bytes().all(|b| b.is_ascii_digit()) && part.parse::<u32>().is_ok();
    (parts.clone().count() == 3 && parts.clone().all(number)).then_some(sid)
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

    #[test]
    fn only_a_synthetic_step_sid_is_accepted() {
        for good in ["S-1-5-21-1801547884-1-2-3", "S-1-5-21-1801547884-0-4294967295-7"] {
            assert_eq!(step_sid(Some(good)), Some(good));
        }
        assert_eq!(step_sid(None), None);
        for bad in [
            "",
            "S-1-1-0",
            "S-1-5-18",
            "S-1-5-21-1801547885-1-2-3",
            "S-1-5-21-1801547884-1-2",
            "S-1-5-21-1801547884-1-2-3-4",
            "S-1-5-21-1801547884-1-2-3 ",
            "S-1-5-21-1801547884-1-2-3:F",
            "S-1-5-21-1801547884-1--3",
            "S-1-5-21-1801547884-1-2-",
            "S-1-5-21-1801547884-1-+2-3",
            "S-1-5-21-1801547884-1-2-4294967296",
        ] {
            assert_eq!(step_sid(Some(bad)), None, "{bad}");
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

        /// An entry that must be left: allow, not inherited, full access.
        fn full(account: &str) -> String {
            format!("A;;FA;;;{account}")
        }

        fn own_entry() -> io::Result<String> {
            let sid = own_sid()?;
            // SDDL writes the built-in Administrator account (RID 500) by its alias.
            let builtin = sid.starts_with("S-1-5-21-") && sid.ends_with("-500");
            let account = if builtin { "LA" } else { &sid };
            Ok(full(account))
        }

        /// The SID of the step's run, when these tests run inside the sandbox.
        fn run_sid() -> Option<String> {
            let value = std::env::var(STEP_SID_VAR).ok();
            step_sid(value.as_deref()).map(str::to_owned)
        }

        fn sorted(mut list: Vec<String>) -> Vec<String> {
            list.sort();
            list
        }

        /// What `restrict_to_user` must leave, sorted: the current user's entry and, inside the sandbox, the step's.
        fn expected() -> io::Result<Vec<String>> {
            let step = run_sid().map(|sid| full(&sid));
            Ok(sorted(std::iter::once(own_entry()?).chain(step).collect()))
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
            assert_eq!(sorted(entries(&path)?), expected()?);
            assert_eq!(std::fs::read_to_string(&path)?, "data");
            Ok(())
        }

        /// A shared folder may hand the file explicit entries too; here Everyone gets one.
        #[test]
        fn an_explicit_entry_of_others_is_dropped() -> R {
            let (_dir, path) = file("explicit")?;
            restrict_to_user(&path)?;
            icacls(&path, "/grant", "*S-1-1-0:F")?;
            assert_eq!(entries(&path)?.len(), expected()?.len() + 1);
            restrict_to_user(&path)?;
            assert_eq!(sorted(entries(&path)?), expected()?);
            Ok(())
        }

        #[test]
        fn a_step_sid_is_granted_next_to_the_user() -> R {
            let (_dir, path) = file("step")?;
            // Inside the sandbox only the run's own SID lets the step write, so it serves as the sample there.
            let sample = run_sid().unwrap_or_else(|| "S-1-5-21-1801547884-1-2-3".to_owned());
            restrict(&path, Some(&sample))?;
            assert_eq!(sorted(entries(&path)?), sorted(vec![own_entry()?, full(&sample)]));
            std::fs::write(&path, "more")?;
            assert_eq!(std::fs::read_to_string(&path)?, "more");
            Ok(())
        }

        /// A step's SID takes another way to the list than the user alone; it drops explicit entries of others too.
        #[test]
        fn an_explicit_entry_of_others_is_dropped_with_a_step_sid() -> R {
            let (_dir, path) = file("explicit-step")?;
            let sample = run_sid().unwrap_or_else(|| "S-1-5-21-1801547884-1-2-3".to_owned());
            icacls(&path, "/grant", "*S-1-1-0:F")?;
            restrict(&path, Some(&sample))?;
            assert_eq!(sorted(entries(&path)?), sorted(vec![own_entry()?, full(&sample)]));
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
