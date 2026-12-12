//! End-to-end check that gate runs of two projects on one device share no files and no cache (R-070).

use kapel_model::testdir::TestDir;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use kapel_runs::local::{Limiter, Step, run_gate_report};
use kapel_runs::sandbox::Sandbox;
use kapel_runs::store::ProjectStore;

/// A folder removed on drop. It lies in the target folder, not under `/tmp`, which the
/// sandbox replaces anyway.
struct Base(PathBuf);

impl Drop for Base {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

fn bwrap_runs() -> bool {
    let words = ["--unshare-all", "--ro-bind", "/", "/", "true"];
    Command::new("bwrap")
        .args(words)
        .status()
        .is_ok_and(|status| status.success())
}

/// A step folder holding a crate without dependencies, so that the gate makes a project store.
fn unit(base: &Path, name: &str) -> io::Result<PathBuf> {
    let folder = base.join(name);
    fs::create_dir_all(folder.join("src"))?;
    fs::write(folder.join("src/lib.rs"), "")?;
    let manifest = "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n";
    fs::write(folder.join("Cargo.toml"), manifest)?;
    Ok(folder)
}

/// Runs each script as a step of one gate of `project` and expects all of them green.
fn green_gate(sandbox: &Sandbox, project: &str, folder: &Path, scripts: &[String]) {
    let sandbox = Sandbox {
        project: Some(project.to_owned()),
        ..sandbox.clone()
    };
    let steps: Vec<Step> = scripts
        .iter()
        .map(|script| Step {
            name: script.clone(),
            run: script.clone(),
            heavy: false,
            timeout_secs: 60,
        })
        .collect();
    let run = run_gate_report(folder, &steps, &Limiter::default(), &sandbox);
    for step in &run.gate.steps {
        assert_eq!(step.exit, Some(0), "{project}: {} {:?}", step.name, run.prepare_output);
    }
}

#[test]
fn a_second_project_sees_no_file_no_cache_and_no_key_of_the_first() -> io::Result<()> {
    if !bwrap_runs() {
        eprintln!("skipped: bwrap cannot run on this machine");
        return Ok(());
    }
    let unique = TestDir::new("clean-runs")?;
    let name = unique.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let base = Base(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name));
    let (first, second) = (unit(&base.0, "first")?, unit(&base.0, "second")?);
    let mut sandbox = Sandbox::default();
    sandbox.host.data_home = base.0.join("data");
    let store = ProjectStore::new(&sandbox.host.data_home, OsStr::new("one")).ok_or(io::ErrorKind::InvalidInput)?;
    let key = base.0.join("key-of-one");
    fs::write(&key, "sample")?;
    let mark = format!("mark-of-one-{}", name.to_string_lossy());

    let writes = format!(r#"touch "$CARGO_TARGET_DIR/{mark}" "$TMPDIR/{mark}" "$HOME/{mark}""#);
    green_gate(&sandbox, "one", &first, &[writes]);
    let built = store.build().join(&mark);
    assert!(built.is_file());
    // A step cannot write the cache, so its content is put there from outside.
    let cached = store.cargo_home().join("registry").join(&mark);
    fs::write(&cached, "")?;
    let shown = format!(r#"test -e "$CARGO_HOME/registry/{mark}""#);
    green_gate(&sandbox, "one", &first, &[shown]);

    let checks = [
        r#"test -d "$CARGO_TARGET_DIR" && found=$(ls -A "$CARGO_TARGET_DIR") && test -z "$found""#.to_owned(),
        r#"test -d "$CARGO_HOME/registry" && test -d "$CARGO_HOME/git" &&
            found=$(find "$CARGO_HOME" -mindepth 2) && test -z "$found""#
            .to_owned(),
        format!(r#"test ! -e "$TMPDIR/{mark}" && test ! -e "$HOME/{mark}""#),
        format!("test ! -e '{}' && test ! -e '{}'", built.display(), cached.display()),
        format!("! cat '{}'", key.display()),
    ];
    green_gate(&sandbox, "two", &second, &checks);
    assert_eq!(fs::read_to_string(key)?, "sample");
    Ok(())
}
