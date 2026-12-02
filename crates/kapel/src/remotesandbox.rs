//! The sandbox command in front of a step on a remote Linux device (R-077, R-053).

/// The words up to and including `--`, as the local gate sandbox builds them. The paths are
/// those of the remote device and only their text is read: nothing is resolved or run, and
/// no word is quoted for a shell.
/// `None` means that a path is refused.
pub fn sandbox_words(home: &str, folder: &str, cargo_home: &str, build: &str) -> Option<Vec<String>> {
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
    let path = format!("{home}/.cargo/bin:/usr/local/bin:/usr/bin:/bin");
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
    for (name, value) in [
        ("PATH", path.as_str()),
        ("HOME", "/tmp/home"),
        ("TMPDIR", "/tmp"),
        ("CARGO_HOME", cargo_home),
        ("RUSTUP_HOME", &rustup),
        ("CARGO_NET_OFFLINE", "true"),
        ("CARGO_TARGET_DIR", build),
    ] {
        push(&["--setenv", name, value]);
    }
    push(&["--remount-ro", "/", "--chdir", folder, "--"]);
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
        let words = sandbox_words(HOME, FOLDER, CARGO, BUILD).unwrap_or_default();
        assert_eq!(words, expected);
    }

    #[test]
    fn a_path_that_is_not_plain_and_absolute_is_refused() {
        for place in 0..4 {
            for bad in ["", "work/x", "/", "//./", "/work/../x", "/work/x/.."] {
                let mut paths = [HOME, FOLDER, CARGO, BUILD];
                paths[place] = bad;
                let [home, folder, cargo, build] = paths;
                assert_eq!(sandbox_words(home, folder, cargo, build), None, "{place} {bad}");
            }
        }
    }

    #[test]
    fn the_home_and_the_cargo_homes_are_guarded() {
        let refused = |folder, cargo, build| sandbox_words(HOME, folder, cargo, build).is_none();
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
}
