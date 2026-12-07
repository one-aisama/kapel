//! Whether a release keeps the files of its release checks (setting release_files), and the journal record of what it kept (R-152).

use crate::base::draft_in;
use crate::declaredvalue::effective_settings;
use kapel_core::core::{Core, CoreError};
use kapel_env::declared::Value;
use kapel_journal::Recorded;
use kapel_merge::releasekeep::Kept;
use kapel_model::Role;
use serde_json::json;

const KIND: &str = "release_files_kept";

/// True when the effective release_files of the project asks for files on this channel: `stable` for the
/// stable channel only, `all` for every channel; `off`, an unreadable setting and a project without a system never.
pub fn wanted(events: &[Recorded], project: &str, channel: &str) -> bool {
    let Ok(settings) = effective_settings(events, project) else {
        return false;
    };
    let current = settings
        .iter()
        .find(|e| e.setting.declaration.name == "release_files")
        .map(|e| &e.setting.current);
    match current {
        Some(Value::Text(text)) => text == "all" || (text == "stable" && channel == "stable"),
        _ => false,
    }
}

/// Journals what the released version of the project kept.
pub fn record(core: &mut Core, project: &str, version: &str, kept: &Kept) -> Result<(), CoreError> {
    let data = json!({"version": version, "kept": kept});
    core.record(draft_in(project, KIND, Role::Program, None, data))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::declaredlog::override_setting;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind};
    use kapel_journal::Who;
    use kapel_merge::releasekeep::{BuildRecord, keep};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    fn channels(core: &Core) -> [bool; 2] {
        let events = core.events_after(0);
        [wanted(events, "p", "stable"), wanted(events, "p", "beta")]
    }

    #[test]
    fn the_setting_decides_by_channel_and_the_record_is_read_back() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("releasekeepwire", "setting")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let text = "name = 'release_files'\ngroup = 'release'\ndomain = { values = ['off', 'stable', 'all'] }\n\
                    default = 'stable'\nreason = 'norm'";
        let mut web = system();
        web.package.elements.push(Element {
            id: "release_files".into(),
            kind: ElementKind::Setting,
            class: Class::Quality,
            text: text.into(),
            ..package().elements.remove(0)
        });
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        assert_eq!(channels(&core), [false, false]);
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        assert_eq!(channels(&core), [true, false]);
        for (word, want) in [("all", [true, true]), ("off", [false, false])] {
            let all = effective_settings(core.events_after(0), "p")?;
            let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
            let value = Value::Text(word.into());
            override_setting(
                &mut core,
                "p",
                &settings,
                "release_files",
                value,
                &Actor::Center,
                "test",
            )?;
            assert_eq!(channels(&core), want);
        }
        let build = BuildRecord {
            commit: "abc".into(),
            env_version: 3,
            commands: vec!["make".into()],
        };
        let kept = keep(&[("a.txt".into(), b"abc".to_vec())], build);
        record(&mut core, "p", "1.2.3", &kept)?;
        let written = core.events_after(0).last().map(|r| r.event().clone());
        let event = written.ok_or("no event")?;
        assert_eq!(event.kind, KIND);
        let data = event.data.ok_or("no data")?;
        assert_eq!(data["version"], "1.2.3");
        assert_eq!(serde_json::from_value::<Kept>(data["kept"].clone())?, kept);
        Ok(())
    }
}
