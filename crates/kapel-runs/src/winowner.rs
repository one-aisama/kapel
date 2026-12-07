//! The owner side of one Windows gate step: the runner started as the gate user and its result (R-077, R-133, R-053).

use std::sync::atomic::AtomicBool;

use crate::winprepare::OwnerStep;

/// Runs the step as the gate user and gives its exit code. `Err(Some(why))` is a step that did not
/// start; `Err(None)` is a cancel, a time out or a started step without result. Only Windows runs a step.
pub fn run_step(step: &OwnerStep<'_>, cancel: &AtomicBool) -> Result<i32, Option<String>> {
    #[cfg(windows)]
    {
        let mut started = false;
        attempt(step, cancel, &mut started).map_err(|error| {
            // No error here is made from the password or from the text of the credential file.
            kapel_journal::corelog::line(format_args!("windows gate step: {error}"));
            (!started).then(|| error.to_string())
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (step, cancel);
        Err(Some("a Windows gate step runs on Windows only".to_string()))
    }
}

#[cfg(windows)]
fn attempt(step: &OwnerStep<'_>, cancel: &AtomicBool, started: &mut bool) -> std::io::Result<i32> {
    use std::io::Error;
    use std::sync::atomic::Ordering;

    use kapel_winsandbox::cmdline::command_line;
    use kapel_winsandbox::logon::{Logon, start};
    use kapel_winsandbox::secret::unprotect;

    let gate = step.gate;
    let root = std::env::var("SystemRoot").map_err(Error::other)?;
    // Dropped at the end of the attempt: the rights, the desktop and the run folder go with it.
    let prepared = crate::winprepare::prepare(step)?;
    let credential = std::fs::read_to_string(&gate.credential)?;
    let blob = crate::winparts::decode_base64(&credential);
    let blob = blob.ok_or_else(|| Error::other("the credential file is not base64"))?;
    let password = unprotect(&blob, gate.entropy.as_bytes())?;
    let runner = start(&Logon {
        user: &gate.user,
        password: &password,
        command_line: &command_line(&prepared.words)?,
        environment: &[("SystemRoot", &root)],
        folder: prepared.run.path(),
    })?;
    // Until the runner has ended by itself, the step may have started.
    *started = true;
    let ended = crate::winparts::wait_runner(&runner, step.limit_secs, cancel)?;
    // A step that never started has no output; one that was ended keeps what it wrote.
    let copied = match std::fs::copy(&prepared.output, step.output) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    };
    if !ended || cancel.load(Ordering::Relaxed) {
        return Err(Error::other("the runner was cancelled or passed its backstop"));
    }
    *started = crate::winrunner::started_path(&prepared.result).exists();
    if !*started {
        return Err(Error::other("the runner ended and did not start the step"));
    }
    copied?;
    crate::winrunner::read_result(&prepared.result).ok_or_else(|| Error::other("the runner gave no result"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::winconfig::WindowsGate;

    #[test]
    fn a_missing_credential_file_gives_no_result_and_leaves_no_run_folder() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-winowner-{}", std::process::id()));
        let (work, folder, cargo_home) = (root.join("work"), root.join("step"), root.join("cargo"));
        for made in [&work, &folder, &cargo_home] {
            std::fs::create_dir_all(made)?;
        }
        // On Windows the current user serves as the gate user, so the run gets as far as the credential. Without
        // a name the preparation fails first, and the missing credential is never read.
        let user = std::env::var("USERNAME").unwrap_or_default();
        assert!(!cfg!(windows) || !user.is_empty(), "USERNAME is unset or empty");
        let gate = WindowsGate {
            user,
            credential: root.join("missing"),
            entropy: String::new(),
            work_root: work.clone(),
            path: Vec::new(),
            env: BTreeMap::new(),
        };
        let step = OwnerStep {
            gate: &gate,
            runner: &std::env::current_exe()?,
            runner_args: &[],
            command_line: "cmd.exe /d /c exit 0",
            folder: &folder,
            build: None,
            cargo_home: &cargo_home,
            vars: &BTreeMap::new(),
            limit_secs: 5,
            output: &root.join("output"),
        };
        let outcome = run_step(&step, &AtomicBool::new(false));
        assert!(matches!(&outcome, Err(Some(why)) if !why.is_empty()), "{outcome:?}");
        for entry in std::fs::read_dir(&work)? {
            assert!(!entry?.path().is_dir());
        }
        std::fs::remove_dir_all(root)
    }

    #[test]
    fn windows_files_write_no_plain_eprintln() {
        let needle = concat!("eprint", "ln!");
        for (name, source) in [
            ("winowner.rs", include_str!("winowner.rs")),
            ("winparts.rs", include_str!("winparts.rs")),
            ("wingrant.rs", include_str!("wingrant.rs")),
        ] {
            assert!(!source.contains(needle), "{name} holds a plain eprintln");
        }
    }
}
