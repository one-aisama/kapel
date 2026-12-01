//! Gate sandbox: the bubblewrap command with only the step's folders writable (R-077, R-053).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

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
}

impl Default for Sandbox {
    fn default() -> Self {
        Self {
            program: PathBuf::from("bwrap"),
            build: None,
        }
    }
}

impl Sandbox {
    /// The words from the program up to and including `--`: the filesystem is read-only except
    /// `folder`, the build folder and a private temp; the network is allowed.
    /// `None` means that a path is refused.
    pub fn command_line(&self, folder: &Path) -> Option<Vec<OsString>> {
        if !folder.is_absolute() {
            return None;
        }
        let real_folder = fs::canonicalize(folder).ok()?;
        if real_folder == Path::new("/") {
            return None;
        }
        let mut words = vec![self.program.clone().into_os_string()];
        push(&mut words, &["--die-with-parent", "--new-session", "--unshare-all"]);
        push(&mut words, &["--share-net", "--ro-bind", "/", "/"]);
        push(&mut words, &["--dev", "/dev", "--proc", "/proc"]);
        // A read-only mount does not stop connecting to a unix socket, so the user's service
        // bus and other daemon sockets under /run must be hidden.
        push(&mut words, &["--tmpfs", "/tmp", "--tmpfs", "/run"]);
        // Name lookup: the target of resolv.conf may be hidden with /run.
        if let Ok(resolv) = fs::canonicalize("/etc/resolv.conf")
            && resolv.starts_with("/run")
        {
            push(&mut words, &["--ro-bind-try"]);
            words.extend([resolv.clone().into(), resolv.into()]);
        }
        push(&mut words, &["--bind"]);
        words.extend([folder.into(), folder.into()]);
        match &self.build {
            // An inherited value points outside, so the build stays inside the folder.
            None => push(&mut words, &["--unsetenv", "CARGO_TARGET_DIR"]),
            Some(build) => {
                if !build.path.is_absolute() {
                    return None;
                }
                // No extra bind under the folder: a link inside it that leads outside
                // then stays read-only and is never made writable.
                if !build.path.starts_with(folder) {
                    // A trailing slash would make symlink_metadata follow a link.
                    let path: PathBuf = build.path.components().collect();
                    if !fs::symlink_metadata(&path).ok()?.is_dir()
                        || real_folder.starts_with(fs::canonicalize(&path).ok()?)
                    {
                        return None;
                    }
                    push(&mut words, &["--bind"]);
                    words.extend([(&build.path).into(), (&build.path).into()]);
                }
                push(&mut words, &["--setenv", &build.var]);
                words.push((&build.path).into());
            }
        }
        push(&mut words, &["--setenv", "TMPDIR", "/tmp", "--chdir"]);
        words.push(folder.into());
        push(&mut words, &["--"]);
        Some(words)
    }
}

fn push(words: &mut Vec<OsString>, more: &[&str]) {
    words.extend(more.iter().map(OsString::from));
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
        assert!(line.starts_with("bwrap "));
        assert!(line.contains(" --ro-bind / / "));
        assert_eq!(line.matches(" --bind ").count(), 1);
        let bind = format!(" --bind {0} {0} ", folder.display());
        assert!(line.contains(&bind));
        assert!(line.contains(" --unsetenv CARGO_TARGET_DIR "));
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
        let bind = format!(" --bind {0} {0} --setenv OUT_DIR {0} ", outside.display());
        assert!(line.contains(&bind));
        let inside = folder.join("target");
        let line = words(&folder, Some(&inside)).unwrap();
        assert_eq!(line.matches(" --bind ").count(), 1);
        assert!(line.contains(&format!(" --setenv OUT_DIR {} ", inside.display())));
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
