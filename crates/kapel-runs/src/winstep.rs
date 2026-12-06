//! The Windows part of the local gate: a step runs only as the gate user, else there is no result (R-077, R-133, R-053).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::local::{Limiter, Step};
use crate::sandbox::Sandbox;
use crate::winconfig::WindowsGate;
use crate::winowner::run_step;
use crate::winprepare::OwnerStep;

/// Time limit of the probe.
const PROBE_TIMEOUT_SECS: u64 = 30;

/// What a Windows gate step runs through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Windows {
    pub gate: WindowsGate,
    /// The runner program and its arguments before the request path.
    pub runner: PathBuf,
    pub runner_args: Vec<String>,
}

/// Whether a command that cannot fail by itself gives exit 0 as the gate user. Only then does
/// `local.rs` run the prepares of the sandbox, all before the first step and as on Linux.
pub(crate) fn usable(folder: &Path, sandbox: &Sandbox) -> bool {
    run(folder, "exit 0", PROBE_TIMEOUT_SECS, sandbox, None) == Some(0)
}

/// Exit code of one step; `None` is no result.
pub(crate) fn exit_of(
    folder: &Path,
    step: &Step,
    limiter: &Limiter,
    sandbox: &Sandbox,
    cancel: Option<&AtomicBool>,
) -> Option<i32> {
    // The owner side runs inside this process, so the run limiter cannot wrap it: a heavy step
    // with a limiter has no result, because it must not run past the limit.
    if step.heavy && !limiter.prefix.is_empty() {
        return None;
    }
    run(folder, &step.run, step.timeout_secs, sandbox, cancel)
}

/// Runs `text` with `cmd.exe` as the gate user.
fn run(folder: &Path, text: &str, limit_secs: u64, sandbox: &Sandbox, cancel: Option<&AtomicBool>) -> Option<i32> {
    let windows = sandbox.windows.as_ref()?;
    let text = text.trim_end();
    // `cmd.exe` would drop the lines after the first: a green step must have run all of its text.
    if text.contains(['\r', '\n']) {
        return None;
    }
    // The words are for bubblewrap and not used here; its refusals of paths hold on Windows too.
    sandbox.command_line(folder)?;
    // Never the caller's cargo home, which holds credentials: without a project one, an empty folder.
    let empty = || windows.gate.work_root.join("no-cargo-home");
    let cargo_home = sandbox.cargo_home.clone().unwrap_or_else(empty);
    fs::create_dir_all(&cargo_home).ok()?;
    // The output of a step is not kept, as on Linux; one name per call.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let output = std::env::temp_dir().join(format!("kapel-winstep-{}-{call}", std::process::id()));
    let never = AtomicBool::new(false);
    let step = OwnerStep {
        gate: &windows.gate,
        runner: &windows.runner,
        runner_args: &windows.runner_args,
        command_line: &format!(r#"cmd.exe /d /s /c "{text}""#),
        folder,
        build: sandbox.build.as_ref(),
        cargo_home: &cargo_home,
        vars: &sandbox.vars,
        limit_secs,
        output: &output,
    };
    let code = run_step(&step, cancel.unwrap_or(&never)).ok();
    // A step that did not start left no file.
    drop(fs::remove_file(&output));
    code
}

#[cfg(all(test, windows))]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::local::run_gate_in;

    /// A new work folder and step folder under a new root, with settings that name a gate user
    /// that does not exist.
    fn missing_user(name: &str) -> std::io::Result<(PathBuf, PathBuf, Windows)> {
        let root = std::env::temp_dir().join(format!("kapel-winstep-{name}-{}", std::process::id()));
        let (work, folder) = (root.join("work"), root.join("step"));
        fs::create_dir_all(&work)?;
        fs::create_dir_all(&folder)?;
        let missing = Windows {
            gate: WindowsGate {
                user: "kapel-no-such-user".into(),
                credential: root.join("missing"),
                entropy: String::new(),
                work_root: work,
                path: Vec::new(),
                env: BTreeMap::new(),
            },
            runner: std::env::current_exe()?,
            runner_args: Vec::new(),
        };
        Ok((root, folder, missing))
    }

    /// A step that leaves the file `made` in its folder if its command runs.
    fn making(heavy: bool) -> Step {
        Step {
            name: "made".into(),
            run: "echo made>made".into(),
            heavy,
            timeout_secs: 30,
        }
    }

    #[test]
    fn without_settings_or_with_a_missing_gate_user_no_step_runs() -> std::io::Result<()> {
        let (root, folder, missing) = missing_user("test")?;
        for windows in [None, Some(missing)] {
            // The check that the gate user is usable fails before any prepare runs: the missing
            // manifest of the folder is not what stops the gate.
            let sandbox = Sandbox {
                windows,
                ..Sandbox::default()
            };
            for heavy in [false, true] {
                let gate = run_gate_in(&folder, &[making(heavy)], &Limiter::default(), &sandbox);
                assert_eq!(gate.steps[0].exit, None);
            }
        }
        assert!(!folder.join("made").exists());
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_heavy_step_behind_a_limiter_has_no_result_and_does_not_run() -> std::io::Result<()> {
        let (root, folder, missing) = missing_user("limited")?;
        // With no project cargo home, the way to the gate user makes an empty one before it
        // starts anything, so this folder tells whether a step went that way.
        let cargo_home = missing.gate.work_root.join("no-cargo-home");
        let sandbox = Sandbox {
            windows: Some(missing),
            ..Sandbox::default()
        };
        let limited = Limiter {
            prefix: vec!["limiter".into()],
            ..Limiter::default()
        };
        assert_eq!(exit_of(&folder, &making(true), &limited, &sandbox, None), None);
        assert!(!cargo_home.exists());
        assert!(!folder.join("made").exists());
        // The same step with no prefix goes that way.
        assert_eq!(
            exit_of(&folder, &making(true), &Limiter::default(), &sandbox, None),
            None
        );
        assert!(cargo_home.exists());
        fs::remove_dir_all(root)
    }
}
