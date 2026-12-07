//! Gate sandbox: the bubblewrap command with only the step's folders writable (R-077, R-053).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use crate::host::Host;
use crate::prepare::Prepare;
use crate::stacktools::stack_tools;
use crate::winstep::Windows;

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
    /// The project's own cargo home: its `registry` and `git` are shown (the caller's never
    /// are), and a step's `CARGO_HOME` is this folder.
    pub cargo_home: Option<PathBuf>,
    /// The caller's name for the project; it picks the project store of a gate.
    pub project: Option<String>,
    /// What a step runs through on Windows; without it a Windows gate has no result.
    pub windows: Option<Windows>,
    /// A bin folder of tools the gate installed: its parent is shown read-only and it leads
    /// a step's `PATH`.
    pub tools: Option<PathBuf>,
    /// One more folder of tools the gate installed, shown read-only.
    pub shown: Option<PathBuf>,
    /// The project's Python venv, shown read-only: its `bin` leads `PATH`, before `tools`,
    /// and `uv run` uses it without a sync.
    pub venv: Option<PathBuf>,
    /// The project's `node_modules`, bound read-only into the step folder unless a non-empty
    /// folder is there already; the step folder's `node_modules/.bin` is on `PATH`.
    pub node_modules: Option<PathBuf>,
}

impl Default for Sandbox {
    fn default() -> Self {
        Self {
            program: PathBuf::from("bwrap"),
            build: None,
            host: Host::from_env(),
            vars: BTreeMap::new(),
            prepare: vec![Prepare::CargoFetch, Prepare::Lists, Prepare::Dependencies],
            cargo_home: None,
            project: None,
            windows: None,
            tools: None,
            shown: None,
            venv: None,
            node_modules: None,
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
        // A project cargo home that cannot be resolved could not be guarded below.
        let project = match &self.cargo_home {
            Some(path) if !path.is_absolute() => return None,
            Some(path) => Some(fs::canonicalize(path).ok()?),
            None => None,
        };
        if project.as_ref().is_some_and(|real| holds_home(real)) {
            return None;
        }
        // A cargo home holds credentials: a writable folder must not hold it or lie in it.
        let user = fs::canonicalize(&self.host.cargo_home).ok();
        let cargos: Vec<PathBuf> = user.into_iter().chain(project).collect();
        let meets_cargo = |real: &Path| {
            let meets = |cargo: &PathBuf| cargo.starts_with(real) || real.starts_with(cargo);
            cargos.iter().any(meets)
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
        let toolchains = self.host.toolchains_with(self.cargo_home.as_deref());
        for toolchain in &toolchains {
            bind(&mut words, "--ro-bind", toolchain);
        }
        let tools = stack_tools(&self.host.path, &self.host.home, &cargos);
        for tool in &tools.binds {
            bind(&mut words, "--ro-bind", tool);
        }
        // The host's folders that are shown whole.
        let system = ["/usr", "/etc", "/bin", "/sbin", "/lib", "/lib64"].map(Path::new);
        for (link, target) in &tools.links {
            // A link inside a shown folder is there already; bwrap cannot make it again.
            let mut shown = toolchains.iter().map(PathBuf::as_path).chain(system);
            if !shown.any(|shown| link.starts_with(shown)) {
                words.extend(["--symlink".into(), target.into(), link.into()]);
            }
        }
        bind(&mut words, "--bind", folder);
        let mut real_build = None;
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
                real_build = Some(real);
            }
        }
        // Whether a folder of tools must not be shown: a step can write it, or it holds secrets.
        let refused = |real: &Path| {
            let overlaps = |other: &Path| real.starts_with(other) || other.starts_with(real);
            overlaps(&real_folder)
                || real_build.as_deref().is_some_and(overlaps)
                || holds_home(real)
                || meets_cargo(real)
        };
        // A folder to show, by its plain name: a real folder that is not refused.
        let showable = |path: &Path| {
            // A trailing slash would make symlink_metadata follow a link.
            let path: PathBuf = path.components().collect();
            let real = fs::canonicalize(&path).ok()?;
            let real_dir = fs::symlink_metadata(&path).ok()?.is_dir();
            (path.is_absolute() && real_dir && !refused(&real)).then_some(path)
        };
        let show_python = |words: &mut Vec<OsString>, bin: &Path| {
            if let Some((install, named)) = managed_python(bin) {
                if refused(&install) {
                    return None;
                }
                bind(words, "--ro-bind", &install);
                if named != install {
                    words.extend(["--ro-bind".into(), install.into(), named.into()]);
                }
            }
            Some(())
        };
        // What leads `PATH`, in this order.
        let mut front = Vec::new();
        // After the writable binds, so that nothing can make the tools writable again.
        if let Some(shown) = &self.shown {
            bind(&mut words, "--ro-bind", &showable(shown)?);
        }
        let venv = match &self.venv {
            Some(venv) => Some(showable(venv)?),
            None => None,
        };
        if let Some(venv) = &venv {
            bind(&mut words, "--ro-bind", venv);
            show_python(&mut words, &venv.join("bin"))?;
            front.push(venv.join("bin"));
        }
        if let Some(modules) = &self.node_modules {
            let modules = showable(modules)?;
            let place = folder.join("node_modules");
            let free = match fs::symlink_metadata(&place) {
                Ok(found) if found.is_dir() => fs::read_dir(&place).ok()?.next().is_none(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                _ => return None,
            };
            if free {
                words.extend(["--ro-bind".into(), modules.into(), (&place).into()]);
            }
            front.push(place.join(".bin"));
        }
        if let Some(tools) = &self.tools {
            if !tools.is_absolute() {
                return None;
            }
            // A trailing slash would make symlink_metadata follow a link.
            let tools: PathBuf = tools.components().collect();
            let parent = tools.parent()?;
            for path in [tools.as_path(), parent] {
                if !fs::symlink_metadata(path).ok()?.is_dir() {
                    return None;
                }
            }
            if refused(&fs::canonicalize(parent).ok()?) {
                return None;
            }
            bind(&mut words, "--ro-bind", parent);
            show_python(&mut words, &tools)?;
        }
        setenv(&mut words, "PATH", &self.host.path);
        setenv(&mut words, "HOME", HOME);
        setenv(&mut words, "TMPDIR", "/tmp");
        if let Some(lang) = &self.host.lang {
            setenv(&mut words, "LANG", lang);
        }
        let cargo_home = self.cargo_home.as_ref().unwrap_or(&self.host.cargo_home);
        setenv(&mut words, "CARGO_HOME", cargo_home);
        setenv(&mut words, "RUSTUP_HOME", &self.host.rustup_home);
        setenv(&mut words, "CARGO_NET_OFFLINE", "true");
        setenv(&mut words, "UV_OFFLINE", "1");
        if let Some(venv) = &venv {
            setenv(&mut words, "VIRTUAL_ENV", venv);
            setenv(&mut words, "UV_PROJECT_ENVIRONMENT", venv);
            setenv(&mut words, "UV_NO_SYNC", "1");
        }
        for (name, value) in &self.vars {
            setenv(&mut words, name, value);
        }
        if let Some(build) = &self.build {
            setenv(&mut words, &build.var, &build.path);
        }
        // Last, so that a declared `PATH` keeps the tools in front.
        front.extend(self.tools.clone());
        if !front.is_empty() {
            // Refuses a folder that `PATH` cannot name, such as one with a separator.
            let mut path = std::env::join_paths(front).ok()?;
            path.push(":");
            let declared = self.vars.get("PATH").map(OsStr::new);
            path.push(declared.unwrap_or(self.host.path.as_ref()));
            setenv(&mut words, "PATH", path);
        }
        push(&mut words, &["--remount-ro", "/", "--chdir"]);
        words.push(folder.into());
        push(&mut words, &["--"]);
        Some(words)
    }
}

/// The install folder of the uv-managed python that the venv `bin` links to, and the name the
/// links give that folder (uv may name it through a link of its own).
fn managed_python(bin: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut named = bin.join("python");
    let real = fs::canonicalize(&named).ok()?;
    let install = real.parent()?.parent()?;
    let python = install.parent()?;
    // Only uv's layout, `python/<version>/bin`: another parent could hold the user's files.
    if real.starts_with("/usr") || python.file_name()? != "python" {
        return None;
    }
    loop {
        // Only a name inside uv's python folder: a link on the way, such as one in
        // `/usr/bin`, would put the bind over its own folders.
        if !named.starts_with(bin) {
            let folder = named.parent()?.parent()?;
            if fs::canonicalize(folder.parent()?).is_ok_and(|parent| parent == python) {
                return Some((install.to_path_buf(), folder.to_path_buf()));
            }
        }
        let Ok(target) = fs::read_link(&named) else {
            return Some((install.to_path_buf(), install.to_path_buf()));
        };
        named = named.parent()?.join(target);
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
        let mut users = Sandbox::default();
        users.host.cargo_home = cargo.clone();
        let projects = Sandbox {
            cargo_home: Some(cargo.clone()),
            ..Sandbox::default()
        };
        for sandbox in [users, projects] {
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
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_project_cargo_home_replaces_the_users_registry_and_git() -> std::io::Result<()> {
        let temp = Temp::new("project")?;
        let unit = temp.0.join("unit");
        let (user, project) = (temp.0.join("user"), temp.0.join("project"));
        for folder in ["home", "user/bin", "user/registry", "user/git", "project/registry"] {
            fs::create_dir_all(temp.0.join(folder))?;
        }
        fs::create_dir(project.join("git"))?;
        let mut sandbox = Sandbox {
            cargo_home: Some(project.clone()),
            ..Sandbox::default()
        };
        sandbox.host.home = temp.0.join("home");
        sandbox.host.cargo_home = user.clone();
        let line = |sandbox: &Sandbox| {
            let words = sandbox.command_line(&unit).unwrap_or_default();
            words.join(" ".as_ref()).to_string_lossy().into_owned()
        };
        let bound = |folder: PathBuf| format!(" --ro-bind {0} {0} ", folder.display());
        let shown = line(&sandbox);
        for folder in [user.join("bin"), project.join("registry"), project.join("git")] {
            assert!(shown.contains(&bound(folder)), "{shown}");
        }
        for hidden in [user.join("registry"), user.join("git")] {
            assert!(!shown.contains(&hidden.display().to_string()), "{shown}");
        }
        let set = format!(" --setenv CARGO_HOME {} --setenv ", project.display());
        assert!(shown.contains(&set), "{shown}");
        fs::remove_dir(project.join("git"))?;
        std::os::unix::fs::symlink(user.join("git"), project.join("git"))?;
        let shown = line(&sandbox);
        assert!(!shown.contains(&bound(project.join("git"))), "{shown}");
        for refused in [Path::new("project"), &temp.0, &sandbox.host.home.clone()] {
            sandbox.cargo_home = Some(refused.to_path_buf());
            assert_eq!(sandbox.command_line(&unit), None, "{}", refused.display());
        }
        Ok(())
    }

    #[test]
    fn tools_are_read_only_and_lead_the_path() -> std::io::Result<()> {
        let temp = Temp::new("tools")?;
        let folder = temp.0.join("unit");
        let (installed, build) = (temp.0.join("installed"), temp.0.join("build"));
        let bin = installed.join("bin");
        fs::create_dir_all(&bin)?;
        let mut sandbox = Sandbox {
            tools: Some(bin.clone()),
            ..Sandbox::default()
        };
        let words = sandbox.command_line(&folder).unwrap_or_default();
        let line = words.join(" ".as_ref()).to_string_lossy().into_owned();
        assert!(line.contains(&format!(" --ro-bind {0} {0} ", installed.display())));
        assert_eq!(line.matches(" --bind ").count(), 1);
        let path = sandbox.host.path.to_string_lossy();
        let set = format!(" --setenv PATH {}:{path} --remount-ro ", bin.display());
        assert!(line.contains(&set), "{line}");
        sandbox.build = Some(BuildDir {
            var: "OUT_DIR".to_string(),
            path: build.clone(),
        });
        let link = temp.0.join("link");
        std::os::unix::fs::symlink(&installed, &link)?;
        for inside in [&folder, &build] {
            fs::create_dir_all(inside.join("tools/bin"))?;
        }
        let refused = [
            PathBuf::from("installed/bin"),
            installed.join("missing"),
            link.join("bin"),
            folder.join("tools/bin"),
            build.join("tools/bin"),
            // Its parent holds the step folder.
            build.clone(),
        ];
        for tools in refused {
            sandbox.tools = Some(tools.clone());
            assert_eq!(sandbox.command_line(&folder), None, "{}", tools.display());
        }
        sandbox.tools = Some(bin);
        sandbox.host.home = installed.join("home");
        fs::create_dir(&sandbox.host.home)?;
        assert_eq!(sandbox.command_line(&folder), None);
        sandbox.host.home = temp.0.join("elsewhere");
        sandbox.host.cargo_home = installed;
        assert_eq!(sandbox.command_line(&folder), None);
        sandbox.tools = None;
        for shown in [folder.join("tools"), link, sandbox.host.cargo_home.clone()] {
            sandbox.shown = Some(shown.clone());
            assert_eq!(sandbox.command_line(&folder), None, "{}", shown.display());
        }
        Ok(())
    }

    #[test]
    fn a_venv_is_read_only_and_leads_the_path_before_the_tools() -> std::io::Result<()> {
        let temp = Temp::new("venv")?;
        let folder = temp.0.join("unit");
        let (venv, bin) = (temp.0.join("venv"), temp.0.join("installed/bin"));
        fs::create_dir_all(venv.join("bin"))?;
        fs::create_dir_all(&bin)?;
        let mut sandbox = Sandbox {
            tools: Some(bin.clone()),
            venv: Some(venv.clone()),
            ..Sandbox::default()
        };
        let words = sandbox.command_line(&folder).unwrap_or_default();
        let line = words.join(" ".as_ref()).to_string_lossy().into_owned();
        assert!(line.contains(&format!(" --ro-bind {0} {0} ", venv.display())));
        let path = sandbox.host.path.to_string_lossy();
        let lead = venv.join("bin");
        let set = format!(" PATH {}:{}:{path} --remount", lead.display(), bin.display());
        assert!(line.contains(&set), "{line}");
        for name in ["VIRTUAL_ENV", "UV_PROJECT_ENVIRONMENT"] {
            let set = format!(" --setenv {name} {} ", venv.display());
            assert!(line.contains(&set), "{line}");
        }
        assert!(line.contains(" --setenv UV_NO_SYNC 1 "), "{line}");
        sandbox.host.cargo_home = temp.0.join("cargo");
        fs::create_dir(&sandbox.host.cargo_home)?;
        for refused in [folder.clone(), sandbox.host.cargo_home.clone()] {
            sandbox.venv = Some(refused.clone());
            assert_eq!(sandbox.command_line(&folder), None, "{}", refused.display());
        }
        Ok(())
    }

    #[test]
    fn node_modules_are_bound_into_the_folder_unless_it_has_its_own() -> std::io::Result<()> {
        let temp = Temp::new("node")?;
        let folder = temp.0.join("unit");
        let modules = temp.0.join("store/node_modules");
        fs::create_dir_all(&modules)?;
        let mut sandbox = Sandbox {
            node_modules: Some(modules.clone()),
            ..Sandbox::default()
        };
        let line = |sandbox: &Sandbox| {
            let words = sandbox.command_line(&folder).unwrap_or_default();
            words.join(" ".as_ref()).to_string_lossy().into_owned()
        };
        let place = folder.join("node_modules");
        let bound = format!(" --ro-bind {} {} ", modules.display(), place.display());
        let path = sandbox.host.path.to_string_lossy();
        let set = format!(" PATH {}:{path} --remount", place.join(".bin").display());
        let shown = line(&sandbox);
        assert!(shown.contains(&bound) && shown.contains(&set), "{shown}");
        fs::create_dir(&place)?;
        assert!(line(&sandbox).contains(&bound));
        fs::create_dir(place.join("own"))?;
        let shown = line(&sandbox);
        assert!(!shown.contains(&bound) && shown.contains(&set), "{shown}");
        fs::remove_dir_all(&place)?;
        std::os::unix::fs::symlink(&modules, &place)?;
        assert_eq!(sandbox.command_line(&folder), None);
        fs::remove_file(&place)?;
        sandbox.host.home = modules.join("home");
        fs::create_dir(&sandbox.host.home)?;
        assert_eq!(sandbox.command_line(&folder), None);
        Ok(())
    }

    #[test]
    fn a_uv_managed_python_of_the_tools_is_shown_read_only() -> std::io::Result<()> {
        use std::os::unix::fs::symlink;
        let temp = Temp::new("managed")?;
        let root = fs::canonicalize(&temp.0)?;
        let install = root.join("uv/python/cpython-3.12.1");
        let named = root.join("uv/python/cpython-3.12");
        let bin = root.join("installed/bin");
        fs::create_dir_all(install.join("bin"))?;
        fs::create_dir_all(&bin)?;
        fs::write(install.join("bin/python3"), "")?;
        symlink(&install, &named)?;
        symlink(named.join("bin/python3"), bin.join("python3"))?;
        symlink("python3", bin.join("python"))?;
        let sandbox = Sandbox {
            tools: Some(bin),
            ..Sandbox::default()
        };
        let words = sandbox.command_line(&root.join("unit")).unwrap_or_default();
        let line = words.join(" ".as_ref()).to_string_lossy().into_owned();
        for shown in [&install, &named] {
            let bound = format!(" --ro-bind {} {} ", install.display(), shown.display());
            assert!(line.contains(&bound), "{line}");
        }
        Ok(())
    }

    #[test]
    fn a_system_link_to_a_uv_python_adds_no_bind_over_its_folder() -> std::io::Result<()> {
        use std::os::unix::fs::symlink;
        let temp = Temp::new("systemlink")?;
        let root = fs::canonicalize(&temp.0)?;
        let install = root.join("uv/python/cpython-3.12.1");
        let (system, bin) = (root.join("system/bin"), root.join("installed/bin"));
        fs::create_dir_all(install.join("bin"))?;
        fs::create_dir_all(&system)?;
        fs::create_dir_all(&bin)?;
        fs::write(install.join("bin/python3"), "")?;
        symlink(install.join("bin/python3"), system.join("python3"))?;
        symlink(system.join("python3"), bin.join("python"))?;
        let found = managed_python(&bin);
        assert_eq!(found, Some((install.clone(), install)));
        Ok(())
    }

    #[test]
    fn a_uv_in_a_user_folder_is_bound_read_only() -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = Temp::new("uv")?;
        let root = fs::canonicalize(&temp.0)?;
        let bin = root.join("home/.local/bin");
        fs::create_dir_all(&bin)?;
        let uv = bin.join("uv");
        fs::write(&uv, "")?;
        fs::set_permissions(&uv, fs::Permissions::from_mode(0o755))?;
        let mut sandbox = Sandbox::default();
        sandbox.host.home = root.join("home");
        sandbox.host.path = bin.into();
        let words = sandbox.command_line(&root.join("unit")).unwrap_or_default();
        let line = words.join(" ".as_ref()).to_string_lossy().into_owned();
        let bound = format!(" --ro-bind {0} {0} ", uv.display());
        assert!(line.contains(&bound), "{line}");
        assert!(line.contains(" --setenv UV_OFFLINE 1 "), "{line}");
        Ok(())
    }

    #[test]
    fn a_link_under_a_system_folder_is_not_made() -> std::io::Result<()> {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = Temp::new("system-link")?;
        let root = fs::canonicalize(&temp.0)?;
        let (bin, real) = (root.join("bin"), root.join("uv-real"));
        fs::create_dir_all(&bin)?;
        fs::create_dir_all(root.join("home"))?;
        fs::write(&real, "")?;
        fs::set_permissions(&real, fs::Permissions::from_mode(0o755))?;
        symlink(&real, bin.join("uv"))?;
        let mut sandbox = Sandbox::default();
        sandbox.host.home = root.join("home");
        for system in ["/usr/..", "/etc/.."] {
            // By its components this PATH entry lies under the system folder.
            let mut path = OsString::from(system);
            path.push(&bin);
            sandbox.host.path = path;
            let words = sandbox.command_line(&root.join("unit")).unwrap_or_default();
            let line = words.join(" ".as_ref()).to_string_lossy().into_owned();
            let bound = format!(" --ro-bind {0} {0} ", real.display());
            assert!(line.contains(&bound), "{line}");
            let made = format!(" --symlink {} {system}", real.display());
            assert!(!line.contains(&made), "{line}");
        }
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
