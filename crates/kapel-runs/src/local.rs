//! Local runner: the run limiter of the local machine config and gate steps run under it (R-053).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};

use kapel_gate::steps::Gate;
use serde::Deserialize;

/// Exit code by which the limiter says it is busy, unless the config names another.
const DEFAULT_BUSY_CODE: i32 = 78;

/// The run limiter of this machine.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Limiter {
    /// Command prefix; empty means that runs start directly.
    #[serde(rename = "limiter")]
    pub prefix: Vec<String>,
    /// Environment variables for the limiter.
    #[serde(rename = "limiter_env")]
    pub env: BTreeMap<String, String>,
    /// Exit code that means the limiter is busy.
    #[serde(rename = "limiter_busy_code")]
    pub busy_code: i32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            prefix: Vec::new(),
            env: BTreeMap::new(),
            busy_code: DEFAULT_BUSY_CODE,
        }
    }
}

/// Parses the limiter from the config text; other keys are ignored.
pub fn parse_limiter(config_text: &str) -> Result<Limiter, toml::de::Error> {
    toml::from_str(config_text)
}

/// One declared step of a gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    /// Script text for `bash -c`.
    pub run: String,
    /// A heavy step goes through the run limiter.
    pub heavy: bool,
    /// Time limit; 0 means that the step is not run.
    pub timeout_secs: u64,
}

/// Runs the steps in `folder` in order and stops after the first one that is not green.
/// The result is read from exit codes only (R-058); on a non-unix system nothing runs.
pub fn run_gate(folder: &Path, steps: &[Step], limiter: &Limiter) -> Gate {
    let mut gate = Gate::planned(steps.iter().map(|step| step.name.as_str()));
    for (step, result) in steps.iter().zip(&mut gate.steps) {
        result.exit = exit_of(folder, step, limiter);
        if result.exit != Some(0) {
            break;
        }
    }
    gate
}

/// Exit code of one step; `None` is no result.
fn exit_of(folder: &Path, step: &Step, limiter: &Limiter) -> Option<i32> {
    // Windows has another `timeout` program, whose failure would read as red.
    if !cfg!(unix) || step.timeout_secs == 0 {
        return None;
    }
    let prefix: &[String] = if step.heavy { &limiter.prefix } else { &[] };
    let mut command = match prefix.split_first() {
        Some((program, args)) => {
            let mut command = Command::new(program);
            command.args(args).arg("timeout");
            command
        }
        None => Command::new("timeout"),
    };
    if step.heavy {
        command.envs(&limiter.env);
    }
    // No pipes: a left-over child could hold one open.
    let status = command
        .args(["-k", "5", &step.timeout_secs.to_string()])
        .args(["bash", "-c", &step.run])
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let code = status.ok()?.code()?;
    let busy = !prefix.is_empty() && code == limiter.busy_code;
    // 124 and 137 are the codes of a timeout.
    (!matches!(code, 124 | 137) && !busy).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_gives_defaults() {
        let expected = Limiter {
            prefix: Vec::new(),
            env: BTreeMap::new(),
            busy_code: 78,
        };
        assert_eq!(parse_limiter(""), Ok(expected));
    }

    #[test]
    fn reads_all_keys_and_ignores_others() {
        let text = r#"
            limiter = ["sample-limit", "--"]
            limiter_busy_code = 42
            unrelated = true

            [limiter_env]
            SAMPLE_SLOTS = "3"
        "#;
        let expected = Limiter {
            prefix: vec!["sample-limit".to_owned(), "--".to_owned()],
            env: BTreeMap::from([("SAMPLE_SLOTS".to_owned(), "3".to_owned())]),
            busy_code: 42,
        };
        assert_eq!(parse_limiter(text), Ok(expected));
    }

    #[test]
    fn wrong_type_is_an_error() {
        for text in [
            r#"limiter = "sample-limit""#,
            "limiter_env = { SAMPLE_SLOTS = 3 }",
            r#"limiter_env = "SAMPLE_SLOTS=3""#,
            r#"limiter_busy_code = "42""#,
        ] {
            assert!(parse_limiter(text).is_err(), "accepted: {text}");
        }
    }

    /// A temp folder that is removed on drop.
    #[cfg(unix)]
    struct Folder(std::path::PathBuf);

    #[cfg(unix)]
    impl Folder {
        fn new(label: &str) -> std::io::Result<Self> {
            let name = format!("kapel-local-{label}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            // An earlier process with the same id may have left the folder behind.
            match std::fs::remove_dir_all(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            std::fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    #[cfg(unix)]
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    fn step(run: &str, heavy: bool) -> Step {
        Step {
            name: run.to_owned(),
            run: run.to_owned(),
            heavy,
            timeout_secs: 30,
        }
    }

    #[cfg(unix)]
    fn exits(folder: &Folder, steps: &[Step], limiter: &Limiter) -> Vec<Option<i32>> {
        let gate = run_gate(&folder.0, steps, limiter);
        gate.steps.iter().map(|s| s.exit).collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_left_over_folder_is_emptied_before_use() -> std::io::Result<()> {
        let earlier = Folder::new("stale")?;
        std::fs::write(earlier.0.join("left"), "")?;
        let folder = Folder::new("stale")?;
        assert!(folder.0.is_dir());
        assert!(!folder.0.join("left").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn green_steps_run_in_the_folder() -> std::io::Result<()> {
        let folder = Folder::new("green")?;
        let steps = [step("touch made", false), step("test -f made", false)];
        let got = exits(&folder, &steps, &Limiter::default());
        assert_eq!(got, [Some(0), Some(0)]);
        assert!(folder.0.join("made").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn red_stops_the_gate() -> std::io::Result<()> {
        let folder = Folder::new("red")?;
        let steps = [step("exit 3", false), step("touch late", false)];
        let got = exits(&folder, &steps, &Limiter::default());
        assert_eq!(got, [Some(3), None]);
        assert!(!folder.0.join("late").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn timeout_and_zero_limit_are_no_result() -> std::io::Result<()> {
        let folder = Folder::new("timeout")?;
        let mut slow = step("sleep 20", false);
        slow.timeout_secs = 1;
        assert_eq!(exits(&folder, &[slow], &Limiter::default()), [None]);
        let mut unlimited = step("touch ran", false);
        unlimited.timeout_secs = 0;
        assert_eq!(exits(&folder, &[unlimited], &Limiter::default()), [None]);
        assert!(!folder.0.join("ran").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn only_a_heavy_step_goes_through_the_limiter() -> std::io::Result<()> {
        let folder = Folder::new("prefix")?;
        let limiter = Limiter {
            prefix: vec!["env".to_owned(), "SAMPLE_PREFIX=1".to_owned()],
            env: BTreeMap::from([("SAMPLE_SLOTS".to_owned(), "3".to_owned())]),
            ..Limiter::default()
        };
        let steps = [
            step(r#"test "$SAMPLE_PREFIX$SAMPLE_SLOTS" = 13"#, true),
            step(r#"test -z "$SAMPLE_PREFIX$SAMPLE_SLOTS""#, false),
        ];
        assert_eq!(exits(&folder, &steps, &limiter), [Some(0), Some(0)]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn busy_code_is_no_result_only_from_the_limiter() -> std::io::Result<()> {
        let folder = Folder::new("busy")?;
        std::fs::write(folder.0.join("busy.sh"), "exit 42\n")?;
        let limiter = Limiter {
            prefix: vec!["bash".to_owned(), "busy.sh".to_owned()],
            busy_code: 42,
            ..Limiter::default()
        };
        assert_eq!(exits(&folder, &[step("true", true)], &limiter), [None]);
        let light = [step("exit 42", false)];
        assert_eq!(exits(&folder, &light, &limiter), [Some(42)]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn busy_code_with_an_empty_prefix_is_red() -> std::io::Result<()> {
        let folder = Folder::new("unlimited")?;
        let limiter = Limiter {
            busy_code: 42,
            ..Limiter::default()
        };
        let heavy = [step("exit 42", true)];
        assert_eq!(exits(&folder, &heavy, &limiter), [Some(42)]);
        Ok(())
    }
}
