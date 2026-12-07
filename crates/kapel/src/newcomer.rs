//! The hook of `kapel serve` that has a new project of this device served without a restart (R-142, R-004).

use crate::drive::Driver;
use crate::newcomerssh::serve_ssh_new;
use crate::pageslive::Newcomer;
use crate::projectfiles::load_project;
use crate::seedfolder::seed;
use crate::serving::Serving;
use kapel_core::core::Core;
use kapel_project::folders::ensure_folder;
use std::path::{Path, PathBuf};

/// Makes a missing folder of the new project with its parents, seeds it, builds its driver with `build` and hands it to `serving`.
/// A project of an ssh device is served from its folder under the data home, built with `build_ssh`.
pub(crate) fn newcomer(
    serving: Serving,
    (mut build, data_home, build_ssh): (
        impl FnMut(&mut Core, PathBuf) -> Result<Driver, String> + Send + 'static,
        PathBuf,
        impl Fn(&mut Core, PathBuf, &str) -> Result<Driver, String> + Send + 'static,
    ),
) -> Newcomer {
    Box::new(move |core, new| {
        if new.device != "local" {
            return serve_ssh_new(core, &serving, &data_home, new, &build_ssh);
        }
        let folder = Path::new(&new.folder);
        ensure_folder(folder, true).map_err(|e| format!("{}: {e}", new.folder))?;
        seed(folder, &new.name)?;
        // Read before the build, which would journal the other project.
        let name = load_project(folder)?.file.name;
        if name != new.name {
            return Err(format!("the folder {} holds the project {name}", new.folder));
        }
        let mut driver = build(core, folder.to_path_buf())?;
        let (Some(host), Some(served), Some(parts)) = (driver.host(), driver.served(), driver.creation()) else {
            return Err(format!(
                "the driver of {name} has no session host, folder or creation parts"
            ));
        };
        // The first turn does the restart recovery, which drops every session the journal holds by then:
        // it comes before the creation session is recorded.
        for error in driver.turn(core).into_iter().filter_map(Result::err) {
            eprintln!("kapel serve: {error:?}");
        }
        serving.add(driver);
        Ok((host, served, parts))
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::serve::{ServeOptions, build_driver, pages_built};
    use crate::testdir::TestDir;
    use kapel_link::{Action, Folders, NewProject, Page, Query};
    use kapel_system::connection::{Connection, added_event};
    use kapel_system::shipped::DEFAULT_SYSTEM;

    #[test]
    fn a_core_without_a_project_browses_folders_and_serves_a_project_created_in_a_missing_folder()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-newcomer", "created")?;
        let browsed = dir.join("fresh");
        std::fs::create_dir_all(&browsed)?;
        let folder = browsed.join("parent/project");
        let claude = dir.join("claude");
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", write, "sh", "#!/bin/sh\nwhile read -r line; do :; done\n"]);
        assert!(sh.arg(&claude).status()?.success());
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        core.record(added_event(&Connection {
            name: "conn-a".into(),
            harness: "claude_code".into(),
            login: "work".into(),
            device: "local".into(),
        }))?;
        let serving = Serving::default();
        let claude = claude.display().to_string();
        let build = move |core: &mut Core, project| {
            let options = ServeOptions {
                project,
                config_text: "usage_assumed_percent = 10".into(),
                claude: claude.clone(),
            };
            build_driver(core, options)
        };
        let builds = (build, dir.join("data"), |_: &mut Core, _, _: &str| {
            Err("no ssh".to_string())
        });
        let mut pages = pages_built(Vec::<&Driver>::new(), &serving, ("", None), builds)?;
        let query = Query::Folders {
            device: "local".into(),
            path: dir.display().to_string(),
        };
        let listed = pages.page(&mut core, &query);
        assert!(
            matches!(&listed, Ok(Page::Folders(Folders { entries, .. })) if entries == &["fresh"]),
            "{listed:?}"
        );
        let new = NewProject {
            name: "fresh".into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: folder.display().to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: DEFAULT_SYSTEM.into(),
        };
        assert!(!browsed.join("parent").exists());
        let done = pages.act(&mut core, &Action::CreateProject { project: new });
        assert!(done.is_ok(), "{done:?}");
        assert!(folder.join(".kapel/project.toml").is_file());
        let mut drivers = Vec::new();
        serving.drain(&mut drivers);
        assert_eq!(drivers.len(), 1);
        drivers[0].turn(&mut core);
        let of = |kind: &str| {
            let events = core.events_after(0).iter().map(|r| r.event());
            let found = events.filter(|e| e.kind == kind);
            found.map(|e| e.project.clone()).collect::<Vec<_>>()
        };
        assert_eq!(of("session_created"), ["fresh"]);
        assert_eq!(of("session_dropped"), Vec::<String>::new());
        assert_eq!(of("creation_session_failed"), Vec::<String>::new());
        Ok(())
    }

    // Unix only: the stand-in ssh runs the remote command through a real shell (exec sh -c).
    #[test]
    fn a_core_without_a_project_serves_a_project_created_on_an_ssh_device_at_once()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-newcomer", "ssh")?;
        let (ssh, claude) = (dir.join("ssh"), dir.join("claude"));
        let stand_ssh = "for last; do :; done\ncase \"$last\" in\n*os_version*) echo os=linux; echo os_version=6.1;;\n\
                         *MemTotal*) echo memory_mib=8192;;\n*nproc*) echo cores=4; echo cpu_model=cpu-x;;\n\
                         *claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;\n*) exec sh -c \"$last\";;\nesac\n";
        let stand_claude = "while read -r line; do :; done\n";
        for (path, script) in [(&ssh, stand_ssh), (&claude, stand_claude)] {
            let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
            let mut sh = std::process::Command::new("sh");
            let body = format!("#!/bin/sh\n{script}");
            assert!(sh.args(["-c", write, "sh", &body]).arg(path).status()?.success());
        }
        let config = format!(
            "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nkey = '/k/test-key'\n\
             ssh = '{}'\nroot = '{}'\nprojects = ['fresh']\nenv_version = '3'\n",
            ssh.display(),
            dir.join("root").display()
        );
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        core.record(added_event(&Connection {
            name: "conn-a".into(),
            harness: "claude_code".into(),
            login: "work".into(),
            device: "dev-a".into(),
        }))?;
        let serving = Serving::default();
        let claude = claude.display().to_string();
        let text = config.clone();
        let build_ssh = move |core: &mut Core, project, device: &str| {
            let remote = crate::remoteconnect::connect(core, &text, device, "fresh")?;
            let options = ServeOptions {
                project,
                config_text: text.clone(),
                claude: claude.clone(),
            };
            crate::serve::build_with(core, options, None, Some(remote))
        };
        let builds = (|_: &mut Core, _| Err("local".to_string()), dir.join("data"), build_ssh);
        let mut pages = pages_built(Vec::<&Driver>::new(), &serving, (&config, None), builds)?;
        let remote = dir.join("remote");
        std::fs::create_dir_all(&remote)?;
        let new = NewProject {
            name: "fresh".into(),
            connection: "conn-a".into(),
            device: "dev-a".into(),
            folder: remote.display().to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: DEFAULT_SYSTEM.into(),
        };
        let done = pages.act(&mut core, &Action::CreateProject { project: new });
        assert!(done.is_ok(), "{done:?}");
        let mut drivers = Vec::new();
        serving.drain(&mut drivers);
        assert_eq!(drivers.len(), 1);
        let created = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .find(|e| e.kind == "session_created");
        let data = created.and_then(|e| e.data.as_ref()).ok_or("no session record")?;
        assert_eq!(data["device"], "dev-a");
        Ok(())
    }
}
