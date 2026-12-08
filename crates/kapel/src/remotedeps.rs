//! The shell script that installs the Python dependencies of a project on a remote Linux device (R-077, R-110).

use kapel_device::quote_sh;

/// The install, outside the sandbox and from `/`. `$D` is the project folder, `$V` the venv folder.
/// Links among the manifests are refused, as is a requirements line that is not a plain
/// requirement (an option other than `--hash`, a URL or a path). Only prebuilt packages are
/// taken and the project is never installed, so none of its code runs. `$V/done` marks a whole venv.
const INSTALL: &str = r#"
rm -rf "$V"; set --; for n in "$D"/pyproject.toml "$D"/uv.lock "$D"/requirements*.txt; do test -L "$n" && exit 1; done;
for f in "$D"/requirements*.txt; do test -f "$f" || continue; set -- "$@" -r "$f";
LC_ALL=C grep -Eq '[^ -~[:blank:]]|[$]' "$f" && exit 1;
sed -E 's/(^|[[:space:]])#.*/ /; s/--hash=[^[:space:]\\]+//g; s/\\$//' "$f" | grep -Eq '(^|[[:space:]])-|/|@|:|\\|^[[:space:]]*[.]' && exit 1; done;
if test -f "$D/pyproject.toml" && command -v uv >/dev/null; then F=; test -f "$D/uv.lock" && F=--frozen;
UV_PROJECT_ENVIRONMENT="$V" UV_CACHE_DIR="$V-cache" timeout -k 5 900 uv --no-config sync --python "$P" --project "$D" --no-build --no-install-workspace --no-python-downloads --all-groups --all-extras --link-mode copy $F || exit 1;
elif test $# -gt 0; then timeout -k 5 900 "$P" -I -m venv "$V" && timeout -k 5 900 "$V/bin/python" -I -m pip --isolated install --only-binary=:all: --no-cache-dir --disable-pip-version-check "$@" || exit 1;
else exit 0; fi; touch "$V/done""#;

/// The script for the project in `folder` with its venv in `deps`, made by the interpreter `python`.
pub fn script(folder: &str, deps: &str, python: &str) -> String {
    format!(
        "D={}; V={}; P={};{}",
        quote_sh(folder),
        quote_sh(deps),
        quote_sh(python),
        INSTALL.replace('\n', " ")
    )
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// What a stand-in interpreter recorded for the install of a project whose requirements file
    /// `name` holds `lines` (and with a link `link` to a file): `None` if it was never reached.
    fn reaches_python(name: &str, lines: &str, link: Option<&str>) -> Option<String> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kapel-remotedeps-{}-{n}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join(name), lines).unwrap();
        let python = dir.join("bin/python3");
        let made = "if [ \"$3\" = venv ]; then mkdir -p \"$4/bin\"; cp \"$0\" \"$4/bin/python\"; fi\nprintf '[%s]' \"$@\" >> \"$M\"\n";
        std::fs::write(&python, format!("#!/bin/sh\n{made}")).unwrap();
        std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
        if let Some(link) = link {
            symlink("/etc/hostname", dir.join(link)).unwrap();
        }
        let deps = dir.join("deps");
        let script = script(dir.to_str().unwrap(), deps.to_str().unwrap(), python.to_str().unwrap());
        let mut run = std::process::Command::new("sh");
        run.args(["-c", &script])
            .env("PATH", "/usr/bin:/bin")
            .env("M", dir.join("made"));
        run.status().unwrap();
        let reached = std::fs::read_to_string(dir.join("made")).ok();
        std::fs::remove_dir_all(&dir).unwrap();
        reached
    }

    #[test]
    fn plain_requirements_reach_the_install() {
        let plain =
            "# note: https://x.test\nrequests==2.0 ; python_version >= '3.9' \\\n    --hash=sha256:ab\nnumpy~=1.2\n";
        assert!(reaches_python("requirements.txt", plain, None).is_some());
    }

    #[test]
    fn options_urls_paths_and_links_are_refused() {
        for bad in [
            "-e .\n",
            "--index-url x\n",
            "a --pre\n",
            "a @ https://x.test/a.whl\n",
            "./a\n",
            "sub/a\n",
            "-r other.txt\n",
            "a==1 --hash=sha256:0#x --no-binary evil\n",
            "a\x1c--no-binary evil\n",
            "a${VAR}\n",
        ] {
            assert!(reaches_python("requirements.txt", bad, None).is_none(), "{bad}");
        }
        assert!(reaches_python("requirements.txt", "demo==1\n", Some("uv.lock")).is_none());
        assert!(reaches_python("requirements.txt", "demo==1\n", Some("requirements-dev.txt")).is_none());
    }

    #[test]
    fn a_file_name_with_a_space_stays_one_argument() {
        let log = reaches_python("requirements x.txt", "demo==1\n", None).unwrap();
        assert!(log.contains("[-r][") && log.contains("/requirements x.txt]"), "{log}");
    }

    #[test]
    fn the_install_takes_only_prebuilt_packages_and_never_the_project() {
        let script = script("/p", "/d", "/usr/bin/python3");
        assert!(script.starts_with("D='/p'; V='/d'; P='/usr/bin/python3';"));
        assert!(script.contains("--only-binary=:all:") && script.contains("--python \"$P\""));
        assert!(script.contains("--no-build --no-install-workspace"), "{script}");
    }
}
