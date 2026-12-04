//! The Windows gate settings of the core: read from the local config into every gate sandbox (R-077, R-133).

use std::path::PathBuf;
use std::sync::OnceLock;

use kapel_runs::sandbox::Sandbox;
use kapel_runs::winconfig::parse_windows_gate;
use kapel_runs::winstep::Windows;

/// The hidden subcommand of `kapel` that runs one gate step inside the gate user.
pub const RUNNER: &str = "gate-runner";

/// The settings of this core, kept by [`load`] for the jobs that build a gate sandbox.
static SETTINGS: OnceLock<Windows> = OnceLock::new();

/// Keeps the table `windows_gate` of the config text for every later [`sandbox`], with this executable as
/// the runner. Only Windows reads it. An invalid table is an error; with none every gate step has no result.
pub fn load(config_text: &str) -> Result<(), String> {
    if !cfg!(windows) {
        return Ok(());
    }
    let program = std::env::current_exe().map_err(|e| format!("the executable of the gate runner: {e}"))?;
    if let Some(settings) = read(config_text, program)? {
        // A process serves one core, which reads its config once: the first settings stay.
        SETTINGS.get_or_init(|| settings);
    }
    Ok(())
}

/// The sandbox a gate of this core starts from.
pub fn sandbox() -> Sandbox {
    filled(SETTINGS.get())
}

fn read(config_text: &str, program: PathBuf) -> Result<Option<Windows>, String> {
    let gate = parse_windows_gate(config_text).map_err(|e| format!("the table windows_gate: {e}"))?;
    Ok(gate.map(|gate| Windows {
        gate,
        runner: program,
        runner_args: vec![RUNNER.to_owned()],
    }))
}

fn filled(settings: Option<&Windows>) -> Sandbox {
    Sandbox {
        windows: settings.cloned(),
        ..Sandbox::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = if cfg!(windows) { "C:/gate" } else { "/gate" };

    #[test]
    fn the_settings_are_read_into_the_sandbox() -> Result<(), String> {
        let config =
            format!("[windows_gate]\nuser = 'gate'\ncredential = '{ROOT}/secret'\nwork_root = '{ROOT}/work'\n");
        let settings = read(&config, "kapel".into())?;
        let windows = filled(settings.as_ref()).windows.ok_or("no settings")?;
        assert_eq!(windows.gate.user, "gate");
        assert_eq!(windows.runner, PathBuf::from("kapel"));
        assert_eq!(windows.runner_args, [RUNNER]);
        assert_eq!(read("", "kapel".into())?, None);
        assert_eq!(filled(None).windows, None);
        let invalid = read(&config.replace("user =", "other ="), "kapel".into());
        let error = invalid.err().ok_or("an invalid table was read")?;
        assert!(error.contains("windows_gate") && error.contains("`user`"), "{error}");
        Ok(())
    }
}
