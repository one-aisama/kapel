//! The shell script that installs the Python dependencies of a project on a remote Linux device (R-077, R-110).

use std::time::Duration;

use kapel_device::sshrun;
use kapel_device::{linux_script, quote_sh};

use crate::devlife::noted;
use crate::remoteclone::RemoteRepo;
use crate::remotemanifests::{Declared, read_declared, record_functions};
use crate::remoterun::deps_folder;

/// The exit code of the install when the Python part itself failed: no interpreter, no venv module or a failed package install.
pub const PYTHON_FAILED_EXIT: i32 = 87;

/// The longest one install step runs.
pub(crate) const STEP_SECS: u64 = 900;
/// How long `timeout` waits before it kills a step that did not end.
pub(crate) const KILL_SECS: u64 = 5;
/// The longest reading what the venv is made from runs.
const KEY_SECS: u64 = 60;
/// The longest the install script runs: that reading, then four steps in a row without uv: npm, making
/// the venv, the exported list and the declared requirements with the runners.
pub(crate) const INSTALL_SECS: u64 = KEY_SECS + 4 * STEP_SECS + 5 * KILL_SECS;
/// The longest the session script runs, with the copy of `node_modules` around the install.
const SESSION_SECS: u64 = INSTALL_SECS + 600;

/// The install, outside the sandbox and from `/`. `$D` is the project folder, `$V` the venv folder, `$R` the
/// runner names the gate steps run themselves, `$Q` the requirements every manifest declares, `$B` those beside
/// the pyproject, `$U` set when the pyproject needs uv. Links among the manifests are refused, as is a requirements
/// line that is not a plain requirement (an option other than `--hash`, a URL or a path). Only prebuilt
/// packages are taken and the project is never installed, so none of its code runs. `$V/done` marks a whole
/// venv and `$V/key` holds what it was made from: every manifest, the exported list of `remotelock` and the runner
/// names, so an equal one is kept. Without uv that list is installed first, then `$B` and the runners.
const INSTALL: &str = r#"
for n in "$D"/pyproject.toml "$D"/uv.lock "$D"/requirements*.txt "$D"/tox.ini "$D"/setup.cfg "$D"/Pipfile "$D"/setup.py; do test -L "$n" && exit 1; done;
K=$( { timeout -k "$J" "$H" cat "$D"/pyproject.toml "$D"/uv.lock "$D"/requirements*.txt "$D"/tox.ini "$D"/setup.cfg "$D"/Pipfile "$D"/setup.py "$V-cache/locked" 2>/dev/null; printf 'runners %s' "$R"; } | sha256sum );
if test -f "$V/done" && test "$(cat "$V/key" 2>/dev/null)" = "$K"; then exit 0; fi;
rm -rf "$V"; set --;
for f in "$D"/requirements*.txt; do test -f "$f" || continue;
LC_ALL=C grep -Eq '[^ -~[:blank:]]|[$]' "$f" && exit 1;
sed -E 's/(^|[[:space:]])#.*/ /; s/--hash=[^[:space:]\\]+//g; s/\\$//' "$f" | grep -Eq '(^|[[:space:]])-|/|@|:|\\|^[[:space:]]*[.]' && exit 1; done;
W=; test -f "$D/pyproject.toml" && command -v uv >/dev/null && W=1;
test -z "$U" || test -n "$W" || exit "$E";
T=; test -z "$W" && test -f "$D/pyproject.toml" && test -s "$V-cache/locked" && T="$V-cache/locked";
L="$V-cache/requirements"; mkdir -p "$V-cache" && rm -f "$L" && if test -n "$W$T"; then printf %s "$B"; else printf %s "$Q"; fi > "$L" || exit 1;
test -s "$L" && set -- -r "$L";
if test -n "$W"; then F=; test -f "$D/uv.lock" && F=--frozen;
UV_PROJECT_ENVIRONMENT="$V" UV_CACHE_DIR="$V-cache" timeout -k "$J" "$S" uv --no-config sync --python "$P" --project "$D" --no-build --no-install-workspace --no-python-downloads --all-groups --all-extras --link-mode copy $F || exit "$E";
test -n "$F" || test ! -f "$D/uv.lock" || { rm -f "$V-cache/given" && (cd "$D" && given "$D/uv.lock") > "$V-cache/given" || exit 1; };
test $# -gt 0 || test -n "$R" && { UV_CACHE_DIR="$V-cache" timeout -k "$J" "$S" uv --no-config pip install --only-binary :all: --link-mode copy "$@" --python "$V/bin/python" $R || exit "$E"; };
elif test $# -gt 0 || test -n "$R$T"; then I() { timeout -k "$J" "$S" "$V/bin/python" -I -m pip --isolated install --only-binary=:all: --no-cache-dir --disable-pip-version-check "$@"; };
timeout -k "$J" "$S" "$P" -I -m venv "$V" && { test -z "$T" || I -r "$T"; } && { test $# = 0 && test -z "$R" || I "$@" $R; } || exit "$E";
else exit 0; fi; touch "$V/done" && printf %s "$K" > "$V/key""#;

/// The install of the Node dependencies (a lock npm resolved goes to a folder without one), with the flags of `npmdeps` and from `/`. The two
/// manifests are copied to `$N`, which is also npm's home, so no `.npmrc` of the project is read.
const NODE: &str = r#"
N="$V-cache/node"; rm -rf "$N"; if test -f "$D/package.json"; then for n in package.json package-lock.json; do test -L "$D/$n" && exit 1; done;
mkdir -p "$N" && cp "$D/package.json" "$N/" || exit 1; X=install; test -f "$D/package-lock.json" && cp "$D/package-lock.json" "$N/" && X=ci;
(cd "$N" && HOME="$N" timeout -k "$J" "$S" npm $X --ignore-scripts --no-audit --no-fund --allow-git=none --allow-directory=none) || exit 1;
test -e "$D/package-lock.json" || test -L "$D/package-lock.json" || test ! -f "$N/package-lock.json" || cp -- "$N/package-lock.json" "$D/package-lock.json" || exit 1; fi;"#;

/// The script for the project in `folder` that declares `declared`, with its venv in `deps` made by the interpreter
/// `python`; the venv also holds the `runners`, which are names of `envrunners::RUNNERS`.
pub fn script_for(folder: &str, deps: &str, python: &str, runners: &[&str], declared: &Declared) -> String {
    format!(
        "D={}; V={}; P={}; R={}; Q={}; B={}; U={}; E={PYTHON_FAILED_EXIT}; S={STEP_SECS}; H={KEY_SECS}; J={KILL_SECS}; {}{}{}",
        quote_sh(folder),
        quote_sh(deps),
        quote_sh(python),
        quote_sh(&runners.join(" ")),
        quote_sh(&declared.all),
        quote_sh(&declared.beside),
        if declared.needs_uv { "1" } else { "''" },
        record_functions(),
        NODE.replace('\n', " "),
        INSTALL.replace('\n', " ")
    )
}

/// What the session script does around [`script`]: it runs the install only when the manifests
/// differ from those of the last good install (`$V.fp`), then puts the Node copy into the folder
/// (only when nothing is there) and keeps it out of the commits. It prints the `PATH` of the
/// device, then `v` for a whole venv and `n` for installed `node_modules`.
const SESSION: &str = r#"
for f in "$D"/pyproject.toml "$D"/uv.lock "$D"/requirements*.txt "$D"/tox.ini "$D"/setup.cfg "$D"/Pipfile "$D"/setup.py "$D"/package.json "$D"/package-lock.json; do if test -L "$f" || { test -e "$f" && ! test -f "$f"; }; then exit 1; fi; done;
M="$V-cache/node/node_modules"; F=$(cat "$D"/pyproject.toml "$D"/uv.lock "$D"/requirements*.txt "$D"/tox.ini "$D"/setup.cfg "$D"/Pipfile "$D"/setup.py "$D"/package.json "$D"/package-lock.json 2>/dev/null | sha256sum);
if test "$(cat "$V.fp" 2>/dev/null)" != "$F"; then rm -f "$V.fp"; L=; test -e "$D/uv.lock" || L=1; K=; test -e "$D/package-lock.json" || K=1; ( INSTALL ) >&2; R=$?; if test -n "$L"; then rm -f "$D/uv.lock"; fi; if test -n "$K"; then rm -f "$D/package-lock.json"; fi; test $R = 0 || exit $R; mkdir -p "$(dirname "$V")" && printf %s "$F" > "$V.fp" || exit 1; fi;
if test -d "$M"; then for n in .git .git/info .git/info/exclude; do test -L "$D/$n" && exit 1; done;
if ! test -e "$D/node_modules" && ! test -L "$D/node_modules"; then cp -a -- "$M" "$D/node_modules" || { rm -rf "$D/node_modules"; exit 1; }; fi;
mkdir -p "$D/.git/info" && { grep -qx node_modules "$D/.git/info/exclude" 2>/dev/null || printf '\nnode_modules\n' >> "$D/.git/info/exclude"; } || exit 1; fi;
printf '%s\n' "$PATH"; test -f "$V/done" && echo v; test -d "$M" && echo n; exit 0"#;

/// Installs, or reuses by fingerprint, the dependencies of the unit `folder` in the project store
/// of the device and returns the variables a session there gets: `PATH` with the venv first,
/// `VIRTUAL_ENV`, `UV_PROJECT_ENVIRONMENT`, `UV_NO_SYNC`, and `node_modules/.bin` on `PATH`
/// (R-077, R-057). Nothing declared gives none. It blocks for the install: call it off the core's turn.
pub fn session_words(remote: &RemoteRepo, folder: &str) -> Result<Vec<(String, String)>, String> {
    let venv = deps_folder(remote, folder);
    let declared = read_declared(remote, folder).map_err(|unread| unread.to_string())?;
    let install = script_for(folder, &venv, "/usr/bin/python3", &[], &declared);
    let text = SESSION.replace('\n', " ").replace("INSTALL", &install);
    let text = format!("cd / && D={}; V={}; {text}", quote_sh(folder), quote_sh(&venv));
    let limit = Duration::from_secs(SESSION_SECS);
    let done = noted(
        &remote.device.id,
        sshrun::run(&remote.device.target, &linux_script(&text), b"", limit),
    )
    .map_err(|e| e.to_string())?;
    if done.code != 0 {
        return Err(format!(
            "the session dependencies could not be prepared: {}",
            done.stderr
        ));
    }
    let out = String::from_utf8_lossy(&done.stdout);
    let mut lines = out.lines();
    let path = lines.next().unwrap_or_default();
    let marks: Vec<_> = lines.collect();
    let (mut vars, mut front, mut back) = (Vec::new(), Vec::new(), String::new());
    if marks.contains(&"v") {
        front.push(format!("{venv}/bin"));
        for name in ["VIRTUAL_ENV", "UV_PROJECT_ENVIRONMENT"] {
            vars.push((name.to_owned(), venv.clone()));
        }
        vars.push(("UV_NO_SYNC".to_owned(), "1".to_owned()));
    }
    if marks.contains(&"n") {
        // Behind the device's own entries: the folder is writable by the agent.
        back = format!(":{folder}/node_modules/.bin");
    }
    if !front.is_empty() || !back.is_empty() {
        front.push(path.to_owned());
        vars.push(("PATH".to_owned(), format!("{}{back}", front.join(":"))));
    }
    Ok(vars)
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod tests {
    use super::*;
    use crate::remotemanifests::declared_in;
    use crate::testdir::write_exec;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stand-in `timeout` in `dir/bin` that records the time of each step and only makes what the
    /// script needs from it; with `uv`, a `uv` is found beside it.
    pub(crate) fn stand_in_steps(dir: &std::path::Path, uv: bool) {
        use std::os::unix::fs::PermissionsExt;
        let timeout = format!(
            "echo \"$2 $3\" >> '{}/steps'\nshift 3\ncase \"$*\" in *' venv '*) for last; do :; done; mkdir -p \"$last/bin\";; *' sync '*) mkdir -p \"$UV_PROJECT_ENVIRONMENT\";; esac",
            dir.display()
        );
        let others = ["node", "npm"].into_iter().chain(uv.then_some("uv"));
        let tools = std::iter::once(("timeout", timeout.as_str())).chain(others.map(|name| (name, "")));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        for (name, body) in tools {
            std::fs::write(dir.join("bin").join(name), format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(dir.join("bin").join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// A path of `dir` alone: its `bin` and links to the plain tools the scripts need, so that
    /// what the machine has installed changes nothing.
    pub(crate) fn own_path(dir: &std::path::Path) -> String {
        let plain = dir.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        for tool in [
            "sh",
            "cat",
            "sha256sum",
            "stat",
            "timeout",
            "rm",
            "mkdir",
            "touch",
            "cp",
            "grep",
            "sed",
            "wc",
            "ls",
            "dirname",
        ] {
            let found = ["/usr/bin", "/bin"]
                .iter()
                .map(|at| std::path::Path::new(at).join(tool))
                .find(|path| path.exists());
            if !plain.join(tool).exists() {
                symlink(found.unwrap(), plain.join(tool)).unwrap();
            }
        }
        format!("{}:{}", dir.join("bin").display(), plain.display())
    }

    /// The seconds each step of `script` may take with the stand-ins of [`stand_in_steps`].
    pub(crate) fn spent(dir: &std::path::Path, script: &str) -> Vec<u64> {
        let path = own_path(dir);
        let script = script.replace(crate::remotetools::STEPS_PATH, &path);
        let status = std::process::Command::new("sh")
            .args(["-c", &script])
            .env("PATH", path)
            .env("HOME", dir)
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        let steps = std::fs::read_to_string(dir.join("steps")).unwrap_or_default();
        let seconds = |line: &str| line.split(' ').map(|word| word.parse::<u64>().unwrap()).sum();
        steps.lines().map(seconds).collect()
    }

    fn script(folder: &str, deps: &str, python: &str) -> String {
        script_with_runners(folder, deps, python, &[])
    }

    fn script_with_runners(folder: &str, deps: &str, python: &str, runners: &[&str]) -> String {
        let declared = declared_in(std::path::Path::new(folder)).unwrap_or_default();
        script_for(folder, deps, python, runners, &declared)
    }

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
        write_exec(&python, &format!("#!/bin/sh\n{made}")).unwrap();
        if let Some(link) = link {
            symlink("/etc/hostname", dir.join(link)).unwrap();
        }
        let deps = dir.join("deps");
        let script = script(dir.to_str().unwrap(), deps.to_str().unwrap(), python.to_str().unwrap());
        let mut run = std::process::Command::new("sh");
        run.args(["-c", &script])
            .env("PATH", own_path(&dir))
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
    fn a_file_name_with_a_space_still_installs_its_requirements() {
        let log = reaches_python("requirements x.txt", "demo==1\n", None).unwrap();
        assert!(
            log.contains("[-r][") && log.contains("deps-cache/requirements]"),
            "{log}"
        );
    }

    #[test]
    fn the_install_takes_only_prebuilt_packages_and_never_the_project() {
        let script = script("/p", "/d", "/usr/bin/python3");
        assert!(script.starts_with("D='/p'; V='/d'; P='/usr/bin/python3';"));
        assert!(script.contains("--only-binary=:all:") && script.contains("--python \"$P\""));
        assert!(script.contains("--no-build --no-install-workspace"), "{script}");
    }

    /// What a stand-in npm recorded for the install of a project that holds `package.json` and,
    /// if `lock`, a lock file; `None` if npm never ran.
    fn npm_run(lock: bool, link: bool) -> Option<String> {
        let dir = std::env::temp_dir().join(format!("kapel-remotedeps-node-{}-{lock}{link}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("package.json"), "{}").unwrap();
        if lock {
            std::fs::write(dir.join("package-lock.json"), "{}").unwrap();
        }
        if link {
            symlink("/etc/hostname", dir.join("package-lock.json")).unwrap();
        }
        let npm = dir.join("bin/npm");
        write_exec(
            &npm,
            "#!/bin/sh\nprintf '[%s]' \"$@\" >> \"$M\"; printf '{%s}' \"$HOME\" >> \"$M\"; mkdir node_modules\n",
        )
        .unwrap();
        let script = script(
            dir.to_str().unwrap(),
            dir.join("deps").to_str().unwrap(),
            "/usr/bin/python3",
        );
        let mut run = std::process::Command::new("sh");
        run.args(["-c", &script])
            .env("PATH", own_path(&dir))
            .env("M", dir.join("made"));
        run.status().unwrap();
        let made = std::fs::read_to_string(dir.join("made")).ok();
        let modules = dir.join("deps-cache/node/node_modules").is_dir();
        assert_eq!(modules, made.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
        made
    }

    #[test]
    fn the_node_install_runs_npm_with_the_flags_in_a_copy_that_is_its_home() {
        let flags = "[--ignore-scripts][--no-audit][--no-fund][--allow-git=none][--allow-directory=none]";
        let with_lock = npm_run(true, false).unwrap();
        assert!(with_lock.starts_with(&format!("[ci]{flags}{{")), "{with_lock}");
        assert!(with_lock.contains("deps-cache/node}"), "{with_lock}");
        assert!(npm_run(false, false).unwrap().starts_with("[install]"));
    }

    #[test]
    fn the_gate_script_gives_npms_lock_to_a_clone_without_one_and_keeps_an_existing_lock() {
        for had in [false, true] {
            let dir = std::env::temp_dir().join(format!("kapel-remotedeps-lock-{}-{had}", std::process::id()));
            std::fs::create_dir_all(dir.join("bin")).unwrap();
            std::fs::write(dir.join("package.json"), "{}").unwrap();
            if had {
                std::fs::write(dir.join("package-lock.json"), "mine").unwrap();
            }
            let npm = dir.join("bin/npm");
            write_exec(&npm, "#!/bin/sh\necho resolved > package-lock.json\n").unwrap();
            let script = script(
                dir.to_str().unwrap(),
                dir.join("deps").to_str().unwrap(),
                "/usr/bin/python3",
            );
            std::process::Command::new("sh")
                .args(["-c", &script])
                .env("PATH", own_path(&dir))
                .status()
                .unwrap();
            let lock = std::fs::read_to_string(dir.join("package-lock.json")).unwrap();
            assert_eq!(lock, if had { "mine" } else { "resolved\n" });
            assert!(
                !std::fs::symlink_metadata(dir.join("package-lock.json"))
                    .unwrap()
                    .is_symlink()
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_linked_lock_file_is_refused() {
        assert!(npm_run(false, true).is_none());
    }

    /// A remote of a stand-in ssh that runs the command in the local sh, with stand-ins `uv` and
    /// `npm` in front on `PATH`; each run of them adds a line to `runs`. The device root is `dir`.
    fn device(dir: &std::path::Path) -> RemoteRepo {
        use kapel_device::sshconfig::SshDevice;
        use kapel_device::{DeviceId, Kind, SshTarget};
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        own_path(dir);
        let tools = [
            (
                "ssh",
                "for last; do :; done\nHOME=\"$(dirname \"$0\")\" PATH=\"$(dirname \"$0\")/bin:$(dirname \"$0\")/plain\" exec sh -c \"$last\"",
            ),
            (
                "bin/uv",
                "echo uv >> \"$(dirname \"$0\")/../runs\"; echo Resolved; mkdir -p \"$UV_PROJECT_ENVIRONMENT\"\nwhile [ $# -gt 1 ]; do [ \"$1\" = --project ] && : > \"$2/uv.lock\"; shift; done",
            ),
            (
                "bin/npm",
                "echo npm >> \"$(dirname \"$0\")/../runs\"; echo added 3 packages; mkdir -p node_modules/.bin; echo resolved > package-lock.json",
            ),
        ];
        for (name, body) in tools {
            write_exec(&dir.join(name), &format!("#!/bin/sh\n{body}\n")).unwrap();
        }
        let target = SshTarget::new("builder", "host.example", dir.join("key"), None).unwrap();
        RemoteRepo {
            device: SshDevice {
                id: DeviceId::new("dev-a").unwrap(),
                target: target.with_program(dir.join("ssh").to_str().unwrap()),
                root: dir.to_str().unwrap().into(),
                projects: vec!["proj-a".into()],
                env_version: "0.1".into(),
                kind: Kind::Own,
                limiter: vec![],
                busy_code: 78,
            },
            os: kapel_device::Os::Linux,
            project: "proj-a".into(),
        }
    }

    #[test]
    fn declared_dependencies_give_the_words_a_copy_and_an_exclude_and_are_reused() {
        let dir = std::env::temp_dir().join(format!("kapel-remotedeps-session-{}", std::process::id()));
        let remote = device(&dir);
        let folder = dir.join("unit");
        std::fs::create_dir_all(folder.join(".git")).unwrap();
        assert_eq!(session_words(&remote, folder.to_str().unwrap()), Ok(Vec::new()));
        std::fs::write(folder.join("pyproject.toml"), "[project]\n").unwrap();
        std::fs::write(folder.join("package.json"), "{}").unwrap();
        let words = session_words(&remote, folder.to_str().unwrap()).unwrap();
        let word = |name: &str| {
            words
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let venv = deps_folder(&remote, folder.to_str().unwrap());
        assert_eq!(word("VIRTUAL_ENV"), Some(venv.clone()));
        assert_eq!(word("UV_PROJECT_ENVIRONMENT"), Some(venv.clone()));
        assert_eq!(word("UV_NO_SYNC"), Some("1".into()));
        let bins = format!("{venv}/bin:");
        assert!(word("PATH").unwrap().starts_with(&bins), "{words:?}");
        assert!(
            word("PATH")
                .unwrap()
                .ends_with(&format!(":{}/node_modules/.bin", folder.display())),
            "{words:?}"
        );
        assert!(folder.join("node_modules/.bin").is_dir());
        assert!(!folder.join("uv.lock").exists());
        assert!(!folder.join("package-lock.json").exists());
        assert!(!word("PATH").unwrap().contains("added"), "{words:?}");
        let exclude = std::fs::read_to_string(folder.join(".git/info/exclude")).unwrap();
        assert!(exclude.lines().any(|line| line == "node_modules"));
        assert_eq!(session_words(&remote, folder.to_str().unwrap()), Ok(words));
        assert_eq!(std::fs::read_to_string(dir.join("runs")).unwrap(), "npm\nuv\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_linked_manifest_is_refused_without_reading_it() {
        let dir = std::env::temp_dir().join(format!("kapel-remotedeps-linked-{}", std::process::id()));
        let remote = device(&dir);
        let folder = dir.join("unit");
        std::fs::create_dir_all(&folder).unwrap();
        symlink("/dev/zero", folder.join("pyproject.toml")).unwrap();
        assert!(session_words(&remote, folder.to_str().unwrap()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// [`own_path`], without the folder of the stand-ins when `uv` is not to be found.
    fn path_with(dir: &std::path::Path, uv: bool) -> String {
        let path = own_path(dir);
        match uv {
            true => path,
            false => dir.join("plain").display().to_string(),
        }
    }

    /// What the stand-ins recorded in each of the runs of the install of a project made of `declared`, a
    /// file by name and text, in one folder, once for each list of `runners`; with `uv`, a stand-in `uv` is first on `PATH`.
    fn runs_with(declared: Option<(&str, &str)>, uv: bool, runners: &[&[&str]]) -> Vec<String> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kapel-remotedeps-runners-{}-{n}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let record = "printf '[%s]' \"$@\" >> \"$M\"\necho >> \"$M\"\n";
        let tools = [
            (
                "bin/python3",
                format!("if [ \"$3\" = venv ]; then mkdir -p \"$4/bin\"; cp \"$0\" \"$4/bin/python\"; fi\n{record}"),
            ),
            (
                "bin/uv",
                format!("test -z \"$UV_PROJECT_ENVIRONMENT\" || mkdir -p \"$UV_PROJECT_ENVIRONMENT\"\n{record}"),
            ),
        ];
        for (name, body) in tools {
            write_exec(&dir.join(name), &format!("#!/bin/sh\n{body}")).unwrap();
        }
        if let Some((name, text)) = declared {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let python = dir.join("bin/python3");
        let deps = dir.join("deps");
        let path = path_with(&dir, uv);
        let mut logs = Vec::new();
        for list in runners {
            drop(std::fs::remove_file(dir.join("made")));
            let script = script_with_runners(
                dir.to_str().unwrap(),
                deps.to_str().unwrap(),
                python.to_str().unwrap(),
                list,
            );
            let mut run = std::process::Command::new("sh");
            run.args(["-c", &script]).env("PATH", &path).env("M", dir.join("made"));
            run.status().unwrap();
            logs.push(std::fs::read_to_string(dir.join("made")).unwrap_or_default());
        }
        std::fs::remove_dir_all(&dir).unwrap();
        logs
    }

    #[test]
    fn the_runners_are_installed_with_the_requirements_by_pip() {
        let logs = runs_with(Some(("requirements.txt", "demo==1\n")), false, &[&["pytest", "ruff"]]);
        assert!(
            logs[0].trim_end().ends_with("[pytest][ruff]") && logs[0].contains("[-r]["),
            "{logs:?}"
        );
        assert!(logs[0].contains("[--only-binary=:all:]"), "{logs:?}");
    }

    const ROUTES: [(&str, &str); 6] = [
        (
            "pyproject.toml",
            "[project]\nname = \"demo\"\ndependencies = [\"tabulate>=0.9\"]\n",
        ),
        ("requirements.txt", "requests==2\n"),
        ("tox.ini", "[testenv]\ndeps =\n    pytest-cov\n"),
        ("setup.cfg", "[options]\ntests_require = hypothesis\n"),
        ("Pipfile", "[dev-packages]\nfreezegun = \"*\"\n"),
        ("setup.py", "setup(tests_require=[\"mock\"])\n"),
    ];

    /// The log of each of three installs of the project of [`ROUTES`] where the manifest `name` has `text` from the
    /// second install on, and the requirements file the last one wrote; the third install changes nothing.
    fn route_installs(uv: bool, name: &str, text: &str) -> (Vec<String>, String) {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kapel-remotedeps-routes-{}-{n}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let record = "printf '[%s]' \"$@\" >> \"$M\"\necho >> \"$M\"\n";
        let make = "if [ \"$3\" = venv ]; then mkdir -p \"$4/bin\"; cp \"$0\" \"$4/bin/python\"; fi\n";
        let uv_body = "test -z \"$UV_PROJECT_ENVIRONMENT\" || mkdir -p \"$UV_PROJECT_ENVIRONMENT\"\n";
        for (file, body) in [
            ("bin/python3", format!("{make}{record}")),
            ("bin/uv", format!("{uv_body}{record}")),
        ] {
            write_exec(&dir.join(file), &format!("#!/bin/sh\n{body}")).unwrap();
        }
        for (file, body) in ROUTES {
            std::fs::write(dir.join(file), body).unwrap();
        }
        let path = path_with(&dir, uv);
        let python = dir.join("bin/python3");
        let mut logs = Vec::new();
        for round in 0..3 {
            if round == 1 {
                std::fs::write(dir.join(name), text).unwrap();
            }
            drop(std::fs::remove_file(dir.join("made")));
            let script = script(
                dir.to_str().unwrap(),
                dir.join("deps").to_str().unwrap(),
                python.to_str().unwrap(),
            );
            let mut run = std::process::Command::new("sh");
            run.args(["-c", &script])
                .env("PATH", &path)
                .env("M", dir.join("made"))
                .status()
                .unwrap();
            logs.push(std::fs::read_to_string(dir.join("made")).unwrap_or_default());
        }
        let listed = std::fs::read_to_string(dir.join("deps-cache/requirements")).unwrap_or_default();
        std::fs::remove_dir_all(&dir).unwrap();
        (logs, listed)
    }

    #[test]
    fn without_uv_every_route_is_installed_a_changed_manifest_installs_again_and_an_equal_one_does_not() {
        let (logs, listed) = route_installs(false, "tox.ini", "[testenv]\ndeps =\n    pytest-cov\n    coverage\n");
        for name in [
            "tabulate>=0.9",
            "requests==2",
            "pytest-cov",
            "coverage",
            "hypothesis",
            "freezegun",
            "mock",
        ] {
            assert!(listed.contains(name), "{name}: {listed}");
        }
        let installed: Vec<bool> = logs.iter().map(|log| log.contains("[pip]")).collect();
        assert_eq!(installed, [true, true, false], "{logs:?}");
        assert!(logs[0].contains("[--only-binary=:all:]"), "{logs:?}");
    }

    #[test]
    fn with_uv_the_pyproject_is_synced_and_the_other_routes_are_installed_after_it() {
        let (logs, listed) = route_installs(true, "setup.cfg", "[options]\ntests_require = hypothesis, nose2\n");
        assert!(
            logs[0].lines().next().is_some_and(|line| line.contains("[sync]")),
            "{logs:?}"
        );
        let pip = logs[0].lines().nth(1).unwrap_or_default();
        assert!(
            pip.contains("[pip][install][--only-binary][:all:]") && pip.contains("[-r]["),
            "{logs:?}"
        );
        for name in ["requests==2", "pytest-cov", "hypothesis", "freezegun", "mock"] {
            assert!(listed.contains(name), "{name}: {listed}");
        }
        assert!(!listed.contains("tabulate"), "{listed}");
        let installed: Vec<bool> = logs.iter().map(|log| !log.is_empty()).collect();
        assert_eq!(installed, [true, true, false], "{logs:?}");
    }

    #[test]
    fn a_pyproject_only_uv_takes_is_synced_by_uv_and_refused_where_uv_is_absent() {
        let sources = "[project]\nname = \"demo\"\ndependencies = [\"a\"]\n[tool.uv.sources]\na = { path = \"x\" }\n";
        let wheel = "[project]\nname = \"demo\"\ndependencies = [\"a @ https://x.test/a-1.0-py3-none-any.whl\"]\n";
        for pyproject in [sources, wheel] {
            let (logs, _) = route_installs(false, "pyproject.toml", pyproject);
            assert!(logs[1].is_empty(), "{logs:?}");
            let (logs, _) = route_installs(true, "pyproject.toml", pyproject);
            assert!(logs[1].contains("[sync]") && logs[2].is_empty(), "{logs:?}");
        }
    }

    #[test]
    fn runners_alone_make_a_venv_and_nothing_at_all_makes_none() {
        let alone = runs_with(None, false, &[&["ruff"]]);
        assert!(alone[0].contains("[venv]") && alone[0].contains("[ruff]"), "{alone:?}");
        assert_eq!(runs_with(None, false, &[&[]]), [""]);
    }

    #[test]
    fn a_changed_runner_list_installs_again_and_an_equal_one_does_not() {
        let list: [&[&str]; 4] = [&["ruff"], &["ruff"], &["pytest", "ruff"], &["pytest", "ruff"]];
        let logs = runs_with(Some(("requirements.txt", "demo==1\n")), false, &list);
        let installed: Vec<bool> = logs.iter().map(|log| !log.is_empty()).collect();
        assert_eq!(installed, [true, false, true, false], "{logs:?}");
        assert!(logs[2].contains("[pytest][ruff]"), "{logs:?}");
    }

    #[test]
    fn with_uv_the_runners_are_installed_after_the_sync_with_prebuilt_packages() {
        let logs = runs_with(
            Some(("pyproject.toml", "[project]\n")),
            true,
            &[&["pytest"], &["pytest"], &["pytest", "mypy"]],
        );
        let lines: Vec<_> = logs[0].lines().collect();
        assert!(lines[0].contains("[sync]"), "{logs:?}");
        let pip = [
            "[--no-config]",
            "[pip]",
            "[install]",
            "[--only-binary]",
            "[:all:]",
            "[--link-mode]",
            "[copy]",
        ];
        assert!(
            pip.iter().all(|word| lines[1].contains(word)) && lines[1].ends_with("[pytest]"),
            "{logs:?}"
        );
        assert!(
            logs[1].is_empty() && logs[2].lines().last().unwrap().ends_with("[pytest][mypy]"),
            "{logs:?}"
        );
    }

    #[test]
    fn the_steps_of_every_path_of_the_install_fit_inside_its_limit() {
        for (uv, locked, steps) in [(true, false, 4), (false, true, 5), (false, false, 4)] {
            let dir = std::env::temp_dir().join(format!("kapel-remotedeps-budget-{}-{uv}{locked}", std::process::id()));
            std::fs::create_dir_all(dir.join("bin")).unwrap();
            std::fs::create_dir_all(dir.join("deps-cache")).unwrap();
            if locked {
                std::fs::write(dir.join("deps-cache/locked"), "demo==1\n").unwrap();
            }
            for name in ["pyproject.toml", "package.json"] {
                std::fs::write(dir.join(name), "").unwrap();
            }
            std::fs::write(dir.join("requirements.txt"), "demo==1\n").unwrap();
            stand_in_steps(&dir, uv);
            let script = script_with_runners(
                dir.to_str().unwrap(),
                dir.join("deps").to_str().unwrap(),
                "/usr/bin/python3",
                &["pytest"],
            );
            let spent = spent(&dir, &script);
            assert_eq!(spent.len(), steps, "{uv} {locked} {spent:?}");
            assert!(spent.iter().sum::<u64>() <= INSTALL_SECS, "{spent:?}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_missing_interpreter_and_a_failed_package_install_end_with_the_python_exit() {
        let dir = std::env::temp_dir().join(format!("kapel-remotedeps-exit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("requirements.txt"), "demo==1\n").unwrap();
        let exit_with = |python: &str| {
            let script = script(dir.to_str().unwrap(), dir.join("deps").to_str().unwrap(), python);
            let mut run = std::process::Command::new("sh");
            let status = run.args(["-c", &script]).env("PATH", own_path(&dir)).status().unwrap();
            status.code()
        };
        assert_eq!(exit_with("/none/python3"), Some(PYTHON_FAILED_EXIT));
        let failing = dir.join("failing");
        write_exec(&failing, "#!/bin/sh\nexit 1\n").unwrap();
        assert_eq!(exit_with(failing.to_str().unwrap()), Some(PYTHON_FAILED_EXIT));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
