//! The mutation candidates script of the default system for Rust folders.

/// The script that prints one path:line:change per proposed mutant.
pub const RUST_CANDIDATES: &str = include_str!("../../../templates/default-system/mutants/rust_candidates.sh");

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Runs the script with a fake cargo that prints `body`; returns the exit code, the output and the report.
    fn run(name: &str, body: &str) -> Result<(i32, String, String), String> {
        let dir = std::env::temp_dir().join(format!("kapel-mutants-{}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).map_err(|x| x.to_string())?;
        crate::testdir::write_exec(&dir.join("bin/cargo"), &format!("#!/bin/sh\n{body}\n"))
            .map_err(|x| x.to_string())?;
        let out = std::process::Command::new("/bin/bash")
            .args(["-c", RUST_CANDIDATES])
            .current_dir(&dir)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.join("bin").display()))
            .env("KAPEL_TOOL_REPORT", dir.join("report"))
            .output()
            .map_err(|x| x.to_string())?;
        let report = std::fs::read_to_string(dir.join("report")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        Ok((out.status.code().unwrap_or(-1), text, report))
    }

    #[test]
    fn listed_mutants_become_path_line_change_lines() -> Result<(), String> {
        let list = "echo 'src/a.rs:12:5: replace f -> bool with true'\necho 'src/b/c.rs:3:9: replace + with * in g'";
        let (code, out, report) = run("list", list)?;
        let lines = "src/a.rs:12:replace f -> bool with true\nsrc/b/c.rs:3:replace + with * in g\n";
        assert_eq!((code, out.as_str(), report.as_str()), (0, lines, ""));
        Ok(())
    }

    #[test]
    fn a_missing_cargo_mutants_gives_exit_69_and_the_report_line() -> Result<(), String> {
        let (code, out, report) = run("missing", "echo 'error: no such command: mutants' >&2\nexit 101")?;
        assert_eq!(code, 69);
        assert!(out.starts_with("note: "), "{out}");
        assert_eq!(report, "missing-tool: cargo-mutants\n");
        Ok(())
    }
}
