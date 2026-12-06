//! What a released version kept (files, hashes, build record) and the project card line when the setting is off (R-152).

use kapel_env::declared::Value;
use kapel_journal::Recorded;
use kapel_merge::releasekeep::Kept;
use kapel_wire::declaredvalue::effective_settings;

/// The files, hashes and build record the release of `version` journaled; None when it kept nothing.
pub fn kept_of(events: &[Recorded], project: &str, version: &str) -> Option<Kept> {
    let all = events.iter().map(Recorded::event);
    let mut kept = all.filter(|e| e.project == project && e.kind == "release_files_kept");
    let data = kept.find(|e| e.data.as_ref().is_some_and(|d| d["version"] == version))?;
    serde_json::from_value(data.data.as_ref()?["kept"].clone()).ok()
}

/// The line of the project card data when the effective release_files is off.
pub fn card_line(events: &[Recorded], project: &str) -> Option<&'static str> {
    let settings = effective_settings(events, project).ok()?;
    let found = settings.iter().find(|e| e.setting.declaration.name == "release_files");
    matches!(found?.setting.current, Value::Text(ref text) if text == "off").then_some("release files: off")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{card_line, kept_of};
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_journal::Who;
    use kapel_merge::releasekeep::{BuildRecord, keep};
    use kapel_model::Role;
    use kapel_system::{record::Author, system::System};
    use kapel_wire::releasekeepwire::record;
    use kapel_wire::systemword::{Asked, create_system};
    use serde_json::json;

    pub(crate) fn project(tag: &str, default: &str) -> Result<Core, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-{tag}-{default}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = format!(
            "name = 'release_files'\ngroup = 'release'\ndomain = {{ values = ['off', 'stable', 'all'] }}\n\
             default = '{default}'\nreason = 'norm'"
        );
        let element = json!({"id": "release_files", "kind": "setting", "class": "quality", "topic": "other", "enabled": true, "text": text});
        let package = json!({"version": 1, "elements": [element], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let who = json!({"role": "owner"});
        let data = json!({"card": card, "package": package});
        let put = |kind: &str, data| json!({"seq": 0, "kind": kind, "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(put("project_registered", data))?)?;
        let system: System = serde_json::from_value(json!({
            "name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t", "package": package,
        }))?;
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let switched = put("project_system_switched", json!({"system": "web", "from": null}));
        core.record(serde_json::from_value(switched)?)?;
        Ok(core)
    }

    #[test]
    fn a_kept_file_shows_path_hash_and_build_commit_and_off_shows_the_card_line()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut core = project("keep", "stable")?;
        let build = BuildRecord {
            commit: "abc".into(),
            env_version: 3,
            commands: vec!["make".into()],
        };
        record(
            &mut core,
            "p",
            "1.0.0",
            &keep(&[("a.txt".into(), b"abc".to_vec())], build),
        )?;
        let kept = kept_of(core.events_after(0), "p", "1.0.0").ok_or("nothing kept")?;
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(kept.files, [("a.txt".to_string(), hash.to_string())]);
        assert_eq!(kept.build.commit, "abc");
        assert_eq!(kept_of(core.events_after(0), "p", "1.0.1"), None);
        assert_eq!(card_line(core.events_after(0), "p"), None);
        let off = project("keep", "off")?;
        assert_eq!(card_line(off.events_after(0), "p"), Some("release files: off"));
        assert_eq!(kept_of(off.events_after(0), "p", "1.0.0"), None);
        Ok(())
    }
}
