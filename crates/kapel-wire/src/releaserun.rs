//! The release checks of a project's system run in the commit of a released version, and the files they name are kept (R-145, R-152).

use crate::releasekeepwire::wanted;
use crate::skeletonchecks::step_checks;
use crate::systemchecks::SystemCheck;
use crate::systemword::systems_from_journal;
use crate::versions::commit_of;
use kapel_env::checkscope::Step;
use kapel_gate::releasefiles::files;
use kapel_journal::Recorded;
use kapel_merge::releasekeep::{BuildRecord, Kept, StoreError, keep, store};
use kapel_merge::version::Version;
use kapel_project::projectsystem::current_system;
use std::path::Path;
use thiserror::Error;

/// Why a release was not run or its files were not kept.
#[derive(Debug, Error)]
pub enum ReleaseError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{0}")]
    Other(String),
}

impl From<String> for ReleaseError {
    fn from(why: String) -> Self {
        Self::Other(why)
    }
}

/// Runs the checks of the release step on a release of `version` of `project` to `channel`: `run` runs one in
/// the commit of the version and gives its output, or why it is not green; a check that is not green refuses the
/// release with its output. Only when the setting release_files asks for files, `read` gives the content of each file
/// an output names, the files are stored in `folder` and what is kept is returned, naming the folder only when it
/// holds a file; otherwise `None`.
pub fn run_release(
    events: &[Recorded],
    project: &str,
    version: Version,
    channel: &str,
    folder: &Path,
    run: &mut dyn FnMut(&SystemCheck) -> Result<String, String>,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<Option<Kept>, ReleaseError> {
    let wanted = wanted(events, project, channel);
    let checks = step_checks(project, events, Step::Release).map_err(|e| e.to_string())?;
    let mut kept = Vec::new();
    for check in &checks {
        let output = run(check).map_err(|why| format!("release check {} is not green: {why}", check.id))?;
        if !wanted {
            continue;
        }
        for path in files(&output).map_err(|e| format!("release check {}: {e}", check.id))? {
            let bytes = read(&path).ok_or_else(|| format!("release file {path} cannot be read"))?;
            kept.push((path, bytes));
        }
    }
    if !wanted {
        return Ok(None);
    }
    let commit = commit_of(events, project, version).ok_or_else(|| format!("version {version} has no commit"))?;
    let name = current_system(project, events).ok_or_else(|| "the project has no system".to_owned())?;
    let systems = systems_from_journal(events).map_err(|e| format!("{e:?}"))?;
    let env_version = systems
        .get(&name)
        .ok_or_else(|| "the system is not known".to_owned())?
        .system()
        .package
        .version
        .0;
    store(folder, &kept)?;
    let commands = checks.into_iter().map(|check| check.script).collect();
    let build = BuildRecord {
        commit: commit.to_owned(),
        env_version,
        commands,
    };
    let folder = (!kept.is_empty()).then(|| folder.display().to_string());
    Ok(Some(Kept {
        folder,
        ..keep(&kept, build)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::declaredlog::override_setting;
    use crate::declaredvalue::effective_settings;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use crate::versions::publish_version;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind};
    use kapel_env::declared::Value;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use sha2::{Digest, Sha256};
    use std::cell::Cell;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    fn element(id: &str, kind: ElementKind, text: &str) -> Element {
        Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            text: text.into(),
            ..package().elements.remove(0)
        }
    }

    #[test]
    fn a_release_check_runs_always_and_its_file_is_stored_only_when_asked() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("releaserun", "keep")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let setting = "name = 'release_files'\ngroup = 'release'\ndomain = { values = ['off', 'stable', 'all'] }\n\
                       default = 'stable'\nreason = 'norm'";
        let mut web = system();
        web.package
            .elements
            .push(element("release_files", ElementKind::Setting, setting));
        web.package
            .elements
            .push(element("pack", ElementKind::Check, "#kapel step: release\nmake pack"));
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        let version = publish_version(&mut core, "p", "abc", &[])?;
        let ran = Cell::new(0);
        let read = |path: &str| (path == "dist/app.tar").then(|| b"app".to_vec());
        let mut pack = |check: &SystemCheck| {
            ran.set(ran.get() + 1);
            Ok(format!("built {}\nfile: dist/app.tar\n", check.id))
        };
        let events = core.events_after(0);
        let folder = dir.join("released");
        let kept = run_release(events, "p", version, "stable", &folder, &mut pack, &read)?.ok_or("nothing kept")?;
        let hash = format!("{:x}", Sha256::digest(b"app"));
        assert_eq!(kept.files, [("dist/app.tar".to_owned(), hash.clone())]);
        let stored = std::fs::read(folder.join("dist/app.tar"))?;
        assert_eq!(format!("{:x}", Sha256::digest(stored)), hash);
        assert_eq!(kept.folder, Some(folder.display().to_string()));
        assert_eq!((kept.build.commit.as_str(), kept.build.commands.len()), ("abc", 1));
        let fast = run_release(events, "p", version, "fast", &folder, &mut pack, &read)?;
        assert_eq!(fast, None);
        let mut silent = |_: &SystemCheck| Ok("built\n".to_owned());
        let empty = dir.join("empty");
        let bare = run_release(events, "p", version, "stable", &empty, &mut silent, &read)?.ok_or("nothing kept")?;
        assert_eq!((bare.files.len(), bare.folder, empty.exists()), (0, None, false));
        let mut red = |_: &SystemCheck| Err("tar failed".to_owned());
        let refused = run_release(events, "p", version, "stable", &folder, &mut red, &read);
        assert!(
            matches!(&refused, Err(ReleaseError::Other(why)) if why.contains("pack") && why.contains("tar failed")),
            "{refused:?}"
        );
        let mut twice = |_: &SystemCheck| Ok("file: dist/app.tar\nfile: dist/app.tar\n".to_owned());
        let clash = run_release(events, "p", version, "stable", &empty, &mut twice, &read);
        assert!(
            matches!(clash, Err(ReleaseError::Store(StoreError::Refused(_)))),
            "{clash:?}"
        );
        #[cfg(unix)]
        {
            let dangling = dir.join("dangling");
            std::os::unix::fs::symlink(dir.join("missing/gone"), &dangling)?;
            let failed = run_release(events, "p", version, "stable", &dangling, &mut pack, &read);
            assert!(
                matches!(failed, Err(ReleaseError::Store(StoreError::Write(_)))),
                "{failed:?}"
            );
        }

        let all = effective_settings(events, "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "release_files", off, &Actor::Center, "test")?;
        ran.set(0);
        let events = core.events_after(0);
        let unused = dir.join("unused");
        assert_eq!(
            run_release(events, "p", version, "stable", &unused, &mut pack, &read)?,
            None
        );
        assert_eq!((ran.get(), unused.exists()), (1, false));
        let refused = run_release(events, "p", version, "stable", &unused, &mut red, &read);
        assert!(refused.is_err(), "{refused:?}");
        Ok(())
    }
}
