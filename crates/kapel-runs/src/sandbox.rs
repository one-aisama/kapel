//! Gate sandbox: the bubblewrap command with only the step's folders writable (R-077, R-053).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use crate::host::Host;
use crate::prepare::Prepare;

/// The step's home folder, new and empty in its private temp.
const HOME: &str = "/tmp/home";

/// The build folder of a gate step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildDir {
    /// The project's environment variable for the build folder, such as `CARGO_TARGET_DIR`.
    pub var: String,
    pub path: PathBuf,
}

/// The bubblewrap sandbox of a gate step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sandbox {
    pub program: PathBuf,
    pub build: Option<BuildDir>,
    /// What is taken from the caller.
    pub host: Host,
    /// The variables a step declares.
    pub vars: BTreeMap<String, String>,
    /// What the program runs once per gate, in order, before the steps: outside the sandbox,
    /// with `host`.
    pub prepare: Vec<Prepare>,
}

impl Default for Sandbox {
    fn default() -> Self {
        Self {
            program: PathBuf::from("bwrap"),
            build: None,
            host: Host::from_env(),
            vars: BTreeMap::new(),
            prepare: vec![Prepare::CargoFetch],
        }
    }
}

impl Sandbox {
    /// The words up to and including `--`. There is no network, and the environment is
    /// built from `host`, `vars` and the build variable only. Of the files, a step sees the
    /// system folders and the toolchains, all read-only, and can write only to `folder`, the
    /// build folder and a private temp (and the private `/dev`).
    /// `None` means that a path is refused.
    pub fn command_line(&self, folder: &Path) -> Option<Vec<OsString>> {
        if !folder.is_absolute() {
            return None;
        }
        let real_folder = fs::canonicalize(folder).ok()?;
        let home = fs::canonicalize(&self.host.home).ok();
        let holds_home = |real: &Path| home.as_ref().is_some_and(|home| home.starts_with(real));
        // The cargo home holds credentials: a writable folder must not hold it or lie in it.
        let cargo = fs::canonicalize(&self.host.cargo_home).ok();
        let meets_cargo = |real: &Path| {
            let meets = |cargo: &PathBuf| cargo.starts_with(real) || real.starts_with(cargo);
            cargo.as_ref().is_some_and(meets)
        };
        if real_folder == Path::new("/") || holds_home(&real_folder) || meets_cargo(&real_folder) {
            return None;
        }
        // `env -i`: a step can read the environment of bwrap's own process in `/proc`.
        let mut path = OsString::from("PATH=");
        path.push(&self.host.path);
        let mut words = vec!["env".into(), "-i".into(), path, (&self.program).into()];
        push(
            &mut words,
            &["--die-with-parent", "--new-session", "--unshare-all", "--clearenv"],
        );
        push(&mut words, &["--ro-bind", "/usr", "/usr", "--ro-bind", "/etc", "/etc"]);
        for system in ["/bin", "/sbin", "/lib", "/lib64"] {
            match fs::read_link(system) {
                Ok(target) => words.extend(["--symlink".into(), target.into(), system.into()]),
                Err(_) => push(&mut words, &["--ro-bind-try", system, system]),
            }
        }
        // The binds come after the private temp, because a bound folder may lie under /tmp.
        push(
            &mut words,
            &["--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--dir", HOME],
        );
        for toolchain in self.host.toolchains() {
            bind(&mut words, "--ro-bind", &toolchain);
        }
        bind(&mut words, "--bind", folder);
        // No extra bind under the folder: a link inside it that leads outside is then
        // never made writable.
        if let Some(build) = &self.build {
            if !build.path.is_absolute() {
                return None;
            }
            if !build.path.starts_with(folder) {
                // A trailing slash would make symlink_metadata follow a link.
                let path: PathBuf = build.path.components().collect();
                let real = fs::canonicalize(&path).ok()?;
                if !fs::symlink_metadata(&path).ok()?.is_dir()
                    || real_folder.starts_with(&real)
                    || holds_home(&real)
                    || meets_cargo(&real)
                {
                    return None;
                }
                bind(&mut words, "--bind", &build.path);
            }
        }
        setenv(&mut words, "PATH", &self.host.path);
        setenv(&mut words, "HOME", HOME);
        setenv(&mut words, "TMPDIR", "/tmp");
        if let Some(lang) = &self.host.lang {
            setenv(&mut words, "LANG", lang);
        }
        setenv(&mut words, "CARGO_HOME", &self.host.cargo_home);
        setenv(&mut words, "RUSTUP_HOME", &self.host.rustup_home);
        setenv(&mut words, "CARGO_NET_OFFLINE", "true");
        for (name, value) in &self.vars {
            setenv(&mut words, name, value);
        }
        if let Some(build) = &self.build {
            setenv(&mut words, &build.var, &build.path);
        }
        push(&mut words, &["--remount-ro", "/", "--chdir"]);
        words.push(folder.into());
        push(&mut words, &["--"]);
        Some(words)
    }
}

fn push(words: &mut Vec<OsString>, more: &[&str]) {
    words.extend(more.iter().map(OsString::from));
}

/// Shows `path` inside the sandbox at the same place.
fn bind(words: &mut Vec<OsString>, how: &str, path: &Path) {
    words.extend([how.into(), path.into(), path.into()]);
}

fn setenv(words: &mut Vec<OsString>, name: &str, value: impl AsRef<OsStr>) {
    words.extend(["--setenv".into(), name.into(), value.as_ref().into()]);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        /// A fresh folder holding the step folder `unit` and a folder `build` beside it.
        fn new(test: &str) -> std::io::Result<Self> {
            let name = format!("kapel-sandbox-{}-{test}", std::process::id());
            let root = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(root.0.join("unit"))?;
            fs::create_dir_all(root.0.join("build"))?;
            Ok(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    fn words(folder: &Path, build: Option<&Path>) -> Option<String> {
        let sandbox = Sandbox {
            build: build.map(|path| BuildDir {
                var: "OUT_DIR".to_string(),
                path: path.to_path_buf(),
            }),
            ..Sandbox::default()
        };
        let words = sandbox.command_line(folder)?;
        Some(words.join(" ".as_ref()).to_string_lossy().into_owned())
    }

    #[test]
    fn without_build_only_the_folder_is_writable() -> std::io::Result<()> {
        let temp = Temp::new("plain")?;
        let folder = temp.0.join("unit");
        let line = words(&folder, None).unwrap();
        assert!(line.starts_with("env -i PATH="));
        assert!(line.contains(" --unshare-all --clearenv --ro-bind /usr /usr "));
        assert!(!line.contains("--share-net") && !line.contains(" --ro-bind / / "));
        assert_eq!(line.matches(" --bind ").count(), 1);
        let bind = format!(" --bind {0} {0} ", folder.display());
        assert!(line.contains(&bind));
        assert!(line.contains(" --remount-ro / --chdir "));
        assert!(line.ends_with(" --"));
        Ok(())
    }

    #[test]
    fn only_an_outside_build_folder_is_bound() -> std::io::Result<()> {
        let temp = Temp::new("build")?;
        let folder = temp.0.join("unit");
        let outside = temp.0.join("build");
        let line = words(&folder, Some(&outside)).unwrap();
        assert_eq!(line.matches(" --bind ").count(), 2);
        assert!(line.contains(&format!(" --bind {0} {0} ", outside.display())));
        let set = format!(" --setenv OUT_DIR {} --remount-ro ", outside.display());
        assert!(line.contains(&set));
        let inside = folder.join("target");
        let line = words(&folder, Some(&inside)).unwrap();
        assert_eq!(line.matches(" --bind ").count(), 1);
        assert!(line.contains(&format!(" --setenv OUT_DIR {} ", inside.display())));
        Ok(())
    }

    #[test]
    fn the_home_and_its_parents_are_refused() -> std::io::Result<()> {
        let temp = Temp::new("home")?;
        let (unit, build) = (temp.0.join("unit"), temp.0.join("build"));
        for home in [&unit, &unit.join("home"), &build, &build.join("home")] {
            fs::create_dir_all(home)?;
            let mut sandbox = Sandbox::default();
            sandbox.host.home = home.clone();
            sandbox.build = Some(BuildDir {
                var: "OUT_DIR".to_string(),
                path: build.clone(),
            });
            assert_eq!(sandbox.command_line(&unit), None, "{}", home.display());
        }
        Ok(())
    }

    #[test]
    fn the_cargo_home_its_inside_and_its_parents_are_refused() -> std::io::Result<()> {
        let temp = Temp::new("cargo")?;
        let unit = temp.0.join("unit");
        let outer = temp.0.join("outer");
        let cargo = outer.join("cargo");
        let (inner, sibling) = (cargo.join("inner"), outer.join("sibling"));
        fs::create_dir_all(&inner)?;
        fs::create_dir_all(&sibling)?;
        let mut sandbox = Sandbox::default();
        sandbox.host.cargo_home = cargo.clone();
        let with_build = |path: &Path| {
            let mut sandbox = sandbox.clone();
            sandbox.build = Some(BuildDir {
                var: "OUT_DIR".to_string(),
                path: path.to_path_buf(),
            });
            sandbox.command_line(&unit)
        };
        for refused in [&cargo, &inner, &outer] {
            assert_eq!(with_build(refused), None, "build {}", refused.display());
            assert_eq!(sandbox.command_line(refused), None, "step {}", refused.display());
        }
        assert!(with_build(&sibling).is_some());
        assert!(sandbox.command_line(&sibling).is_some());
        Ok(())
    }

    #[test]
    fn unsafe_paths_are_refused() -> std::io::Result<()> {
        let temp = Temp::new("refused")?;
        let folder = temp.0.join("unit");
        let link = temp.0.join("link");
        std::os::unix::fs::symlink(temp.0.join("build"), &link)?;
        assert_eq!(words(Path::new("src"), None), None);
        assert_eq!(words(Path::new("/"), None), None);
        let slashed = link.join("");
        let missing = temp.0.join("missing");
        let relative = Path::new("target");
        for build in [Path::new("/"), &temp.0, &link, &slashed, &missing, relative] {
            assert_eq!(words(&folder, Some(build)), None, "{}", build.display());
        }
        Ok(())
    }
}
