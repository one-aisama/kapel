//! A file written to and removed from an ssh device (R-005, R-061).

use std::time::Duration;

use kapel_device::{Os, linux_script, quote_sh, run};

use crate::remoteclone::RemoteRepo;

/// How long the writing or the removal of a file on the device may take.
const LIMIT: Duration = Duration::from_secs(600);

/// `path` as the inside of a PowerShell single-quoted string within a cmd double-quoted word.
fn windows_path(remote: &RemoteRepo, path: &str) -> Result<String, String> {
    // cmd reads the first four inside double quotes; PowerShell takes the curly marks for its single quote.
    if path.contains(['"', '%', '\r', '\n', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}']) {
        let id = remote.device.id.as_str();
        return Err(format!("a file path on the device {id} cannot be quoted"));
    }
    Ok(path.replace('\'', "''"))
}

fn powershell(script: &str) -> String {
    format!("powershell -NoProfile -Command \"$ErrorActionPreference = 'Stop'; {script}\"")
}

/// Runs `command` on the device with `input` on its stdin; `what` names it in a failure.
/// A failure does not hold what the device printed: that may name the address, the user or the key.
fn send(remote: &RemoteRepo, what: &str, command: &str, input: &[u8]) -> Result<(), String> {
    let output = run(&remote.device.target, command, input, LIMIT).map_err(|error| error.to_string())?;
    if output.code == 0 {
        return Ok(());
    }
    let (id, code) = (remote.device.id.as_str(), output.code);
    Err(format!("{what} on the device {id} failed with exit code {code}"))
}

/// Writes `bytes` unchanged into the file `path` on the device; its folder must exist.
pub fn put(remote: &RemoteRepo, path: &str, bytes: &[u8]) -> Result<(), String> {
    let command = if remote.os == Os::Windows {
        let path = windows_path(remote, path)?;
        powershell(&format!(
            "$f = [System.IO.File]::Create('{path}'); [Console]::OpenStandardInput().CopyTo($f); $f.Dispose()"
        ))
    } else {
        linux_script(&format!("cat > {}", quote_sh(path)))
    };
    send(remote, "writing a file", &command, bytes)
}

/// The exit code the read command ends with when the file does not exist.
const MISSING: i32 = 44;

/// Reads the file `path` on the device unchanged; a missing file is `None`.
pub fn get(remote: &RemoteRepo, path: &str) -> Result<Option<Vec<u8>>, String> {
    let command = if remote.os == Os::Windows {
        let path = windows_path(remote, path)?;
        powershell(&format!(
            "if (-not (Test-Path -LiteralPath '{path}')) {{ exit {MISSING} }}; \
             $b = [System.IO.File]::ReadAllBytes('{path}'); \
             $o = [Console]::OpenStandardOutput(); $o.Write($b, 0, $b.Length); $o.Flush()"
        ))
    } else {
        let path = quote_sh(path);
        linux_script(&format!("[ -e {path} ] || exit {MISSING}; cat {path}"))
    };
    let output = run(&remote.device.target, &command, b"", LIMIT).map_err(|error| error.to_string())?;
    match output.code {
        0 => Ok(Some(output.stdout)),
        MISSING => Ok(None),
        code => {
            let id = remote.device.id.as_str();
            Err(format!(
                "reading a file on the device {id} failed with exit code {code}"
            ))
        }
    }
}

/// Removes the file `path` on the device; a missing file is fine.
pub fn remove(remote: &RemoteRepo, path: &str) -> Result<(), String> {
    let command = if remote.os == Os::Windows {
        let path = windows_path(remote, path)?;
        powershell(&format!(
            "if (Test-Path -LiteralPath '{path}') {{ Remove-Item -LiteralPath '{path}' -Force }}"
        ))
    } else {
        linux_script(&format!("rm -f -- {}", quote_sh(path)))
    };
    send(remote, "removing a file", &command, b"")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const BYTES: &[u8] = b"a\0b\r\nc\n\xff";

    #[test]
    fn linux_writes_the_bytes_unchanged_and_removes_the_file() -> Outcome {
        let fixture = Fixture::new("file", LOCAL_SH);
        let remote = fixture.remote();
        let file = fixture.0.join("it's a $HOME file");
        let path = file.display().to_string();
        put(&remote, &path, BYTES)?;
        assert_eq!(std::fs::read(&file)?, BYTES);
        remove(&remote, &path)?;
        assert!(!file.exists());
        assert_eq!(remove(&remote, &path), Ok(()));
        Ok(())
    }

    #[test]
    fn linux_reads_the_bytes_unchanged_and_a_missing_file_is_none() -> Outcome {
        let fixture = Fixture::new("file-get", LOCAL_SH);
        let remote = fixture.remote();
        let file = fixture.0.join("it's a $HOME file");
        std::fs::write(&file, BYTES)?;
        let path = file.display().to_string();
        assert_eq!(get(&remote, &path), Ok(Some(BYTES.to_vec())));
        assert_eq!(get(&remote, &fixture.0.join("none").display().to_string()), Ok(None));
        let failed = Fixture::new("file-get-failed", "echo secret >&2; exit 5");
        let expected = Err("reading a file on the device dev-a failed with exit code 5".to_string());
        assert_eq!(get(&failed.remote(), "f"), expected);
        Ok(())
    }

    #[test]
    fn the_windows_commands_have_literal_paths_and_an_unquotable_path_is_refused() -> Outcome {
        let seen = r#"for last; do :; done; printf '%s' "$last" > "$0.seen"; cat > "$0.in""#;
        let fixture = Fixture::new("file-windows", seen);
        let mut remote = fixture.remote();
        remote.os = Os::Windows;
        let start = "powershell -NoProfile -Command \"$ErrorActionPreference = 'Stop'; ";
        put(&remote, "C:/it's", BYTES)?;
        let command = std::fs::read_to_string(fixture.0.join("ssh.seen"))?;
        let copy = "$f = [System.IO.File]::Create('C:/it''s'); [Console]::OpenStandardInput().CopyTo($f); $f.Dispose()";
        assert_eq!(command, format!("{start}{copy}\""));
        assert_eq!(std::fs::read(fixture.0.join("ssh.in"))?, BYTES);
        remove(&remote, "C:/it's")?;
        let command = std::fs::read_to_string(fixture.0.join("ssh.seen"))?;
        let gone = "if (Test-Path -LiteralPath 'C:/it''s') { Remove-Item -LiteralPath 'C:/it''s' -Force }";
        assert_eq!(command, format!("{start}{gone}\""));
        let refused = Err("a file path on the device dev-a cannot be quoted".to_string());
        for bad in [
            "a\"b",
            "a%b",
            "a\rb",
            "a\nb",
            "a\u{2018}b",
            "a\u{2019}b",
            "a\u{201a}b",
            "a\u{201b}b",
        ] {
            assert_eq!(put(&remote, bad, b""), refused, "{bad:?}");
            assert_eq!(remove(&remote, bad), refused, "{bad:?}");
            assert_eq!(
                get(&remote, bad),
                Err("a file path on the device dev-a cannot be quoted".to_string()),
                "{bad:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn an_unreachable_device_and_a_failed_command_are_errors() {
        let lost = Fixture::new("file-lost", "echo 'no route' >&2; exit 255");
        let unreachable = Err("the device is unreachable: no route".to_string());
        assert_eq!(put(&lost.remote(), "f", b"x"), unreachable);
        assert_eq!(remove(&lost.remote(), "f"), unreachable);
        let failed = Fixture::new("file-failed", "exit 5");
        let expected = Err("writing a file on the device dev-a failed with exit code 5".to_string());
        assert_eq!(put(&failed.remote(), "f", b"x"), expected);
    }
}
