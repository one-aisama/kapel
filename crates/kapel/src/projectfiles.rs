//! The files of a project folder as `kapel serve` reads them (R-013, R-106, R-133).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::skeletonwire::with_skeleton_gate;
use crate::unitsexclude::keep_units_out;
use kapel_plan::{PlanError, PlanFile, parse_plan};
use kapel_project::localproject::{LocalProject, parse_project};
use kapel_reqs::doc::{Heading, parse};

/// A project read from its folder.
#[derive(Debug)]
pub struct ProjectFiles {
    pub repo: PathBuf,
    pub file: LocalProject,
    pub plan: PlanFile,
    /// The text of the requirements document.
    pub requirements: String,
    /// The folder of the unit folders, absolute and existing.
    pub units: PathBuf,
}

/// Reads .kapel/project.toml, the plan and the requirements, and makes the units folder.
pub fn load_project(project: &Path) -> Result<ProjectFiles, String> {
    load_project_or(project, |_| None)
}

/// [`load_project`]; only when the plan file does not exist, the plan is what `fallback` gives for the
/// project's name (R-031).
pub fn load_project_or(
    project: &Path,
    fallback: impl FnOnce(&str) -> Option<PlanFile>,
) -> Result<ProjectFiles, String> {
    let (repo, file) = read_local(project)?;
    let path = repo.join(&file.plan);
    let plan = match std::fs::read_to_string(&path) {
        Ok(text) => parse_plan(&text).map_err(|PlanError::Parse(error)| format!("plan {}: {error}", file.plan))?,
        Err(error) => {
            let other = (error.kind() == ErrorKind::NotFound).then(|| fallback(&file.name));
            other.flatten().ok_or_else(|| format!("{}: {error}", path.display()))?
        }
    };
    let requirements = read(repo.join(&file.requirements))?;
    // A relative folder is inside the project; an absolute one replaces the base.
    let folder = repo.join(&file.units_folder);
    std::fs::create_dir_all(&folder).map_err(|error| format!("units folder {}: {error}", folder.display()))?;
    let units = canonical("units folder", &folder)?;
    keep_units_out(&repo)?;
    Ok(ProjectFiles {
        repo,
        file,
        plan,
        requirements,
        units,
    })
}

/// Reads only the folder and .kapel/project.toml: the absolute repo path and the project as written there.
pub fn read_local(project: &Path) -> Result<(PathBuf, LocalProject), String> {
    let repo = canonical("project folder", project)?;
    let file = parse_project(&read(repo.join(".kapel/project.toml"))?).map_err(|error| error.to_string())?;
    Ok((repo.clone(), with_skeleton_gate(file, &repo)?))
}

fn read(path: PathBuf) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))
}

fn canonical(step: &str, path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|error| format!("{step} {}: {error}", path.display()))
}

/// The `R-NNN` ids of the requirements document, in its order.
pub fn known_requirements(requirements: &str) -> Vec<String> {
    let id = |heading| match heading {
        Heading::Requirement { number, .. } => Some(format!("R-{number:03}")),
        Heading::Malformed(_) => None,
    };
    parse(requirements)
        .into_iter()
        .filter_map(|block| id(block.heading))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "work/units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }
"#;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Dir {
        /// A project folder with a plan and requirements, without .kapel/project.toml.
        fn new(tag: &str) -> std::io::Result<Self> {
            let dir = Self(std::env::temp_dir().join(format!("kapel-projectfiles-{tag}-{}", std::process::id())));
            std::fs::create_dir_all(dir.0.join(".kapel"))?;
            std::fs::write(dir.0.join("plan.toml"), "wave = 1")?;
            std::fs::write(dir.0.join("requirements.md"), "### R-001 First\n- What: a thing\n")?;
            Ok(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_project_loads_with_an_absolute_units_folder() -> Outcome {
        let dir = Dir::new("loads")?;
        std::fs::write(dir.0.join(".kapel/project.toml"), PROJECT)?;
        let loaded = load_project(&dir.0)?;
        assert!(loaded.units.is_absolute() && loaded.units.is_dir());
        assert_eq!(known_requirements(&loaded.requirements), ["R-001"]);
        Ok(())
    }

    fn gate_names(dir: &Dir, skeleton: Option<&str>, owner: &str) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        std::fs::write(dir.0.join(".kapel/project.toml"), format!("{PROJECT}{owner}"))?;
        if let Some(text) = skeleton {
            std::fs::create_dir_all(dir.0.join(".kapel/template"))?;
            std::fs::write(dir.0.join(".kapel/template/skeleton.toml"), text)?;
        }
        Ok(load_project(&dir.0)?
            .file
            .gate
            .into_iter()
            .map(|step| step.name)
            .collect())
    }

    const OWNER: &str = "[[gate]]\nname = \"docs\"\nrun = \"true\"\ntimeout = 60\n";

    #[test]
    fn a_skeleton_gives_the_derived_steps_before_the_owner_step() -> Outcome {
        let rust = "build = \"cargo build\"\nlinter = \"cargo clippy\"\ntests = \"cargo test\"\n";
        let node = "build = \"npm run build\"\nlinter = \"\"\ntests = \"npm test\"\n";
        let (a, b) = (Dir::new("rust")?, Dir::new("node")?);
        assert_eq!(gate_names(&a, Some(rust), OWNER)?, ["build", "lint", "test", "docs"]);
        assert_eq!(gate_names(&b, Some(node), OWNER)?, ["build", "test", "docs"]);
        Ok(())
    }

    #[test]
    fn a_skeleton_without_tests_is_refused_and_without_skeleton_the_owner_gate_stays() -> Outcome {
        let (a, b) = (Dir::new("notests")?, Dir::new("none")?);
        std::fs::write(a.0.join(".kapel/project.toml"), PROJECT)?;
        std::fs::create_dir_all(a.0.join(".kapel/template"))?;
        std::fs::write(a.0.join(".kapel/template/skeleton.toml"), "build = \"make\"\n")?;
        let error = load_project(&a.0).err();
        assert!(
            matches!(&error, Some(text) if text.contains("skeleton.toml")),
            "{error:?}"
        );
        assert_eq!(gate_names(&b, None, OWNER)?, ["docs"]);
        Ok(())
    }

    #[test]
    fn a_missing_project_file_is_an_error_naming_it() -> Outcome {
        let dir = Dir::new("missing")?;
        let error = load_project(&dir.0).err();
        assert!(
            matches!(&error, Some(text) if text.contains("project.toml")),
            "{error:?}"
        );
        Ok(())
    }
}
