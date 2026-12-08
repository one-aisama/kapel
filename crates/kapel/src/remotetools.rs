//! The shell script that installs the pinned check tools into the project store of a remote Linux device (R-158).

use kapel_device::quote_sh;

/// The folder of the pinned bandit venv under the tools folder.
pub(crate) const BANDIT_DIR: &str = "bandit-1.9.4";
/// The folder of the pinned eslint under the tools folder.
pub(crate) const ESLINT_DIR: &str = "eslint-10.15.0";
/// Written last in each: a copy without it is half made.
pub(crate) const BANDIT_DONE: &str = "done-hashed";
pub(crate) const ESLINT_DONE: &str = "done";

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
/// `bandit` on the path; eslint, for a Node project with `node` and `npm` and no eslint on the
/// path. A failed install leaves no copy and does not end the script: the step then reports
/// the tool as missing.
pub fn script(folder: &str, tools: &str, python: &str) -> String {
    let files: String = ESLINT_FILES
        .iter()
        .map(|(name, text)| format!("printf %s {} > \"$E/{name}\" && ", quote_sh(text)))
        .collect();
    let py = r#"test -f "$D/pyproject.toml" || test -f "$D/setup.py" || ls "$D"/requirements*.txt >/dev/null 2>&1"#;
    format!(
        r#"D={}; T={}; B="$T/{BANDIT_DIR}"; E="$T/{ESLINT_DIR}"; if ({py}) && ! command -v bandit >/dev/null && ! test -f "$B/{BANDIT_DONE}"; then rm -rf "$B"; mkdir -p "$T" && printf %s {} > "$T/bandit-requirements.txt" && timeout -k 5 900 {} -I -m venv "$B" && timeout -k 5 900 "$B/bin/python" -I -m pip --isolated install --require-hashes --no-cache-dir --disable-pip-version-check -r "$T/bandit-requirements.txt" && touch "$B/{BANDIT_DONE}" || rm -rf "$B"; fi; if test -f "$D/package.json" && command -v node >/dev/null && command -v npm >/dev/null && ! command -v eslint >/dev/null && ! test -f "$E/{ESLINT_DONE}"; then rm -rf "$E"; mkdir -p "$E" && {files}(cd "$E" && HOME="$E" timeout -k 5 900 npm ci --ignore-scripts --no-audit --no-fund) && touch "$E/{ESLINT_DONE}" || rm -rf "$E"; fi; "#,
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
    /// folder holds the marks of both installs. Python is the stand-in `python3`, and `node` is
    /// present only if `node`.
    fn recorded(files: &[&str], node: bool, fail: bool) -> (String, Vec<bool>) {
        let dir = std::env::temp_dir().join(format!(
            "kapel-remotetools-{}-{}{node}{fail}",
            std::process::id(),
            files.len()
        ));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        for name in files {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        let code = i32::from(fail);
        let made = r#"test "$3" = venv && mkdir -p "$4/bin" && cp "$0" "$4/bin/python""#;
        let stand_in = format!(
            "#!/bin/sh\nprintf '[%s]' \"$@\" >> '{0}/log'; echo >> '{0}/log'; test {code} = 0 || exit 1; {made}; exit 0\n",
            dir.display()
        );
        for name in ["python3", "npm"].into_iter().chain(node.then_some("node")) {
            std::fs::write(dir.join("bin").join(name), &stand_in).unwrap();
            std::fs::set_permissions(dir.join("bin").join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let tools = dir.join("tools");
        let text = script(
            dir.to_str().unwrap(),
            tools.to_str().unwrap(),
            dir.join("bin/python3").to_str().unwrap(),
        );
        let path = format!("{}:/usr/bin:/bin", dir.join("bin").display());
        let status = std::process::Command::new("sh")
            .args(["-c", &text])
            .env("PATH", path)
            .status()
            .unwrap();
        assert!(status.success());
        let marks = [
            tools.join(BANDIT_DIR).join(BANDIT_DONE),
            tools.join(ESLINT_DIR).join(ESLINT_DONE),
        ]
        .map(|mark| mark.is_file());
        let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        std::fs::remove_dir_all(&dir).unwrap();
        (log, marks.to_vec())
    }

    #[test]
    fn a_python_project_gets_bandit_by_hashes() {
        let (log, marks) = recorded(&["requirements.txt"], false, false);
        assert!(
            log.contains("[-I][-m][venv]") && log.contains("[--require-hashes]"),
            "{log}"
        );
        assert_eq!(marks, [true, false]);
    }

    #[test]
    fn a_node_project_gets_eslint_by_the_lock_file() {
        let (log, marks) = recorded(&["package.json"], true, false);
        assert!(log.contains("[ci][--ignore-scripts][--no-audit][--no-fund]"), "{log}");
        assert_eq!(marks, [false, true]);
    }

    #[test]
    fn a_failed_install_leaves_no_copy_and_does_not_end_the_script() {
        let (log, marks) = recorded(&["requirements.txt", "package.json"], true, true);
        assert!(log.contains("[venv]") && log.contains("[ci]"), "{log}");
        assert_eq!(marks, [false, false]);
    }

    #[test]
    fn the_script_holds_the_hashes() {
        let text = script("/p", "/t", "/usr/bin/python3");
        assert!(text.contains("--hash=sha256:") && text.contains("\"integrity\": \"sha512-"));
        assert!(text.contains("timeout -k 5 900 '/usr/bin/python3' -I"));
    }
}
