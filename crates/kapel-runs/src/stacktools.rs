//! Stack tools: what of the device's Python tools and node a sandbox shows (R-077, R-053, R-158).

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// What a sandbox adds so that the tools are found and run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    /// Folders and files to show read-only at the same place.
    pub binds: Vec<PathBuf>,
    /// Symlinks to make: the link, then its target.
    pub links: Vec<(PathBuf, PathBuf)>,
}

/// The names of the stack tools.
const NAMES: [&str; 4] = ["python3", "python", "uv", "uvx"];

/// The first stack tool that `script` names and that is not on the search `path`.
pub fn absent_tool(script: &str, path: &OsStr) -> Option<&'static str> {
    let words = script.split(|c: char| c.is_whitespace() || ";&|()".contains(c));
    words
        .filter_map(|word| NAMES.into_iter().find(|name| *name == word))
        .find(|name| found_on(path, name).is_none())
}

/// The executable `name` on the search `path`.
fn found_on(path: &OsStr, name: &str) -> Option<PathBuf> {
    let mut places = std::env::split_paths(path).map(|folder| folder.join(name));
    places.find(|place| place.is_absolute() && executable(place))
}

/// Looks up each tool on the search `path`. A home that cannot be resolved gives nothing.
pub fn stack_tools(path: &OsStr, home: &Path, cargo_homes: &[PathBuf]) -> Shown {
    let mut shown = Shown::default();
    let Ok(home) = fs::canonicalize(home) else {
        return shown;
    };
    // What no shown folder may hold: the home, its bin folders and the cargo homes.
    // Each one is resolved: a bin folder may itself be a link.
    let bins = [home.join("bin"), home.join(".local").join("bin")];
    let kept = bins.iter().chain(cargo_homes);
    let mut guarded: Vec<PathBuf> = kept.filter_map(|folder| fs::canonicalize(folder).ok()).collect();
    guarded.push(home);
    // node is shown too, for the `#!/usr/bin/env node` of installed tools.
    for name in NAMES.into_iter().chain(["node"]) {
        let Some(found) = found_on(path, name) else {
            continue;
        };
        let Ok(real) = fs::canonicalize(&found) else {
            continue;
        };
        if real.starts_with("/usr") || real.starts_with("/bin") {
            // The sandbox has the system folders already.
            let system = ["/usr", "/bin", "/sbin"];
            if !system.iter().any(|folder| found.starts_with(folder)) {
                shown.links.push((found, real));
            }
            continue;
        }
        let bind = if name.starts_with("python") || name == "node" {
            let bin = real.parent().filter(|folder| folder.ends_with("bin"));
            let install = bin.and_then(Path::parent).filter(|install| {
                install.join("lib").is_dir() && !guarded.iter().any(|kept| kept.starts_with(install))
            });
            match install {
                Some(install) => install.to_path_buf(),
                // node is one program: without a folder to show, the file alone runs.
                None if name == "node" => real.clone(),
                None => continue,
            }
        } else {
            real.clone()
        };
        if !shown.binds.contains(&bind) {
            shown.binds.push(bind);
        }
        if found != real {
            shown.links.push((found, real));
        }
    }
    // A path inside a shown folder is there already; a link could not be made over it.
    let binds = &shown.binds;
    shown
        .links
        .retain(|(link, _)| !binds.iter().any(|bind| link.starts_with(bind)));
    shown
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Temp(PathBuf);

    impl Temp {
        /// A fresh folder, resolved, holding an empty `home`.
        fn new(test: &str) -> std::io::Result<Self> {
            let name = format!("kapel-stacktools-{}-{test}", std::process::id());
            let root = std::env::temp_dir().join(name);
            fs::create_dir_all(root.join("home"))?;
            Ok(Self(fs::canonicalize(root)?))
        }

        /// An executable file at `path`, with its folders.
        fn tool(&self, path: &str) -> std::io::Result<PathBuf> {
            let file = self.0.join(path);
            fs::create_dir_all(file.parent().unwrap_or(&self.0))?;
            fs::write(&file, "")?;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
            Ok(file)
        }

        fn shown(&self, folder: &str) -> Shown {
            let path = self.0.join(folder);
            stack_tools(path.as_os_str(), &self.0.join("home"), &[])
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_user_uv_gives_the_file_and_not_its_neighbour() -> std::io::Result<()> {
        let temp = Temp::new("uv")?;
        let uv = temp.tool("home/.local/bin/uv")?;
        temp.tool("home/.local/bin/neighbour")?;
        let expected = Shown {
            binds: vec![uv],
            links: Vec::new(),
        };
        assert_eq!(temp.shown("home/.local/bin"), expected);
        Ok(())
    }

    #[test]
    fn a_linked_python_gives_the_installation_and_the_link() -> std::io::Result<()> {
        let temp = Temp::new("python")?;
        let real = temp.tool("home/pythons/3/bin/python3.12")?;
        let install = temp.0.join("home/pythons/3");
        fs::create_dir_all(install.join("lib"))?;
        fs::create_dir_all(temp.0.join("home/links"))?;
        let link = temp.0.join("home/links/python3");
        symlink(&real, &link)?;
        let expected = Shown {
            binds: vec![install],
            links: vec![(link, real)],
        };
        assert_eq!(temp.shown("home/links"), expected);
        Ok(())
    }

    #[test]
    fn a_user_node_gives_the_installation() -> std::io::Result<()> {
        let temp = Temp::new("node")?;
        temp.tool("home/node/22/bin/node")?;
        let install = temp.0.join("home/node/22");
        fs::create_dir_all(install.join("lib"))?;
        let expected = Shown {
            binds: vec![install],
            links: Vec::new(),
        };
        assert_eq!(temp.shown("home/node/22/bin"), expected);
        Ok(())
    }

    #[test]
    fn a_node_in_the_user_bin_never_shows_the_folder_around_it() -> std::io::Result<()> {
        let temp = Temp::new("localnode")?;
        let node = temp.tool("home/.local/bin/node")?;
        fs::create_dir_all(temp.0.join("home/.local/lib"))?;
        let expected = Shown {
            binds: vec![node],
            links: Vec::new(),
        };
        assert_eq!(temp.shown("home/.local/bin"), expected);
        Ok(())
    }

    #[test]
    fn a_folder_that_holds_the_home_is_left_out() -> std::io::Result<()> {
        let temp = Temp::new("holds")?;
        temp.tool("bin/python3")?;
        fs::create_dir_all(temp.0.join("lib"))?;
        assert_eq!(temp.shown("bin"), Shown::default());
        Ok(())
    }

    #[test]
    fn a_linked_user_bin_is_never_bound_whole() -> std::io::Result<()> {
        let temp = Temp::new("linkedbin")?;
        temp.tool("outside/bin/python3")?;
        fs::create_dir_all(temp.0.join("outside/lib"))?;
        symlink(temp.0.join("outside/bin"), temp.0.join("home/bin"))?;
        assert_eq!(temp.shown("home/bin"), Shown::default());
        Ok(())
    }

    #[test]
    fn a_folder_that_holds_a_cargo_home_is_left_out() -> std::io::Result<()> {
        let temp = Temp::new("cargo")?;
        temp.tool("outside/bin/python3")?;
        fs::create_dir_all(temp.0.join("outside/lib"))?;
        let cargo = temp.0.join("outside/cargo");
        fs::create_dir_all(&cargo)?;
        let path = temp.0.join("outside/bin");
        let shown = stack_tools(path.as_os_str(), &temp.0.join("home"), &[cargo]);
        assert_eq!(shown, Shown::default());
        Ok(())
    }
}
