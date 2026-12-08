//! The sandbox command in front of a step on a remote Linux device (R-077, R-053).

/// The words up to and including `--`, as the local gate sandbox builds them. The paths are
/// those of the remote device and only their text is read: nothing is resolved or run, and
/// no word is quoted for a shell.
/// `venv` and `node_modules` are the project's dependency folders. Of `uv` and `python3` only
/// those under the system folders are shown, so a venv's own python must be one of them.
/// `tools` are the installed check tool folders (`bandit-*` with a `bin`, `eslint-*` with its
/// rules): each is shown read-only, a bandit's `bin` leads the `PATH` after the project's own
/// and an eslint names `KAPEL_ESLINT` and `KAPEL_ESLINT_CONFIG`.
/// `None` means that a path is refused.
pub fn sandbox_words(
    home: &str,
    folder: &str,
    cargo_home: &str,
    build: &str,
    venv: Option<&str>,
    node_modules: Option<&str>,
    tools: &[&str],
) -> Option<Vec<String>> {
    let home_parts = parts(home)?;
    let folder_parts = parts(folder)?;
    let cargo_parts = parts(cargo_home)?;
    let build_parts = parts(build)?;
    for shown in [&folder_parts, &cargo_parts, &build_parts] {
        // The user's cargo home holds credentials: no given path may hold it or lie in it.
        let mut user = home_parts.clone();
        user.push(".cargo");
        if home_parts.starts_with(shown) || meet(shown, &user) {
            return None;
        }
    }
    if meet(&folder_parts, &cargo_parts) || meet(&build_parts, &cargo_parts) {
        return None;
    }
    // A dependency folder, by its plain name: no step may write it, and it holds no secrets.
    let shown = |path: &str| {
        let names = parts(path)?;
        let mut user = home_parts.clone();
        user.push(".cargo");
        let others = [&folder_parts, &build_parts, &cargo_parts, &user];
        let refused = home_parts.starts_with(&names) || others.iter().any(|other| meet(&names, other));
        (!refused).then(|| format!("/{}", names.join("/")))
    };
    let venv = match venv {
        Some(venv) => Some(shown(venv)?),
        None => None,
    };
    let modules = match node_modules {
        Some(modules) => Some((shown(modules)?, format!("{folder}/node_modules"))),
        None => None,
    };
    let tools = tools.iter().map(|tool| shown(tool)).collect::<Option<Vec<_>>>()?;
    // What leads the step's `PATH`, in this order.
    let venv_bin = venv.as_ref().map(|venv| format!("{venv}/bin"));
    let modules_bin = modules.as_ref().map(|(_, place)| format!("{place}/.bin"));
    let bins = tools.iter().map(|tool| format!("{tool}/bin"));
    let front: Vec<String> = venv_bin.into_iter().chain(modules_bin).chain(bins).collect();
    // `PATH` cannot name a folder with a separator.
    if front.iter().any(|folder| folder.contains(':')) {
        return None;
    }
    let path = format!("{home}/.cargo/bin:/usr/local/bin:/usr/bin:/bin");
    let inner = front
        .iter()
        .rev()
        .fold(path.clone(), |rest, lead| format!("{lead}:{rest}"));
    let mut words = Vec::new();
    let mut push = |more: &[&str]| words.extend(more.iter().map(|word| (*word).to_string()));
    push(&["env", "-i", &format!("PATH={path}"), "bwrap"]);
    push(&["--die-with-parent", "--new-session", "--unshare-all", "--clearenv"]);
    push(&["--ro-bind", "/usr", "/usr", "--ro-bind", "/etc", "/etc"]);
    for system in ["/bin", "/sbin", "/lib", "/lib64"] {
        push(&["--ro-bind-try", system, system]);
    }
    // The binds come after the private temp, because a bound folder may lie under /tmp.
    push(&[
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--dir",
        "/tmp/home",
    ]);
    let rustup = format!("{home}/.rustup");
    for toolchain in [
        format!("{home}/.cargo/bin"),
        rustup.clone(),
        format!("{cargo_home}/registry"),
        format!("{cargo_home}/git"),
    ] {
        push(&["--ro-bind-try", &toolchain, &toolchain]);
    }
    push(&["--bind", folder, folder, "--bind", build, build]);
    // After the writable binds, so that nothing can make them writable again.
    if let Some(venv) = &venv {
        push(&["--ro-bind", venv, venv]);
    }
    if let Some((modules, place)) = &modules {
        push(&["--ro-bind", modules, place]);
    }
    for tool in &tools {
        push(&["--ro-bind", tool, tool]);
    }
    for (name, value) in [
        ("PATH", inner.as_str()),
        ("HOME", "/tmp/home"),
        ("TMPDIR", "/tmp"),
        ("CARGO_HOME", cargo_home),
        ("RUSTUP_HOME", &rustup),
        ("CARGO_NET_OFFLINE", "true"),
        ("CARGO_TARGET_DIR", build),
    ] {
        push(&["--setenv", name, value]);
    }
    if let Some(venv) = &venv {
        push(&["--setenv", "VIRTUAL_ENV", venv]);
        push(&["--setenv", "UV_PROJECT_ENVIRONMENT", venv]);
        push(&["--setenv", "UV_NO_SYNC", "1"]);
    }
    if let Some(eslint) = tools.iter().find(|tool| tool.contains("/eslint-")) {
        for (name, file) in [
            ("ESLINT", "node_modules/.bin/eslint"),
            ("ESLINT_CONFIG", "eslint.config.mjs"),
        ] {
            push(&["--setenv", &format!("KAPEL_{name}"), &format!("{eslint}/{file}")]);
        }
    }
    push(&["--remount-ro", "/", "--chdir", folder, "--"]);
    Some(words)
}

/// `words` with the list folder `dir` shown read-only and `vars` set, before the closing words.
/// `None` if `dir` is refused.
pub fn list_words(mut words: Vec<String>, dir: &str, vars: &[(String, String)]) -> Option<Vec<String>> {
    parts(dir)?;
    let closing = words.split_off(words.len().checked_sub(5)?);
    words.extend(["--ro-bind", dir, dir].map(String::from));
    for (name, value) in vars {
        words.extend(["--setenv", name, value].map(String::from));
    }
    words.extend(closing);
    Some(words)
}

/// The names of an absolute path; `None` for a relative path, the root or a `..`.
fn parts(path: &str) -> Option<Vec<&str>> {
    let names = path.strip_prefix('/')?.split('/');
    let names: Vec<&str> = names.filter(|name| !matches!(*name, "" | ".")).collect();
    (!names.is_empty() && !names.contains(&"..")).then_some(names)
}

/// Whether one of two paths is the other or holds it.
fn meet(one: &[&str], other: &[&str]) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/user";
    const FOLDER: &str = "/work/unit";
    const CARGO: &str = "/work/cargo";
    const BUILD: &str = "/work/build";

    #[test]
    fn the_words_are_exact() {
        let expected = "env -i PATH=/home/user/.cargo/bin:/usr/local/bin:/usr/bin:/bin bwrap \
            --die-with-parent --new-session --unshare-all --clearenv \
            --ro-bind /usr /usr --ro-bind /etc /etc \
            --ro-bind-try /bin /bin --ro-bind-try /sbin /sbin \
            --ro-bind-try /lib /lib --ro-bind-try /lib64 /lib64 \
            --dev /dev --proc /proc --tmpfs /tmp --dir /tmp/home \
            --ro-bind-try /home/user/.cargo/bin /home/user/.cargo/bin \
            --ro-bind-try /home/user/.rustup /home/user/.rustup \
            --ro-bind-try /work/cargo/registry /work/cargo/registry \
            --ro-bind-try /work/cargo/git /work/cargo/git \
            --bind /work/unit /work/unit --bind /work/build /work/build \
            --setenv PATH /home/user/.cargo/bin:/usr/local/bin:/usr/bin:/bin \
            --setenv HOME /tmp/home --setenv TMPDIR /tmp \
            --setenv CARGO_HOME /work/cargo --setenv RUSTUP_HOME /home/user/.rustup \
            --setenv CARGO_NET_OFFLINE true --setenv CARGO_TARGET_DIR /work/build \
            --remount-ro / --chdir /work/unit --";
        let expected: Vec<&str> = expected.split_whitespace().collect();
        let words = sandbox_words(HOME, FOLDER, CARGO, BUILD, None, None, &[]).unwrap_or_default();
        assert_eq!(words, expected);
    }

    #[test]
    fn a_path_that_is_not_plain_and_absolute_is_refused() {
        for place in 0..4 {
            for bad in ["", "work/x", "/", "//./", "/work/../x", "/work/x/.."] {
                let mut paths = [HOME, FOLDER, CARGO, BUILD];
                paths[place] = bad;
                let [home, folder, cargo, build] = paths;
                assert_eq!(
                    sandbox_words(home, folder, cargo, build, None, None, &[]),
                    None,
                    "{place} {bad}"
                );
            }
        }
    }

    #[test]
    fn the_home_and_the_cargo_homes_are_guarded() {
        let refused = |folder, cargo, build| sandbox_words(HOME, folder, cargo, build, None, None, &[]).is_none();
        // The home, its parent, and the user's cargo home with its inside.
        for bad in [HOME, "/home/user/", "/home", "/home/user/.cargo", "/home/user/.cargo/x"] {
            assert!(refused(bad, CARGO, BUILD), "folder {bad}");
            assert!(refused(FOLDER, bad, BUILD), "cargo home {bad}");
            assert!(refused(FOLDER, CARGO, bad), "build {bad}");
        }
        for (folder, cargo) in [(CARGO, CARGO), ("/work/cargo/x", CARGO), (FOLDER, "/work/unit/x")] {
            assert!(refused(folder, cargo, BUILD), "folder {folder}, cargo home {cargo}");
        }
        for (build, cargo) in [(CARGO, CARGO), ("/work/cargo/x", CARGO), (BUILD, "/work/build/x")] {
            assert!(refused(FOLDER, cargo, build), "build {build}, cargo home {cargo}");
        }
        // A name that only begins alike, and folders in the home, are accepted.
        assert!(!refused("/work/cargo-unit", CARGO, BUILD));
        assert!(!refused("/home/user/unit", "/home/user/.cargo-own", "/home/user/build"));
    }

    #[test]
    fn the_dependency_folders_are_read_only_and_lead_the_path() {
        let (venv, modules) = (Some("/deps/venv/"), Some("/deps/node_modules"));
        let words = sandbox_words(HOME, FOLDER, CARGO, BUILD, venv, modules, &[]).unwrap_or_default();
        let line = words.join(" ");
        let binds = " --bind /work/build /work/build --ro-bind /deps/venv /deps/venv \
            --ro-bind /deps/node_modules /work/unit/node_modules --setenv ";
        assert!(line.contains(binds), "{line}");
        let path = " --setenv PATH /deps/venv/bin:/work/unit/node_modules/.bin:\
            /home/user/.cargo/bin:/usr/local/bin:/usr/bin:/bin --setenv ";
        assert!(line.contains(path), "{line}");
        let set = " --setenv VIRTUAL_ENV /deps/venv --setenv UV_PROJECT_ENVIRONMENT /deps/venv \
            --setenv UV_NO_SYNC 1 --remount-ro ";
        assert!(line.contains(set), "{line}");
    }

    #[test]
    fn a_dependency_folder_that_is_not_safe_is_refused() {
        let refused = |venv, modules| sandbox_words(HOME, FOLDER, CARGO, BUILD, venv, modules, &[]).is_none();
        for bad in [
            "deps",
            "/",
            "/deps/../x",
            HOME,
            "/home",
            "/home/user/.cargo/x",
            "/work",
            "/work/unit/x",
            "/work/build",
            "/work/cargo/x",
        ] {
            assert!(refused(Some(bad), None), "venv {bad}");
            assert!(refused(None, Some(bad)), "node_modules {bad}");
        }
        // Only a folder that `PATH` names must be free of its separator.
        assert!(refused(Some("/deps/a:b"), None));
        assert!(!refused(None, Some("/deps/a:b")));
        assert!(sandbox_words(HOME, "/work/a:b", CARGO, BUILD, None, Some("/deps/node_modules"), &[]).is_none());
    }

    #[test]
    fn the_tool_folders_are_read_only_and_name_eslint() {
        let tools = ["/t/bandit-1", "/t/eslint-2"];
        let words = sandbox_words(HOME, FOLDER, CARGO, BUILD, None, None, &tools).unwrap_or_default();
        let text = words.join(" ");
        assert!(text.contains("--ro-bind /t/bandit-1 /t/bandit-1 --ro-bind /t/eslint-2 /t/eslint-2"));
        assert!(text.contains("--setenv PATH /t/bandit-1/bin:/t/eslint-2/bin:/home/user/.cargo/bin"));
        assert!(text.contains("--setenv KAPEL_ESLINT /t/eslint-2/node_modules/.bin/eslint"));
        assert!(text.contains("--setenv KAPEL_ESLINT_CONFIG /t/eslint-2/eslint.config.mjs"));
    }
}
