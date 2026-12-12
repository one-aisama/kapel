//! The shell script that installs the pinned check tools into the project store of a remote Linux device (R-158).

use kapel_device::quote_sh;

use crate::remotedeps::{KILL_SECS, STEP_SECS};

/// The longest the script runs: the venv and the install of bandit, then the install of eslint.
pub(crate) const SECS: u64 = 3 * (STEP_SECS + KILL_SECS);

/// The folder of the pinned bandit venv under the tools folder.
pub(crate) const BANDIT_DIR: &str = "bandit-1.9.4";
/// The folder of the pinned eslint under the tools folder.
pub(crate) const ESLINT_DIR: &str = "eslint-10.15.0";
/// The path the steps have, where a `bandit` of the device is looked for.
pub(crate) const STEPS_PATH: &str = "$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin";
/// Written last in each: a copy without it is half made.
pub(crate) const DONE: &str = "done";

const REQUIREMENTS: &str = include_str!("../../../templates/default-system/tools/bandit-requirements.txt");

/// The files of the pinned eslint: its manifest, its locked hashes and the security rules.
const ESLINT_FILES: [(&str, &str); 3] = [
    (
        "package.json",
        include_str!("../../../templates/default-system/tools/eslint/package.json"),
    ),
    (
        "package-lock.json",
        include_str!("../../../templates/default-system/tools/eslint/package-lock.json"),
    ),
    (
        "eslint.config.mjs",
        include_str!("../../../templates/default-system/tools/eslint/eslint.config.mjs"),
    ),
];

/// The install of the tools into `tools` for the project in `folder`, from `/` and outside the
/// sandbox. Bandit goes into a venv of `python` with hashes, for a Python project without
/// `bandit` on the path the steps have; eslint, for a Node project with `node` and `npm`. A failed install leaves no copy and does not end the script: the step then reports
/// the tool as missing.
pub fn script(folder: &str, tools: &str, python: &str) -> String {
    let files: String = ESLINT_FILES
        .iter()
        .map(|(name, text)| format!("printf %s {} > \"$E/{name}\" && ", quote_sh(text)))
        .collect();
    let py = r#"test -f "$D/pyproject.toml" || test -f "$D/setup.py" || test -f "$D/setup.cfg" || ls "$D"/requirements*.txt >/dev/null 2>&1"#;
    format!(
        r#"D={}; T={}; B="$T/{BANDIT_DIR}"; E="$T/{ESLINT_DIR}"; if ({py}) && ! PATH="{STEPS_PATH}" command -v bandit >/dev/null && ! test -f "$B/{DONE}"; then rm -rf "$B"; mkdir -p "$T" && printf %s {} > "$T/bandit-requirements.txt" && timeout -k {KILL_SECS} {STEP_SECS} {} -I -m venv "$B" && timeout -k {KILL_SECS} {STEP_SECS} "$B/bin/python" -I -m pip --isolated install --require-hashes --no-cache-dir --disable-pip-version-check -r "$T/bandit-requirements.txt" && touch "$B/{DONE}" || rm -rf "$B"; fi; if test -f "$D/package.json" && command -v node >/dev/null && command -v npm >/dev/null && ! test -f "$E/{DONE}"; then rm -rf "$E"; mkdir -p "$E" && {files}(cd "$E" && HOME="$E" timeout -k {KILL_SECS} {STEP_SECS} npm ci --ignore-scripts --no-audit --no-fund) && touch "$E/{DONE}" || rm -rf "$E"; fi; "#,
        quote_sh(folder),
        quote_sh(tools),
        quote_sh(REQUIREMENTS),
        quote_sh(python),
    )
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// What stand-in programs recorded for a project that holds `files`, and whether the tools
    /// folder holds the marks of both installs. Python, `node` and `npm` are stand-ins.
    fn recorded(files: &[&str], fail: bool) -> (String, Vec<bool>) {
        let dir = kapel_model::testdir::TestDir::new(&format!("remotetools-{}{fail}", files.len())).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        for name in files {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        let code = i32::from(fail);
        let made = r#"test "$3" = venv && mkdir -p "$4/bin" && cp "$0" "$4/bin/python""#;
        let stand_in = format!(
            "#!/bin/sh\nprintf '[%s]' \"$@\" >> '{0}/log'; cat '{0}/tools/bandit-requirements.txt' >> '{0}/log' 2>/dev/null; test {code} = 0 || exit 1; {made}; exit 0\n",
            dir.display()
        );
        for name in ["python3", "npm", "node"] {
            std::fs::write(dir.join("bin").join(name), &stand_in).unwrap();
            std::fs::set_permissions(dir.join("bin").join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let tools = dir.join("tools");
        let text = script(
            dir.to_str().unwrap(),
            tools.to_str().unwrap(),
            dir.join("bin/python3").to_str().unwrap(),
        );
        let path = crate::remotedeps::tests::own_path(&dir);
        assert!(text.contains(STEPS_PATH));
        let status = std::process::Command::new("sh")
            .args(["-c", &text.replace(STEPS_PATH, &path)])
            .env("PATH", path)
            .status()
            .unwrap();
        assert!(status.success());
        let marks = [tools.join(BANDIT_DIR).join(DONE), tools.join(ESLINT_DIR).join(DONE)].map(|mark| mark.is_file());
        let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        (log, marks.to_vec())
    }

    #[test]
    fn projects_get_bandit_by_hashes_and_eslint_by_the_lock_file() {
        let (log, marks) = recorded(&["requirements.txt", "package.json"], false);
        for part in ["[-I][-m][venv]", "--require-hashes", "--hash=sha256:", "[ci]"] {
            assert!(log.contains(part), "{part} {log}");
        }
        assert_eq!(marks, [true, true]);
    }

    #[test]
    fn other_projects_get_nothing_and_setup_cfg_counts_as_python() {
        assert_eq!(recorded(&["README"], false), (String::new(), vec![false, false]));
        let (log, marks) = recorded(&["setup.cfg"], false);
        assert!(log.contains("[venv]") && marks == [true, false], "{log}");
    }

    #[test]
    fn a_failed_install_leaves_no_copy_and_does_not_end_the_script() {
        let (log, marks) = recorded(&["requirements.txt", "package.json"], true);
        assert!(log.contains("[venv]") && log.contains("[ci]"), "{log}");
        assert_eq!(marks, [false, false]);
    }
}
