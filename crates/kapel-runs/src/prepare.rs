//! Gate prepare step: dependencies are downloaded outside the sandbox without project code (R-077).

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::host::Host;

/// What the program may run before a gate: a closed list, never project text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prepare {
    CargoFetch,
}

impl Prepare {
    /// Runs the step for `folder` outside the sandbox, with network. `None` is no result.
    pub fn run(self, folder: &Path, host: &Host, timeout_secs: u64) -> Option<i32> {
        if !cfg!(target_os = "linux") || !folder.is_absolute() || timeout_secs == 0 {
            return None;
        }
        match self {
            Self::CargoFetch => cargo_fetch(folder, host, timeout_secs),
        }
    }
}

fn cargo_fetch(folder: &Path, host: &Host, timeout_secs: u64) -> Option<i32> {
    let manifest = folder.join("Cargo.toml");
    // Cargo writes through a link at the lock file or at `target`, to wherever it leads.
    let linked = |name| folder.join(name).is_symlink();
    if ["Cargo.toml", "Cargo.lock", "target"].into_iter().any(linked) {
        return None;
    }
    if let Err(error) = fs::symlink_metadata(&manifest) {
        return (error.kind() == ErrorKind::NotFound).then_some(0);
    }
    // The fetch follows the manifest outside the sandbox: a local URL would copy any readable
    // repository to where a step can read it.
    let protocols = "https:ssh";
    #[cfg(test)]
    let protocols = if host.file_git { "https:ssh:file" } else { protocols };
    let mut command = Command::new("timeout");
    command
        .args(["-k", "5", &timeout_secs.to_string()])
        .args(["cargo", "fetch", "--manifest-path"])
        .arg(&manifest)
        // Cargo and rustup read config files of the current folder, and those can name
        // programs to run: it must never be the project.
        .current_dir("/")
        .env_clear()
        .env("PATH", &host.path)
        .env("HOME", &host.home)
        .env("CARGO_HOME", &host.cargo_home)
        .env("RUSTUP_HOME", &host.rustup_home)
        // A link inside a real `target` must not receive the rustc info cache.
        .env("CARGO_CACHE_RUSTC_INFO", "0")
        // Only the git command line holds to the list of protocols; it refuses all others.
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
        .env("GIT_ALLOW_PROTOCOL", protocols)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(lang) = &host.lang {
        command.env("LANG", lang);
    }
    let code = command.status().ok()?.code()?;
    // 124 is the code of a timeout; 128+N means killed by signal N.
    (!matches!(code, 124 | 129..=192)).then_some(code)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;

    const MANIFEST: &str = "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

    struct Temp(PathBuf);

    impl Temp {
        /// A fresh folder holding an empty project folder `unit`.
        fn new(test: &str) -> std::io::Result<Self> {
            let name = format!("kapel-prepare-{}-{test}", std::process::id());
            let root = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(root.0.join("unit/src"))?;
            Ok(root)
        }

        fn fetch(&self) -> std::io::Result<Option<i32>> {
            let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output()?;
            let sysroot = String::from_utf8_lossy(&sysroot.stdout);
            let mut path = Path::new(sysroot.trim()).join("bin").into_os_string();
            let caller = Host::from_env();
            path.push(":");
            path.push(&caller.path);
            let host = Host {
                path,
                lang: None,
                home: self.0.clone(),
                cargo_home: self.0.join("cargo-home"),
                rustup_home: caller.rustup_home,
                data_home: self.0.join("data"),
                file_git: false,
            };
            Ok(Prepare::CargoFetch.run(&self.0.join("unit"), &host, 60))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn no_manifest_needs_nothing() -> std::io::Result<()> {
        assert_eq!(Temp::new("empty")?.fetch()?, Some(0));
        Ok(())
    }

    #[test]
    fn package_without_dependencies_is_fetched() -> std::io::Result<()> {
        let temp = Temp::new("package")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        assert_eq!(temp.fetch()?, Some(0));
        assert!(unit.join("Cargo.lock").is_file());
        Ok(())
    }

    #[test]
    fn project_code_is_not_run() -> std::io::Result<()> {
        let temp = Temp::new("code")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        let wrapper_marker = temp.0.join("wrapper-ran");
        let build_marker = temp.0.join("build-ran");
        let script = unit.join("rustc.sh");
        let text = format!("#!/bin/sh\n: > '{}'\nexec rustc \"$@\"\n", wrapper_marker.display());
        fs::write(&script, text)?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
        fs::create_dir(unit.join(".cargo"))?;
        let config = format!("[build]\nrustc = \"{}\"\n", script.display());
        fs::write(unit.join(".cargo/config.toml"), config)?;
        let build = format!("fn main() {{ std::fs::write({build_marker:?}, \"\").unwrap(); }}\n");
        fs::write(unit.join("build.rs"), build)?;
        assert_eq!(temp.fetch()?, Some(0));
        assert!(!wrapper_marker.exists());
        assert!(!build_marker.exists());
        Ok(())
    }

    #[test]
    fn linked_manifest_or_lock_is_refused() -> std::io::Result<()> {
        for name in ["Cargo.toml", "Cargo.lock"] {
            let temp = Temp::new(name)?;
            let unit = temp.0.join("unit");
            fs::write(unit.join("src/lib.rs"), "")?;
            if name != "Cargo.toml" {
                fs::write(unit.join("Cargo.toml"), MANIFEST)?;
            }
            let target = temp.0.join(name);
            fs::write(&target, MANIFEST)?;
            symlink(&target, unit.join(name))?;
            assert_eq!(temp.fetch()?, None, "{name}");
            assert_eq!(fs::read_to_string(&target)?, MANIFEST);
        }
        Ok(())
    }

    #[test]
    fn rustc_info_cache_is_not_written_through_a_link() -> std::io::Result<()> {
        let temp = Temp::new("linked-rustc-info")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        let outside = temp.0.join("outside.txt");
        fs::write(&outside, "known text")?;
        fs::create_dir(unit.join("target"))?;
        symlink(&outside, unit.join("target/.rustc_info.json"))?;
        assert_eq!(temp.fetch()?, Some(0));
        assert_eq!(fs::read_to_string(&outside)?, "known text");
        Ok(())
    }

    #[test]
    fn linked_target_is_refused() -> std::io::Result<()> {
        let temp = Temp::new("linked-target")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        let target = temp.0.join("elsewhere");
        fs::create_dir(&target)?;
        symlink(&target, unit.join("target"))?;
        assert_eq!(temp.fetch()?, None);
        assert_eq!(fs::read_dir(&target)?.count(), 0);
        // Nothing started: cargo would have written a lock file.
        assert!(!unit.join("Cargo.lock").exists());
        Ok(())
    }
}
