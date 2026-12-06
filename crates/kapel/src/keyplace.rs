//! Project keys placed as files on a Linux device, the value only on stdin (R-070, R-102).

use std::time::Duration;

use kapel_device::{Os, linux_script, quote_sh, run};

use crate::projectkeys::KeyValue;
use crate::remoteclone::RemoteRepo;

/// How long placing one key may take.
const LIMIT: Duration = Duration::from_secs(60);

/// The folder of the keys of the project on the device.
pub fn key_dir(remote: &RemoteRepo) -> String {
    format!("{}/{}.keys", remote.device.root, remote.project)
}

/// Places each key as the file `<key_dir>/<NAME>` with mode 600 in a folder of mode 700.
/// The command text holds the name only; the value travels on stdin and is in no error.
pub fn place_keys(remote: &RemoteRepo, values: &[KeyValue]) -> Result<Vec<String>, String> {
    if remote.os == Os::Windows {
        return Err("not here".to_string());
    }
    let dir = key_dir(remote);
    let mut placed = Vec::new();
    for key in values {
        let name = key.name.as_str();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("key {name:?} has a bad name"));
        }
        let file = quote_sh(&format!("{dir}/{name}"));
        let script = format!("umask 077 && mkdir -p {} && cat > {file}", quote_sh(&dir));
        let output = run(
            &remote.device.target,
            &linux_script(&script),
            key.value.as_bytes(),
            LIMIT,
        )
        .map_err(|_| format!("key {name} could not be placed"))?;
        if output.code != 0 {
            return Err(format!("key {name} failed with exit code {}", output.code));
        }
        placed.push(name.to_string());
    }
    Ok(placed)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use std::os::unix::fs::PermissionsExt;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn key(name: &str, value: &str) -> KeyValue {
        KeyValue {
            name: name.into(),
            value: value.into(),
        }
    }

    #[test]
    fn the_file_holds_the_value_with_mode_600_and_the_arguments_do_not() -> Outcome {
        let script = format!(r#"printf '%s\n' "$@" > "$0.args"; {LOCAL_SH}"#);
        let fixture = Fixture::new("keys", &script);
        let remote = fixture.remote();
        let values = [key("TOKEN_A", "s3cret-value"), key("OTHER", "second")];
        assert_eq!(place_keys(&remote, &values)?, ["TOKEN_A", "OTHER"]);
        let file = std::path::PathBuf::from(key_dir(&remote)).join("TOKEN_A");
        assert_eq!(std::fs::read_to_string(&file)?, "s3cret-value");
        assert_eq!(std::fs::metadata(&file)?.permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(key_dir(&remote))?.permissions().mode() & 0o777, 0o700);
        let seen = std::fs::read_to_string(fixture.0.join("ssh.args"))?;
        assert!(seen.contains("OTHER") && !seen.contains("second") && !seen.contains("s3cret"));
        Ok(())
    }

    #[test]
    fn a_failing_command_names_the_key_and_the_code_only() {
        let fixture = Fixture::new("keys-failed", "cat > /dev/null; exit 5");
        let error = place_keys(&fixture.remote(), &[key("TOKEN_A", "s3cret-value")]);
        assert_eq!(error, Err("key TOKEN_A failed with exit code 5".to_string()));
    }

    #[test]
    fn no_values_make_no_ssh_call() -> Outcome {
        let fixture = Fixture::new("keys-none", r#"touch "$0.called""#);
        assert_eq!(place_keys(&fixture.remote(), &[])?, Vec::<String>::new());
        assert!(!fixture.0.join("ssh.called").exists());
        Ok(())
    }

    #[test]
    fn a_windows_device_is_not_served_yet() {
        let fixture = Fixture::new("keys-windows", "exit 0");
        let mut remote = fixture.remote();
        remote.os = Os::Windows;
        assert_eq!(place_keys(&remote, &[key("A", "v")]), Err("not here".to_string()));
    }
}
