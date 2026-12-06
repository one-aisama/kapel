//! The release checks of a project's system run in the commit of a released version, and the files they name are kept (R-152).

use crate::releasekeepwire::wanted;
use crate::skeletonchecks::step_checks;
use crate::systemchecks::SystemCheck;
use crate::systemword::systems_from_journal;
use crate::versions::commit_of;
use kapel_env::checkscope::Step;
use kapel_gate::releasefiles::files;
use kapel_journal::Recorded;
use kapel_merge::releasekeep::{BuildRecord, Kept, keep};
use kapel_merge::version::Version;
use kapel_project::projectsystem::current_system;

/// What the release of `version` of `project` to the stable channel keeps, when the setting release_files asks for it:
/// `run` runs a check of the release step in the commit of the version and gives its output, or why it is not green;
/// `read` gives the content of a file the output names. `None` when the setting is off; no check runs then. A check
/// that is not green refuses the release with its output.
pub fn run_release(
    events: &[Recorded],
    project: &str,
    version: Version,
    run: &mut dyn FnMut(&SystemCheck) -> Result<String, String>,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<Option<Kept>, String> {
    if !wanted(events, project, "stable") {
        return Ok(None);
    }
    let commit = commit_of(events, project, version).ok_or_else(|| format!("version {version} has no commit"))?;
    let checks = step_checks(project, events, Step::Release).map_err(|e| e.to_string())?;
    let name = current_system(project, events).ok_or("the project has no system")?;
    let store = systems_from_journal(events).map_err(|e| format!("{e:?}"))?;
    let env_version = store
        .get(&name)
        .ok_or("the system is not known")?
        .system()
        .package
        .version
        .0;
    let mut kept = Vec::new();
    for check in &checks {
        let output = run(check).map_err(|why| format!("release check {} is not green: {why}", check.id))?;
        for path in files(&output).map_err(|e| format!("release check {}: {e}", check.id))? {
            let bytes = read(&path).ok_or_else(|| format!("release file {path} cannot be read"))?;
            kept.push((path, bytes));
        }
    }
    let commands = checks.into_iter().map(|check| check.script).collect();
    let build = BuildRecord {
        commit: commit.to_owned(),
        env_version,
        commands,
    };
    Ok(Some(keep(&kept, build)))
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
    fn a_release_check_that_names_a_file_keeps_it_and_the_setting_off_keeps_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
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
        let kept = run_release(events, "p", version, &mut pack, &read)?.ok_or("nothing kept")?;
        let hash = format!("{:x}", Sha256::digest(b"app"));
        assert_eq!(kept.files, [("dist/app.tar".to_owned(), hash)]);
        assert_eq!((kept.build.commit.as_str(), kept.build.commands.len()), ("abc", 1));
        let mut red = |_: &SystemCheck| Err("tar failed".to_owned());
        let refused = run_release(events, "p", version, &mut red, &read);
        assert!(
            matches!(&refused, Err(why) if why.contains("pack") && why.contains("tar failed")),
            "{refused:?}"
        );

        let all = effective_settings(events, "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "release_files", off, &Actor::Center, "test")?;
        ran.set(0);
        assert_eq!(run_release(core.events_after(0), "p", version, &mut pack, &read)?, None);
        assert_eq!(ran.get(), 0);
        Ok(())
    }
}
