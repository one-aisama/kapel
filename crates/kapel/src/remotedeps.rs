//! The shell script that installs the Python dependencies of a project on a remote Linux device (R-077, R-110).

use kapel_device::quote_sh;

/// The install, outside the sandbox and from `/`. `$D` is the project folder, `$V` the venv folder.
/// Links among the manifests are refused, as is a requirements line that is not a plain
/// requirement (an option other than `--hash`, a URL or a path). Only prebuilt packages are
/// taken and the project is never installed, so none of its code runs. `$V/done` marks a whole venv.
const INSTALL: &str = r#"
rm -rf "$V"; R=; for n in pyproject.toml uv.lock requirements*.txt; do test -L "$D/$n" && exit 1; done;
for f in "$D"/requirements*.txt; do test -f "$f" || continue; R="$R -r $f";
sed -E 's/#.*//; s/--hash=[^[:space:]\\]+//g; s/\\$//' "$f" | grep -Eq '(^|[[:space:]])-|/|@|:|\\|^[[:space:]]*[.]' && exit 1; done;
if test -f "$D/pyproject.toml" && command -v uv >/dev/null; then F=; test -f "$D/uv.lock" && F=--frozen;
UV_PROJECT_ENVIRONMENT="$V" UV_CACHE_DIR="$V-cache" timeout -k 5 900 uv --no-config sync --project "$D" --no-build --no-install-workspace --no-python-downloads --all-groups --all-extras --link-mode copy $F || exit 1;
elif test -n "$R"; then timeout -k 5 900 python3 -I -m venv "$V" && timeout -k 5 900 "$V/bin/python" -I -m pip --isolated install --only-binary=:all: --no-cache-dir --disable-pip-version-check $R || exit 1;
else exit 0; fi; touch "$V/done""#;

/// The script for the project in `folder` with its venv in `deps`.
pub fn script(folder: &str, deps: &str) -> String {
    format!(
        "D={}; V={};{}",
        quote_sh(folder),
        quote_sh(deps),
        INSTALL.replace('\n', " ")
    )
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// Whether the install of a project with `lines` (and a linked `uv.lock` if `link`) got as
    /// far as making the venv, which a stand-in `python3` records.
    fn reaches_python(lines: &str, link: bool) -> bool {
        let dir = std::env::temp_dir().join(format!("kapel-remotedeps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("requirements.txt"), lines).unwrap();
        let python = dir.join("bin/python3");
        std::fs::write(&python, "#!/bin/sh\ntouch \"$M\"\n").unwrap();
        std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
        if link {
            symlink("/etc/hostname", dir.join("uv.lock")).unwrap();
        }
        let script = script(dir.to_str().unwrap(), dir.join("deps").to_str().unwrap());
        let path = format!("{}/bin:/usr/bin:/bin", dir.display());
        let mut run = std::process::Command::new("sh");
        run.args(["-c", &script]).env("PATH", path).env("M", dir.join("made"));
        run.status().unwrap();
        let reached = dir.join("made").exists();
        std::fs::remove_dir_all(&dir).unwrap();
        reached
    }

    #[test]
    fn plain_requirements_reach_the_install() {
        let plain =
            "# note: https://x.test\nrequests==2.0 ; python_version >= '3.9' \\\n    --hash=sha256:ab\nnumpy~=1.2\n";
        assert!(reaches_python(plain, false));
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
        ] {
            assert!(!reaches_python(bad, false), "{bad}");
        }
        assert!(!reaches_python("demo==1\n", true));
    }

    #[test]
    fn the_install_takes_only_prebuilt_packages_and_never_the_project() {
        let script = script("/p", "/d");
        assert!(script.starts_with("D='/p'; V='/d';") && script.contains("--only-binary=:all:"));
        assert!(script.contains("--no-build --no-install-workspace"), "{script}");
    }
}
