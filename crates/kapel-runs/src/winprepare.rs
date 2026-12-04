//! Preparation of one Windows gate step by its owner: run folder, rights, desktop and request (R-077, R-133, R-053).

use std::collections::BTreeMap;
use std::path::Path;

use crate::sandbox::BuildDir;
use crate::winconfig::WindowsGate;

/// One step as the owner side gets it.
#[derive(Debug, Clone, Copy)]
pub struct OwnerStep<'a> {
    pub gate: &'a WindowsGate,
    /// The runner program, copied into the run folder, and its arguments before the request path.
    pub runner: &'a Path,
    pub runner_args: &'a [String],
    /// The whole command line of the step and its working folder.
    pub command_line: &'a str,
    pub folder: &'a Path,
    pub build: Option<&'a BuildDir>,
    pub cargo_home: &'a Path,
    /// The variables the step declares.
    pub vars: &'a BTreeMap<String, String>,
    pub limit_secs: u64,
    /// The file that gets a copy of the output of the step.
    pub output: &'a Path,
}

/// A prepared run. The fields are dropped in this order, so the rights are removed before the run folder.
#[cfg(windows)]
pub struct Prepared {
    _grants: crate::wingrant::Grants,
    _desktop: kapel_winsandbox::desktop::Desktop,
    pub run: crate::winparts::RunFolder,
    /// The words of the runner command: the runner copy, its arguments and the request path.
    pub words: Vec<String>,
    /// The files the request names for the output and the result of the step.
    pub output: std::path::PathBuf,
    pub result: std::path::PathBuf,
}

/// Makes the run folder, takes the rights, makes the desktop and writes the request of one step. Any failure
/// is an error, and what was already made is removed.
#[cfg(windows)]
pub fn prepare(step: &OwnerStep<'_>) -> std::io::Result<Prepared> {
    use std::io::Error;

    use kapel_winsandbox::desktop::Desktop;
    use kapel_winsandbox::sid::Sid;

    let gate = step.gate;
    let root = std::env::var("SystemRoot").map_err(Error::other)?;
    let run_sid = crate::winconfig::run_sid();
    // Declared before the rights, so a failure below removes it after them.
    let run = crate::winparts::RunFolder::create(&gate.work_root, &run_sid, step.runner)?;
    let temp = run.path().join("temp");
    let folders = crate::wingrant::RunFolders {
        step: step.folder,
        // A step with no build folder gets the temp folder in its place.
        build: step.build.map_or(&temp, |build| &build.path),
        run_folder: run.path(),
        cargo_home: step.cargo_home,
    };
    let grants = crate::wingrant::Grants::new(&folders, &gate.user, &run_sid)?;
    let owner = Sid::current_user()?.to_text()?;
    let logon = Sid::current_logon()?.to_text()?;
    let user = crate::winparts::account_sid(Path::new(&root), &gate.user)?;
    let desktop = Desktop::create(&owner, &[&user, &logon, &run_sid])?;
    let environment = crate::winenv::step_env(
        gate,
        &crate::winenv::StepEnv {
            system_root: Path::new(&root),
            run_folder: run.path(),
            cargo_home: step.cargo_home,
            build: step.build,
            vars: step.vars,
            run_sid: &run_sid,
        },
    );
    // The step cannot write the result folder.
    let (output, result) = (run.path().join("result/output"), run.path().join("result/code"));
    let request = crate::winrunner::Request {
        command_line: step.command_line.to_string(),
        environment: environment.map_err(Error::other)?.into_iter().collect(),
        folder: step.folder.to_path_buf(),
        desktop: desktop.name().to_string(),
        run_sid,
        limit_secs: step.limit_secs,
        output: output.clone(),
        result: result.clone(),
    };
    let request_path = run.path().join("request.json");
    std::fs::write(&request_path, serde_json::to_vec(&request)?)?;
    let text = |path: &Path| {
        let text = path.to_str().map(str::to_string);
        text.ok_or_else(|| Error::other("a path of the runner is not text"))
    };
    let mut words = vec![text(&run.runner())?];
    words.extend_from_slice(step.runner_args);
    words.push(text(&request_path)?);
    Ok(Prepared {
        _grants: grants,
        _desktop: desktop,
        run,
        words,
        output,
        result,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_preparation_writes_a_request_and_its_drop_removes_the_run_folder() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-winprepare-{}", std::process::id()));
        let (work, folder, cargo_home) = (root.join("work"), root.join("step"), root.join("cargo"));
        for made in [&work, &folder, &cargo_home] {
            std::fs::create_dir_all(made)?;
        }
        // The current user serves as the gate user.
        let gate = WindowsGate {
            user: std::env::var("USERNAME").map_err(std::io::Error::other)?,
            credential: root.join("unused"),
            entropy: String::new(),
            work_root: work,
            path: Vec::new(),
            env: BTreeMap::new(),
        };
        let prepared = prepare(&OwnerStep {
            gate: &gate,
            runner: &std::env::current_exe()?,
            runner_args: &["run".to_string()],
            command_line: "cmd.exe /d /c exit 0",
            folder: &folder,
            build: None,
            cargo_home: &cargo_home,
            vars: &BTreeMap::new(),
            limit_secs: 5,
            output: &root.join("output"),
        })?;
        let run = prepared.run.path().to_path_buf();
        let request_path = run.join("request.json");
        let words = [prepared.run.runner(), "run".into(), request_path.clone()];
        assert!(
            prepared
                .words
                .iter()
                .map(Path::new)
                .eq(words.iter().map(|word| word.as_path()))
        );
        let request: crate::winrunner::Request = serde_json::from_slice(&std::fs::read(request_path)?)?;
        assert_eq!(request.command_line, "cmd.exe /d /c exit 0");
        assert_eq!((request.folder, request.limit_secs), (folder, 5));
        assert!(request.desktop.starts_with(r"WinSta0\"), "{}", request.desktop);
        let sid = ("KAPEL_STEP_SID".to_string(), request.run_sid);
        assert!(request.environment.contains(&sid));
        assert_eq!((&request.output, &request.result), (&prepared.output, &prepared.result));
        assert!(request.result.starts_with(run.join("result")) && request.output.starts_with(run.join("result")));
        drop(prepared);
        assert!(!run.exists());
        std::fs::remove_dir_all(root)
    }
}
