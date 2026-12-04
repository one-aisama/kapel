//! Gate sandbox host: the caller's toolchain locations, all a gate takes from the caller (R-077).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// The only things taken from the caller for a gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub path: OsString,
    pub lang: Option<OsString>,
    pub home: PathBuf,
    pub cargo_home: PathBuf,
    pub rustup_home: PathBuf,
    /// Where the project stores of this device lie.
    pub data_home: PathBuf,
    /// TEST ONLY: lets the fetch of dependencies read local git repositories.
    #[cfg(test)]
    pub(crate) file_git: bool,
}

impl Host {
    /// Reads the variables through `lookup`; an empty value counts as unset.
    pub fn from_vars(lookup: impl Fn(&str) -> Option<OsString>) -> Self {
        let var = |name: &str| lookup(name).filter(|value| !value.is_empty());
        // Windows names the home in USERPROFILE.
        let profile = || var("USERPROFILE").filter(|_| cfg!(windows));
        let home = var("HOME").or_else(profile).map(PathBuf::from);
        // Without HOME a default stays empty, never relative to the current folder.
        let folder = |name: &str, default: &str| match var(name) {
            Some(value) => PathBuf::from(value),
            None => home.as_ref().map(|home| home.join(default)).unwrap_or_default(),
        };
        let absolute = |name: &str| var(name).map(PathBuf::from).filter(|path| path.is_absolute());
        let data_home = if cfg!(windows) {
            // The folder the program keeps its own data in on Windows.
            absolute("LOCALAPPDATA")
        } else {
            let default = || home.as_ref().map(|home| home.join(".local").join("share"));
            absolute("XDG_DATA_HOME").or_else(default)
        };
        Self {
            data_home: data_home.unwrap_or_default(),
            path: var("PATH").unwrap_or_default(),
            lang: var("LANG"),
            cargo_home: folder("CARGO_HOME", ".cargo"),
            rustup_home: folder("RUSTUP_HOME", ".rustup"),
            home: home.unwrap_or_default(),
            #[cfg(test)]
            file_git: false,
        }
    }

    /// The caller's own variables.
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var_os(name))
    }

    /// The folders a sandbox may show read-only. None of them leads to the whole home or the
    /// whole cargo home (it holds credentials). A home that cannot be resolved gives nothing.
    pub fn toolchains(&self) -> Vec<PathBuf> {
        self.toolchains_with(None)
    }

    /// As `toolchains`; with a project cargo home, also its `registry` and `git`, if not
    /// symlinks (the caller's are never shown), and no folder leads to the whole of either cargo
    /// home.
    pub(crate) fn toolchains_with(&self, project: Option<&Path>) -> Vec<PathBuf> {
        let Ok(home) = fs::canonicalize(&self.home) else {
            return Vec::new();
        };
        let cargo_homes = [Some(self.cargo_home.as_path()), project];
        let cargo_homes = cargo_homes.into_iter().flatten();
        let cargo_homes: Vec<_> = cargo_homes.filter_map(|path| fs::canonicalize(path).ok()).collect();
        let mut folders = vec![self.rustup_home.clone(), self.cargo_home.join("bin")];
        if let Some(project) = project {
            let packages = ["registry", "git"].map(|name| project.join(name)).into_iter();
            folders.extend(packages.filter(|folder| !folder.is_symlink()));
        }
        folders.retain(|folder| {
            folder.is_absolute()
                && folder.is_dir()
                && fs::canonicalize(folder).is_ok_and(|real| {
                    // `/` is a parent of every home, so this refuses it too.
                    !home.starts_with(&real) && !cargo_homes.iter().any(|cargo| cargo.starts_with(&real))
                })
        });
        folders
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        /// A fresh folder holding `home` with the default toolchain folders.
        fn new(test: &str) -> std::io::Result<Self> {
            let name = format!("kapel-host-{}-{test}", std::process::id());
            let root = Self(std::env::temp_dir().join(name));
            for folder in [".rustup", ".cargo/bin", ".cargo/registry", ".cargo/git"] {
                fs::create_dir_all(root.0.join("home").join(folder))?;
            }
            Ok(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    fn host(vars: &[(&str, &Path)]) -> Host {
        Host::from_vars(|name| {
            let found = vars.iter().find(|(var, _)| *var == name);
            found.map(|(_, value)| value.into())
        })
    }

    #[test]
    fn variables_are_read_with_defaults_in_home() {
        let home = Path::new("/h");
        let empty = Path::new("");
        let found = host(&[("HOME", home), ("CARGO_HOME", empty), ("LANG", empty)]);
        assert_eq!(found.path, OsString::new());
        assert_eq!(found.lang, None);
        assert_eq!(found.home, home);
        assert_eq!(found.cargo_home, home.join(".cargo"));
        assert_eq!(found.rustup_home, home.join(".rustup"));
        // The variable that names the data folder here, an absolute path here, and the folder
        // without that variable.
        let (name, absolute, unset) = if cfg!(windows) {
            ("LOCALAPPDATA", Path::new(r"C:\d"), PathBuf::new())
        } else {
            ("XDG_DATA_HOME", Path::new("/d"), home.join(".local").join("share"))
        };
        assert_eq!(found.data_home, unset);
        for (set, expected) in [(absolute, absolute), (Path::new("d"), &unset)] {
            let found = host(&[("HOME", home), (name, set)]);
            assert_eq!(found.data_home, expected);
        }
        // The other system's variable changes nothing.
        let other = if cfg!(windows) { "XDG_DATA_HOME" } else { "LOCALAPPDATA" };
        let found = host(&[("HOME", home), (other, absolute)]);
        assert_eq!(found.data_home, unset);
        let found = host(&[
            ("PATH", Path::new("/p")),
            ("LANG", Path::new("C")),
            ("CARGO_HOME", Path::new("/c")),
            ("RUSTUP_HOME", Path::new("/r")),
        ]);
        assert_eq!(found.path, "/p");
        assert_eq!(found.lang, Some("C".into()));
        assert_eq!(found.home, empty);
        assert_eq!(found.cargo_home, Path::new("/c"));
        assert_eq!(found.rustup_home, Path::new("/r"));
        let found = host(&[("HOME", empty)]);
        assert_eq!(found.home, empty);
        assert_eq!(found.cargo_home, empty);
        assert_eq!(found.rustup_home, empty);
        assert_eq!(found.data_home, empty);
    }

    #[test]
    fn on_windows_the_profile_stands_in_for_an_unset_home() {
        let (home, profile) = (Path::new("h"), Path::new("p"));
        let expected = if cfg!(windows) { profile } else { Path::new("") };
        assert_eq!(host(&[("USERPROFILE", profile)]).home, expected);
        let empty = [("HOME", Path::new("")), ("USERPROFILE", profile)];
        assert_eq!(host(&empty).home, expected);
        assert_eq!(host(&[("HOME", home), ("USERPROFILE", profile)]).home, home);
    }

    #[test]
    fn only_existing_toolchain_folders_are_shown() -> std::io::Result<()> {
        let temp = Temp::new("shown")?;
        let home = temp.0.join("home");
        let cargo = home.join(".cargo");
        // The caller's `registry` and `git` exist and are not shown.
        let expected = [home.join(".rustup"), cargo.join("bin")];
        assert_eq!(host(&[("HOME", &home)]).toolchains(), expected);
        fs::remove_dir(cargo.join("bin"))?;
        fs::write(cargo.join("bin"), "a file")?;
        assert_eq!(host(&[("HOME", &home)]).toolchains(), [home.join(".rustup")]);
        Ok(())
    }

    #[test]
    fn root_home_parents_and_cargo_home_are_refused() -> std::io::Result<()> {
        let temp = Temp::new("refused")?;
        let home = temp.0.join("home");
        let cargo = home.join(".cargo");
        let relative = Path::new("src");
        for rustup in [Path::new("/"), &home, &temp.0, &cargo, relative] {
            let found = host(&[("HOME", &home), ("RUSTUP_HOME", rustup)]).toolchains();
            assert_eq!(found.len(), 1, "{}", rustup.display());
            assert!(!found.contains(&rustup.to_path_buf()));
        }
        assert!(host(&[("RUSTUP_HOME", &cargo)]).toolchains().is_empty());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn links_to_home_or_cargo_home_are_refused() -> std::io::Result<()> {
        let temp = Temp::new("links")?;
        let home = temp.0.join("home");
        let cargo = home.join(".cargo");
        let bin = cargo.join("bin");
        fs::remove_dir(&bin)?;
        for target in [&home, &cargo] {
            std::os::unix::fs::symlink(target, &bin)?;
            assert_eq!(host(&[("HOME", &home)]).toolchains(), [home.join(".rustup")]);
            fs::remove_file(&bin)?;
        }
        Ok(())
    }
}
