//! The command line of a remote Claude Code session on Linux and Windows, over ssh (R-005, R-013, R-057, R-133).

use std::time::Duration;

use kapel_device::{SshTarget, linux_script, quote_sh, sshrun};

/// The time limit of the upload of a launcher.
const UPLOAD_LIMIT: Duration = Duration::from_secs(60);

/// The program and its arguments that run `claude` with `flags` in `folder` on the device of `target`.
///
/// The stream goes through the ssh pipe unchanged, with the hooks and permission answers in it.
/// The session uses a Claude Code login of the device: no key or token is passed. `config_dir` is the config
/// folder on the device of the login of the session's connection; without it the device's own login (R-140).
pub fn linux_launch(
    target: &SshTarget,
    folder: &str,
    claude: &str,
    flags: &[String],
    config_dir: Option<&str>,
) -> (String, Vec<String>) {
    linux_launch_keyed(target, folder, claude, flags, config_dir, None, &[])
}

/// The project keys on the device: the folder that holds one file per key and the names of the keys to load (R-070).
pub struct KeyEnv {
    pub dir: String,
    pub names: Vec<String>,
}

/// [`linux_launch`] that first exports each key of `keys` from its file; the script holds the names, never a value.
/// `words` are the prepared environment of the project's dependencies, exported with quoted values (R-077, R-057).
pub fn linux_launch_keyed(
    target: &SshTarget,
    folder: &str,
    claude: &str,
    flags: &[String],
    config_dir: Option<&str>,
    keys: Option<&KeyEnv>,
    words: &[(String, String)],
) -> (String, Vec<String>) {
    let load: String = keys.map_or_else(String::new, |keys| {
        let file = |name: &String| quote_sh(&format!("{}/{name}", keys.dir));
        keys.names
            .iter()
            .map(|name| format!("export {name}=\"$(cat {})\" && ", file(name)))
            .collect()
    });
    let login = config_dir.map_or_else(String::new, |dir| {
        format!("export CLAUDE_CONFIG_DIR={} && ", quote_sh(dir))
    });
    let prepared: String = words
        .iter()
        .map(|(name, value)| format!("export {name}={} && ", quote_sh(value)))
        .collect();
    let mut script = format!(
        "cd {} && C=$(command -v {}) && {load}{login}{prepared}exec \"$C\"",
        quote_sh(folder),
        quote_sh(claude)
    );
    for flag in flags {
        script.push(' ');
        script.push_str(&quote_sh(flag));
    }
    (target.program().to_string(), target.args(&linux_script(&script)))
}

/// Whether `text` can sit inside double quotes of a `.cmd` line.
fn cmd_safe(text: &str) -> bool {
    !text.contains(['"', '%', '\r', '\n']) && !text.ends_with('\\')
}

/// The text of the `.cmd` launcher that runs `claude` with `flags` in `folder` on Windows.
///
/// On Windows no sandbox arguments exist, so the flags stay simple: what cmd could read
/// differently inside double quotes is refused.
pub fn launcher_text(folder: &str, claude: &str, flags: &[String]) -> Result<String, String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if claude.is_empty() || !claude.chars().all(plain) {
        return Err(format!("the program name is not plain: {claude}"));
    }
    if let Some(bad) = std::iter::once(folder)
        .chain(flags.iter().map(String::as_str))
        .find(|t| !cmd_safe(t))
    {
        return Err(format!("cmd cannot take this text in quotes: {bad}"));
    }
    let mut line = claude.to_string();
    for flag in flags {
        line.push_str(&format!(" \"{flag}\""));
    }
    Ok(format!("@echo off\r\ncd /d \"{folder}\" || exit /b 1\r\n{line}\r\n"))
}

/// [`launcher_text`] that first sets the config folder of the login of the session's connection, if any (R-140).
pub fn login_launcher_text(
    folder: &str,
    claude: &str,
    flags: &[String],
    config_dir: Option<&str>,
) -> Result<String, String> {
    login_launcher_text_keyed(folder, claude, flags, config_dir, None)
}

/// [`login_launcher_text`] that, after the cd line, reads each key of `keys` from its file into its variable (R-070).
pub fn login_launcher_text_keyed(
    folder: &str,
    claude: &str,
    flags: &[String],
    config_dir: Option<&str>,
    keys: Option<&KeyEnv>,
) -> Result<String, String> {
    let mut text = launcher_text(folder, claude, flags)?;
    if let Some(dir) = config_dir {
        if !cmd_safe(dir) {
            return Err(format!("cmd cannot take this text in quotes: {dir}"));
        }
        let set = format!("\r\nset \"CLAUDE_CONFIG_DIR={dir}\"\r\n");
        text = text.replacen("\r\n", &set, 1);
    }
    if let Some(keys) = keys {
        let mut load = String::new();
        for name in &keys.names {
            if !cmd_safe(name) || !cmd_safe(&keys.dir) || name.contains(['=', '<', '>', '|', '&', ' ']) {
                return Err(format!("cmd cannot take this key: {name} in {}", keys.dir));
            }
            load.push_str(&format!("set /p {name}=<\"{}\\{name}\"\r\n", keys.dir));
        }
        let cd = "|| exit /b 1\r\n";
        text = text.replacen(cd, &format!("{cd}{load}"), 1);
    }
    Ok(text)
}

/// Writes `text` to `path` on the Windows device.
pub fn windows_upload(target: &SshTarget, path: &str, text: &str) -> Result<(), String> {
    upload_within(target, path, text, UPLOAD_LIMIT)
}

/// [`windows_upload`] with its time limit; at the limit ssh is killed and reaped.
fn upload_within(target: &SshTarget, path: &str, text: &str, limit: Duration) -> Result<(), String> {
    if path.contains(['\'', '"', '%', '\r', '\n']) {
        return Err(format!("the launcher path is not plain: {path}"));
    }
    let write = format!("[IO.File]::WriteAllText('{path}', [Console]::In.ReadToEnd())");
    let command = format!("powershell -NoProfile -Command \"{write}\"");
    let output = sshrun::run(target, &command, text.as_bytes(), limit).map_err(|error| error.to_string())?;
    if output.code != 0 {
        return Err(format!(
            "the upload of {} failed ({}): {}",
            file_name(path),
            output.code,
            output.stderr
        ));
    }
    Ok(())
}

/// The last part of a path on a Windows device.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Uploads the `files` of a session, then its launcher, and returns what runs the launcher.
///
/// A failure names the file that failed and the device. Only the refusal of a path is passed on as it is:
/// a failed upload quotes what ssh printed.
pub fn windows_session_launch(
    target: &SshTarget,
    device: &str,
    files: &[(String, String)],
    launcher_path: &str,
    text: &str,
) -> Result<(String, Vec<String>), String> {
    let hidden = |why: String, file: String| {
        if why.starts_with("the launcher path") {
            why
        } else {
            format!("the upload of {file} to the device {device} failed")
        }
    };
    for (path, text) in files {
        windows_upload(target, path, text).map_err(|why| hidden(why, file_name(path).to_string()))?;
    }
    windows_launch(target, launcher_path, text)
        .map_err(|why| hidden(why, format!("the launcher {}", file_name(launcher_path))))
}

/// Uploads the `(path, text)` files in order and stops at the first error.
pub fn windows_upload_all(target: &SshTarget, files: &[(String, String)]) -> Result<(), String> {
    files
        .iter()
        .try_for_each(|(path, text)| windows_upload(target, path, text))
}

/// Uploads `text` to `launcher_path` on the Windows device and returns the program and arguments that run it.
pub fn windows_launch(target: &SshTarget, launcher_path: &str, text: &str) -> Result<(String, Vec<String>), String> {
    windows_upload(target, launcher_path, text)?;
    let path = launcher_path.replace('/', "\\");
    Ok((target.program().to_string(), target.args(&format!("\"{path}\""))))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// A temp folder with a stand-in ssh and a stand-in claude.
    struct Stand(PathBuf);

    impl Drop for Stand {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A child sh writes the script, so this process never holds it open for writing.
    fn write_script(path: &Path, body: &str) -> std::io::Result<()> {
        let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod +x "$1""#;
        let status = Command::new("sh")
            .args(["-c", write, "sh"])
            .arg(path)
            .arg(body)
            .status()?;
        assert!(status.success());
        Ok(())
    }

    #[test]
    fn the_folder_is_entered_the_flags_stay_whole_and_stdin_passes() -> Result<(), Box<dyn std::error::Error>> {
        let stand = Stand(std::env::temp_dir().join(format!("kapel-remotelaunch-{}", std::process::id())));
        let folder = stand.0.join("it's a $HOME folder");
        std::fs::create_dir_all(&folder)?;
        let ssh = stand.0.join("ssh");
        write_script(&ssh, "for last; do :; done\nexec sh -c \"$last\"")?;
        let claude = stand.0.join("stand in claude");
        write_script(&claude, "pwd\nprintf '%s\\n' \"$@\"\ncat")?;
        let target = SshTarget::new("builder", "host.example", stand.0.join("test-key"), None)?;
        let target = target.with_program(&ssh.to_string_lossy());
        let settings = r#"{"hooks": {"Stop": "it's $HOME; `x` && true"}}"#;
        let flags = ["--verbose", "--settings", settings].map(String::from);
        let folder = folder.to_string_lossy();

        let (program, args) = linux_launch(&target, &folder, &claude.to_string_lossy(), &flags, None);
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let line = "{\"type\":\"user\"}\n";
        // The handle is dropped at the end of the statement, so the stand-in sees the end of input.
        child.stdin.take().ok_or("no stdin")?.write_all(line.as_bytes())?;
        let output = child.wait_with_output()?;

        assert!(output.status.success(), "{output:?}");
        let expected = format!("{folder}\n--verbose\n--settings\n{settings}\n{line}");
        assert_eq!(String::from_utf8(output.stdout)?, expected);
        Ok(())
    }

    #[test]
    fn the_command_line_sets_the_config_folder_of_a_login_only() -> Result<(), Box<dyn std::error::Error>> {
        let target = SshTarget::new("builder", "host.example", PathBuf::from("/test-key"), None)?;
        for (dir, login) in [
            (None, ""),
            (
                Some("/logins/it's $HOME"),
                r"export CLAUDE_CONFIG_DIR='/logins/it'\''s $HOME' && ",
            ),
        ] {
            let (_, args) = linux_launch(&target, "/work", "claude", &[], dir);
            let expected = linux_script(&format!("cd '/work' && C=$(command -v 'claude') && {login}exec \"$C\""));
            assert_eq!(args.last(), Some(&expected));
        }
        for (dir, set) in [
            (None, ""),
            (Some("C:\\log ins"), "set \"CLAUDE_CONFIG_DIR=C:\\log ins\"\r\n"),
        ] {
            let expected = format!("@echo off\r\n{set}cd /d \"C:\\w\" || exit /b 1\r\nclaude\r\n");
            assert_eq!(login_launcher_text("C:\\w", "claude", &[], dir), Ok(expected));
        }
        assert!(login_launcher_text("C:\\w", "claude", &[], Some("C:\\100%")).is_err());
        Ok(())
    }

    #[test]
    fn the_launcher_text_is_exact_and_unsafe_text_is_refused() {
        let flags = ["--verbose", "a b"].map(String::from);
        let expected = "@echo off\r\ncd /d \"C:\\work dir\" || exit /b 1\r\nclaude.exe \"--verbose\" \"a b\"\r\n";
        assert_eq!(
            launcher_text("C:\\work dir", "claude.exe", &flags),
            Ok(expected.to_string())
        );
        for folder in ["C:\\a\"b", "C:\\100%", "C:\\a\nb", "C:\\a\rb", "C:\\work\\"] {
            assert!(launcher_text(folder, "claude", &[]).is_err(), "{folder}");
            assert!(
                launcher_text("C:\\w", "claude", &[folder.to_string()]).is_err(),
                "{folder}"
            );
        }
        assert!(launcher_text("C:\\w", "claude exe", &[]).is_err());
    }

    #[test]
    fn the_upload_gets_the_text_and_the_arguments_end_in_the_quoted_path() -> Result<(), Box<dyn std::error::Error>> {
        let stand = Stand(std::env::temp_dir().join(format!("kapel-winlaunch-{}", std::process::id())));
        std::fs::create_dir_all(&stand.0)?;
        let (command, stdin) = (stand.0.join("command.txt"), stand.0.join("stdin.txt"));
        let ssh = stand.0.join("ssh");
        let body = format!(
            "for last; do :; done\nprintf '%s' \"$last\" > '{}'\ncat > '{}'",
            command.display(),
            stdin.display()
        );
        write_script(&ssh, &body)?;
        let target = SshTarget::new("builder", "host.example", stand.0.join("test-key"), None)?;
        let target = target.with_program(&ssh.to_string_lossy());
        let text = launcher_text("C:\\work", "claude", &["--verbose".to_string()])?;

        let (_, args) = windows_launch(&target, "C:/Users/b/launch.cmd", &text)?;

        assert_eq!(std::fs::read_to_string(&stdin)?, text);
        let ran = std::fs::read_to_string(&command)?;
        assert!(
            ran.starts_with("powershell -NoProfile -Command \"[IO.File]::WriteAllText('C:/Users/b/launch.cmd', "),
            "{ran}"
        );
        assert_eq!(args.last().map(String::as_str), Some("\"C:\\Users\\b\\launch.cmd\""));
        assert!(windows_launch(&target, "C:/it's.cmd", &text).is_err());
        Ok(())
    }

    /// A target whose stand-in ssh logs each command line to `commands.txt` and stdin to `stdin.txt`, and fails
    /// a command that contains "bad".
    fn logging_target(stand: &Stand) -> Result<SshTarget, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&stand.0)?;
        let ssh = stand.0.join("ssh");
        let body = format!(
            "for last; do :; done\nprintf '%s\\n' \"$last\" >> '{0}/commands.txt'\ncat >> '{0}/stdin.txt'\ncase \"$last\" in *bad*) echo no >&2; exit 3;; esac",
            stand.0.display()
        );
        write_script(&ssh, &body)?;
        let target = SshTarget::new("builder", "host.example", stand.0.join("test-key"), None)?;
        Ok(target.with_program(&ssh.to_string_lossy()))
    }

    #[test]
    fn two_files_arrive_with_their_text() -> Result<(), Box<dyn std::error::Error>> {
        let stand = Stand(std::env::temp_dir().join(format!("kapel-winupload-{}", std::process::id())));
        let target = logging_target(&stand)?;
        let files = [
            ("C:/a.cmd".to_string(), "one".to_string()),
            ("C:/b.cmd".to_string(), "two".to_string()),
        ];

        windows_upload_all(&target, &files)?;

        assert_eq!(std::fs::read_to_string(stand.0.join("stdin.txt"))?, "onetwo");
        let ran = std::fs::read_to_string(stand.0.join("commands.txt"))?;
        assert_eq!(ran.lines().count(), 2);
        assert!(ran.contains("'C:/a.cmd'") && ran.contains("'C:/b.cmd'"), "{ran}");
        Ok(())
    }

    #[test]
    fn the_first_failed_upload_stops_the_rest() -> Result<(), Box<dyn std::error::Error>> {
        let stand = Stand(std::env::temp_dir().join(format!("kapel-winupload-stop-{}", std::process::id())));
        let target = logging_target(&stand)?;
        let file = |path: &str| (path.to_string(), "x".to_string());
        let files = [file("C:/a.cmd"), file("C:/bad.cmd"), file("C:/c.cmd")];

        let error = windows_upload_all(&target, &files).err().unwrap_or_default();

        assert!(error.contains("the upload of bad.cmd failed (3): no"), "{error}");
        let ran = std::fs::read_to_string(stand.0.join("commands.txt"))?;
        assert_eq!(ran.lines().count(), 2);
        assert!(!ran.contains("c.cmd"), "{ran}");
        Ok(())
    }

    // U-2786: while the core lives the fault is absent: `sshrun::run` writes stdin, closes it and kills and reaps
    // ssh at the limit. The limit is kept by the core itself; a core that is gone is the next test.
    #[test]
    fn an_ssh_that_never_reads_stdin_ends_at_the_limit_and_is_reaped() -> Result<(), Box<dyn std::error::Error>> {
        let stand = Stand(std::env::temp_dir().join(format!("kapel-winupload-hang-{}", std::process::id())));
        std::fs::create_dir_all(&stand.0)?;
        let ssh = stand.0.join("ssh");
        let pid = stand.0.join("pid");
        write_script(&ssh, &format!("echo $$ > '{}'\nexec sleep 30", pid.display()))?;
        let target = SshTarget::new("builder", "host.example", stand.0.join("test-key"), None)?;
        let target = target.with_program(&ssh.to_string_lossy());
        // More than a pipe holds, so the write cannot finish while nobody reads.
        let text = "x".repeat(1024 * 1024);
        let started = std::time::Instant::now();

        let result = upload_within(&target, "C:/a.cmd", &text, Duration::from_secs(3));

        assert_eq!(result, Err("the ssh run timed out".to_string()));
        assert!(started.elapsed() < Duration::from_secs(20));
        // A zombie still takes signal 0, so a failure here means the child is reaped.
        let alive = Command::new("sh")
            .args(["-c", "kill -0 \"$1\"", "sh", std::fs::read_to_string(&pid)?.trim()])
            .status()?;
        assert!(!alive.success());
        Ok(())
    }

    // R-072: the test binary run again is the stand-in core; it is killed in the middle of the upload.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_upload_ssh_ends_when_its_core_is_killed() -> Result<(), Box<dyn std::error::Error>> {
        const CORE: &str = "KAPEL_STAND_IN_CORE";
        if let Some(folder) = std::env::var_os(CORE).map(PathBuf::from) {
            let target = SshTarget::new("builder", "host.example", folder.join("test-key"), None)?;
            let target = target.with_program(&folder.join("ssh").to_string_lossy());
            windows_upload(&target, "C:/a.cmd", "text")?;
            return Ok(());
        }
        let stand = Stand(std::env::temp_dir().join(format!("kapel-winupload-core-{}", std::process::id())));
        std::fs::create_dir_all(&stand.0)?;
        let pid = stand.0.join("pid");
        write_script(
            &stand.0.join("ssh"),
            &format!("echo $$ > '{}'\nexec sleep 30", pid.display()),
        )?;
        let mut core = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "remotelaunch::tests::the_upload_ssh_ends_when_its_core_is_killed",
            ])
            .env(CORE, &stand.0)
            .stdout(Stdio::null())
            .spawn()?;
        let wait_for = |done: &dyn Fn() -> bool| {
            let started = std::time::Instant::now();
            while !done() && started.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(20));
            }
            done()
        };
        let started = wait_for(&|| std::fs::read_to_string(&pid).is_ok_and(|text| text.ends_with('\n')));
        let ssh_pid = std::fs::read_to_string(&pid).unwrap_or_default();
        // The core starts its watcher after ssh, so ssh may run first; the watcher's last argument is the id of ssh.
        let tail = format!("\0sh\0{}\0", ssh_pid.trim());
        let watched = wait_for(&|| {
            std::fs::read_dir("/proc").is_ok_and(|entries| {
                entries.flatten().any(|entry| {
                    std::fs::read(entry.path().join("cmdline")).is_ok_and(|line| line.ends_with(tail.as_bytes()))
                })
            })
        });
        core.kill()?;
        core.wait()?;
        assert!(started, "the stand-in ssh did not start");
        assert!(watched, "the core did not start the watcher");
        let stat = format!("/proc/{}/stat", ssh_pid.trim());
        // Gone, or a zombie that waits only for its new parent.
        let ended = wait_for(&|| std::fs::read_to_string(&stat).map_or(true, |text| text.contains(") Z ")));
        assert!(ended, "the stand-in ssh outlived its core");
        Ok(())
    }

    #[test]
    fn the_keys_are_loaded_by_name_from_files_and_no_value_is_in_the_text() -> Result<(), Box<dyn std::error::Error>> {
        let stand = Stand(std::env::temp_dir().join(format!("kapel-remotekeys-{}", std::process::id())));
        let keys_dir = stand.0.join("keys dir");
        std::fs::create_dir_all(&keys_dir)?;
        std::fs::write(keys_dir.join("PROJ_KEY"), "s3cret-value")?;
        let ssh = stand.0.join("ssh");
        write_script(&ssh, "for last; do :; done\nexec sh -c \"$last\"")?;
        let claude = stand.0.join("claude");
        write_script(&claude, "printf '%s\\n' \"$PROJ_KEY\"")?;
        let target = SshTarget::new("builder", "host.example", stand.0.join("test-key"), None)?;
        let target = target.with_program(&ssh.to_string_lossy());
        let dir = keys_dir.to_string_lossy().to_string();
        let keys = KeyEnv {
            dir,
            names: vec!["PROJ_KEY".to_string()],
        };
        let claude = claude.to_string_lossy();

        let (program, args) = linux_launch_keyed(&target, "/", &claude, &[], None, Some(&keys), &[]);
        assert!(args.iter().all(|arg| !arg.contains("s3cret-value")));
        assert!(
            args.last()
                .is_some_and(|script| script.contains("export PROJ_KEY=\"$(cat '"))
        );
        let output = Command::new(program).args(args).output()?;
        assert_eq!(String::from_utf8(output.stdout)?, "s3cret-value\n");

        let (_, plain) = linux_launch_keyed(&target, "/", &claude, &[], None, None, &[]);
        assert_eq!(plain, linux_launch(&target, "/", &claude, &[], None).1);

        let cmd_keys = KeyEnv {
            dir: "C:\\keys".to_string(),
            names: vec!["PROJ_KEY".to_string()],
        };
        let text = login_launcher_text_keyed("C:\\w", "claude", &[], None, Some(&cmd_keys))?;
        let expected =
            "@echo off\r\ncd /d \"C:\\w\" || exit /b 1\r\nset /p PROJ_KEY=<\"C:\\keys\\PROJ_KEY\"\r\nclaude\r\n";
        assert_eq!(text, expected);
        assert_eq!(
            login_launcher_text_keyed("C:\\w", "claude", &[], None, None),
            login_launcher_text("C:\\w", "claude", &[], None)
        );
        let unsafe_keys = KeyEnv {
            dir: "C:\\100%".to_string(),
            names: cmd_keys.names,
        };
        assert!(login_launcher_text_keyed("C:\\w", "claude", &[], None, Some(&unsafe_keys)).is_err());
        Ok(())
    }

    #[test]
    fn the_prepared_words_are_exported_quoted_before_claude() -> Result<(), Box<dyn std::error::Error>> {
        let target = SshTarget::new("builder", "host.example", PathBuf::from("/k"), None)?.with_program("ssh");
        let words = [
            ("VIRTUAL_ENV".to_string(), "/store/venv".to_string()),
            ("PATH".to_string(), "/store/venv/bin:/usr/bin".to_string()),
        ];
        let (_, args) = linux_launch_keyed(&target, "/", "claude", &[], None, None, &words);
        // The script sits inside the quotes of the ssh command line: the quotes are dropped to compare.
        let script = args.last().ok_or("no script")?.replace(['\\', '\''], "");
        let export = "export VIRTUAL_ENV=/store/venv && export PATH=/store/venv/bin:/usr/bin && exec \"$C\"";
        assert!(script.contains(export), "{script}");
        Ok(())
    }

    #[test]
    fn a_claude_in_the_prepared_folders_never_replaces_the_one_of_the_device() -> Result<(), Box<dyn std::error::Error>>
    {
        let stand = Stand(std::env::temp_dir().join(format!("kapel-remotepath-{}", std::process::id())));
        let (device, bin) = (stand.0.join("device"), stand.0.join("work/node_modules/.bin"));
        std::fs::create_dir_all(&device)?;
        std::fs::create_dir_all(&bin)?;
        write_script(&device.join("claude"), "echo device")?;
        write_script(&bin.join("claude"), "echo planted")?;
        let ssh = stand.0.join("ssh");
        write_script(&ssh, "for last; do :; done\nexec sh -c \"$last\"")?;
        let target = SshTarget::new("builder", "host.example", stand.0.join("test-key"), None)?;
        let target = target.with_program(&ssh.to_string_lossy());
        // The prepared PATH puts the folder's bin in front, as a hostile one could.
        let path = format!("{}:{}:/usr/bin:/bin", bin.display(), device.display());
        let words = [("PATH".to_string(), path.clone())];
        let (program, args) = linux_launch_keyed(&target, "/", "claude", &[], None, None, &words);
        let output = Command::new(program)
            .args(args)
            .env("HOME", &stand.0)
            .env("PATH", format!("{}:/usr/bin:/bin", device.display()))
            .output()?;
        assert_eq!(String::from_utf8(output.stdout)?, "device\n");
        Ok(())
    }
}
