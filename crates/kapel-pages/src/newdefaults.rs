//! The defaults of a new session of a project, folded from the journal (R-004).

use crate::card;
use kapel_journal::Recorded;
use kapel_link::SessionDefaults;

/// The device a new session starts on unless the Live hook says otherwise.
const DEVICE: &str = "local";

/// What the journal gives for a new session of `project`; folder and model are empty when it holds none.
pub fn defaults(events: &[Recorded], project: &str, now_ms: u64) -> SessionDefaults {
    let info = card::project_info(events, project, now_ms);
    let folder = info.folders.into_iter().find(|f| f.device == DEVICE);
    SessionDefaults {
        device: DEVICE.to_string(),
        folder: folder.map(|f| f.folder).unwrap_or_default(),
        role: "center".to_string(),
        model: info.center_models.into_iter().next().unwrap_or_default(),
        effort: "medium".to_string(),
        permissions: "default".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::{Live, NoLive};
    use kapel_core::core::Core;
    use kapel_core::pages::Refusal;
    use kapel_link::{Page, Query};
    use serde_json::{Value, json};
    use std::path::PathBuf;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn put(core: &mut Core, kind: &str, who: Value, data: Value) -> R {
        let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    /// A core with the registered project "p".
    fn registered(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": package});
        put(&mut core, "project_registered", json!({"role": "program"}), data)?;
        Ok((dir, core))
    }

    fn center(core: &mut Core, number: &str, device: &str, folder: &str) -> R {
        let data = json!({
            "number": number, "device": device, "folder": folder, "role": "center", "model": "opus",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "started_by": null,
        });
        put(
            core,
            "session_created",
            json!({"role": "center", "session": number}),
            data,
        )
    }

    fn asked(live: impl Live, core: &Core, project: &str) -> Result<Page, Refusal> {
        let query = Query::NewSessionDefaults {
            project: project.to_string(),
        };
        Backend::new(live).page_at(core, &query, 0)
    }

    fn expected(folder: &str, model: &str) -> SessionDefaults {
        SessionDefaults {
            device: "local".into(),
            folder: folder.into(),
            role: "center".into(),
            model: model.into(),
            effort: "medium".into(),
            permissions: "default".into(),
        }
    }

    #[test]
    fn the_defaults_come_from_the_recorded_center_session_on_the_local_device() -> R {
        let (_dir, mut core) = registered("defaults")?;
        let empty = asked(NoLive, &core, "p");
        assert!(
            matches!(&empty, Ok(Page::NewSessionDefaults(d)) if *d == expected("", "")),
            "{empty:?}"
        );
        center(&mut core, "1", "far", "f1")?;
        center(&mut core, "2", "local", "f2")?;
        center(&mut core, "3", "local", "f3")?;
        let found = asked(NoLive, &core, "p");
        assert!(
            matches!(&found, Ok(Page::NewSessionDefaults(d)) if *d == expected("f2", "opus")),
            "{found:?}"
        );
        Ok(())
    }

    /// Replaces the model of the journal defaults.
    struct OtherModel;

    impl Live for OtherModel {
        fn session_defaults(&mut self, _project: &str, found: SessionDefaults) -> SessionDefaults {
            SessionDefaults {
                model: "other".into(),
                ..found
            }
        }
    }

    #[test]
    fn an_unknown_project_is_refused_and_the_hook_may_replace_the_model() -> R {
        let (_dir, mut core) = registered("defaults-hook")?;
        center(&mut core, "1", "local", "f1")?;
        let unknown = asked(OtherModel, &core, "nope");
        assert!(
            matches!(&unknown, Err(Refusal::Refused(why)) if why == "no project nope"),
            "{unknown:?}"
        );
        let replaced = asked(OtherModel, &core, "p");
        assert!(
            matches!(&replaced, Ok(Page::NewSessionDefaults(d)) if *d == expected("f1", "other")),
            "{replaced:?}"
        );
        Ok(())
    }
}
