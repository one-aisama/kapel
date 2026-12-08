//! The core's side of a project created on an ssh device: its local folder and its pinned driver (R-142).

use crate::drive::Driver;
use crate::pageslive::Newly;
use crate::projectfiles::load_project;
use crate::remoteclone::plain_name;
use crate::seedfolder::seed;
use crate::serving::Serving;
use kapel_core::core::Core;
use kapel_link::NewProject;
use std::path::{Path, PathBuf};

/// The folder of the project `name` on the core, `<data_home>/kapel/projects-core/<name>`, looked up and never
/// made; `None` for a name that is not a plain name.
pub(crate) fn core_folder_of(data_home: &Path, name: &str) -> Option<PathBuf> {
    plain_name(name).then(|| data_home.join("kapel/projects-core").join(name))
}

/// The folder of the project `name` on the core, [`core_folder_of`], made when missing.
pub(crate) fn core_folder(data_home: &Path, name: &str) -> Result<PathBuf, String> {
    let folder =
        core_folder_of(data_home, name).ok_or_else(|| format!("the project name {name} is not a plain name"))?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok(folder)
}

/// Seeds the core folder of `new`, builds its driver pinned to the ssh device with `build`, runs its first turn
/// and hands it to `serving`.
pub(crate) fn serve_ssh_new(
    core: &mut Core,
    serving: &Serving,
    data_home: &Path,
    new: &NewProject,
    build: impl FnOnce(&mut Core, PathBuf, &str) -> Result<Driver, String>,
) -> Result<Newly, String> {
    let folder = core_folder(data_home, &new.name)?;
    seed(&folder, &new.name)?;
    // Read before the build, which would journal the other project.
    let name = load_project(&folder)?.file.name;
    if name != new.name {
        return Err(format!("the folder {} holds the project {name}", folder.display()));
    }
    let mut driver = build(core, folder, &new.device)?;
    let (Some(host), Some(served), Some(parts)) = (driver.host(), driver.served(), driver.creation()) else {
        return Err(format!(
            "the driver of {name} has no session host, folder or creation parts"
        ));
    };
    // The first turn does the restart recovery: it comes before the creation session is recorded.
    for error in driver.turn(core).into_iter().filter_map(Result::err) {
        eprintln!("kapel serve: {error:?}");
    }
    serving.add(driver);
    Ok((host, served, parts))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::Fixture;
    use crate::remoteconnect::connect;
    use crate::serve::{ServeOptions, build_with};
    use kapel_system::shipped::DEFAULT_SYSTEM;

    /// A stand-in ssh answering like a Linux device.
    const SSH: &str = r#"for last; do :; done
case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac"#;

    #[test]
    fn a_core_without_a_project_serves_a_new_project_of_an_ssh_device_and_refuses_another_device()
    -> Result<(), Box<dyn std::error::Error>> {
        let stand = Fixture::new("newcomerssh", SSH);
        let config = format!(
            "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nkey = '/k/test-key'\n\
             ssh = '{}'\nroot = '{}'\nprojects = ['fresh']\nenv_version = '3'\n",
            stand.0.join("ssh").display(),
            stand.0.join("root").display()
        );
        let mut core = Core::open(&stand.0.join("journal.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let data = stand.0.join("data");
        let serving = Serving::default();
        let new = |device: &str| NewProject {
            name: "fresh".into(),
            connection: "conn-a".into(),
            device: device.into(),
            folder: "/remote/fresh".into(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: DEFAULT_SYSTEM.into(),
            idea: String::new(),
        };
        let build = |core: &mut Core, project: PathBuf, device: &str| {
            let remote = connect(core, &config, device, "fresh")?;
            let options = ServeOptions {
                project,
                config_text: config.clone(),
                claude: "claude".into(),
            };
            build_with(core, options, None, Some(remote))
        };
        let refused = serve_ssh_new(&mut core, &serving, &data, &new("dev-z"), build).err();
        assert!(refused.is_some_and(|e| e.contains("no ssh device dev-z")));
        serve_ssh_new(&mut core, &serving, &data, &new("dev-a"), build)?;
        serve_ssh_new(&mut core, &serving, &data, &new("dev-a"), build)?;
        assert!(data.join("kapel/projects-core/fresh/.kapel/project.toml").is_file());
        let mut drivers = Vec::new();
        serving.drain(&mut drivers);
        assert_eq!(drivers.len(), 2);
        assert!(core_folder(&data, "../x").is_err());
        Ok(())
    }
}
