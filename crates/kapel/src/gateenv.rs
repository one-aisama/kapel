//! The identity of the prepared dependency environments of a project, part of the gate cache key (R-055).

use std::fs;
use std::path::Path;

use kapel_gate::mark::Fingerprint;
use kapel_runs::store::ProjectStore;
use kapel_wire::gatefp::gate_env_key;
use kapel_wire::systemchecks::SystemCheck;

use crate::reviews::ReviewCtx;

const UNPREPARED: &str = "unprepared";

/// The gate key of `ctx` and its checks, with the identity of the project's prepared environments.
pub fn key(ctx: &ReviewCtx, checks: &[SystemCheck], data_home: &Path) -> String {
    let store = ProjectStore::new(data_home, ctx.project.as_ref());
    let identity = store.map_or_else(|| UNPREPARED.to_owned(), |store| identity(&store.root().join("deps")));
    format!("{}+deps:{identity}", gate_env_key(ctx.env_version, checks))
}

pub(crate) fn identity(deps: &Path) -> String {
    let mut parts = Vec::new();
    for entry in fs::read_dir(deps).into_iter().flatten().flatten() {
        let (name, path) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
        if path.is_symlink() || !path.is_dir() {
            continue;
        }
        if !path.join("done").is_file() {
            continue;
        }
        if name.starts_with("py-") {
            parts.push(format!("{name}:{}", venv_content(&path)));
        } else if name.starts_with("node-") {
            parts.push(format!("{name}:{}", modules_content(&path.join("node_modules"))));
        }
    }
    if parts.is_empty() {
        return UNPREPARED.to_owned();
    }
    parts.sort();
    let hash = |acc: String, part: &String| Fingerprint::of(&acc, part).as_str().to_owned();
    parts.iter().fold(String::new(), hash)
}

fn listed(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<_> = names.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn venv_content(venv: &Path) -> String {
    let config = fs::read_to_string(venv.join("pyvenv.cfg")).unwrap_or_default();
    let version = config
        .lines()
        .find(|line| line.starts_with("version"))
        .unwrap_or_default();
    let mut packages = Vec::new();
    for lib in listed(&venv.join("lib"))
        .into_iter()
        .filter(|lib| lib.starts_with("python"))
    {
        let site = venv.join("lib").join(&lib).join("site-packages");
        packages.extend(listed(&site).into_iter().filter(|name| name.ends_with(".dist-info")));
        packages.push(lib);
    }
    format!("{version}|{}", packages.join(","))
}

fn modules_content(modules: &Path) -> String {
    let version = |name: &String| {
        let text = fs::read_to_string(modules.join(name).join("package.json")).unwrap_or_default();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        format!("{name}@{}", json["version"].as_str().unwrap_or_default())
    };
    listed(modules).iter().map(version).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn venv(deps: &Path, version: &str, packages: &[&str]) -> std::io::Result<()> {
        let venv = deps.join("py-abc");
        let site = venv.join("lib/python3.12/site-packages");
        fs::create_dir_all(&site)?;
        fs::write(venv.join("pyvenv.cfg"), format!("version = {version}\n"))?;
        packages
            .iter()
            .try_for_each(|name| fs::create_dir_all(site.join(format!("{name}.dist-info"))))?;
        fs::write(venv.join("done"), "")
    }

    #[test]
    fn a_changed_environment_changes_the_identity_and_an_equal_one_keeps_it() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("kapel-gateenv", "identity")?;
        let deps = dir.join("deps");
        assert_eq!(identity(&deps), UNPREPARED);
        venv(&deps, "3.12.1", &["pytest-8.0"])?;
        let first = identity(&deps);
        assert_ne!(first, UNPREPARED);
        venv(&deps, "3.12.1", &["pytest-8.0"])?;
        assert_eq!(identity(&deps), first);
        venv(&deps, "3.12.2", &["pytest-8.0"])?;
        let newer = identity(&deps);
        venv(&deps, "3.12.2", &["pytest-8.0", "ruff-0.5"])?;
        assert!(newer != first && identity(&deps) != newer);
        let modules = deps.join("node-1/node_modules/left-pad");
        fs::create_dir_all(&modules)?;
        fs::write(deps.join("node-1/done"), "")?;
        fs::write(modules.join("package.json"), r#"{"version": "1.0.0"}"#)?;
        let with_node = identity(&deps);
        fs::write(modules.join("package.json"), r#"{"version": "1.1.0"}"#)?;
        assert_ne!(identity(&deps), with_node);
        Ok(())
    }

    #[test]
    fn a_half_made_environment_gives_the_unprepared_word() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-gateenv", "half")?;
        let deps = dir.join("deps");
        venv(&deps, "3.12.1", &["pytest-8.0"])?;
        fs::remove_file(deps.join("py-abc/done"))?;
        assert_eq!(identity(&deps), UNPREPARED);
        Ok(())
    }
}
