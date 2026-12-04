//! A system change that needs the owner's word waits as a notification (R-088, R-021, R-017).

use kapel_core::core::{Core, CoreError};
use kapel_journal::KAPEL_WIDE;
use kapel_model::Role;
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;

use crate::base::draft_in;
use crate::inbox::record_item;
use crate::systemword::systems_from_journal;

/// The id of a waiting item is this prefix and the session number.
pub const ITEM_PREFIX: &str = "system-word/";
const WAITS: &str = "system_change_waits_word";
/// The project of the owner's words about systems.
const WORD_PROJECT: &str = "kapel";

/// Records the change the session `number` wrote for `system` as waiting, with its inbox item, in one batch;
/// an unknown system records nothing.
pub fn wait_for_word(core: &mut Core, number: &str, system: &str, text: &str, reason: &str) -> Result<(), String> {
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let stored = store
        .get(system)
        .ok_or_else(|| format!("there is no system {system}"))?;
    let version = stored.system().version().0;
    let data = json!({"session": number, "system": system, "version": version, "text": text});
    let id = format!("{ITEM_PREFIX}{number}");
    let title = format!("System {system} waits for your word: {reason}");
    let kind = InboxKind::SecurityLoosening;
    let item = InboxItem::new(&id, WORD_PROJECT, kind, &title, system).map_err(|e| format!("{e:?}"))?;
    let recorded = core.batch(|core| {
        core.record(draft_in(KAPEL_WIDE, WAITS, Role::Program, None, data))?;
        record_item(core, &item)
    });
    recorded.map_err(|e: CoreError| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::waiting_from_events;
    use crate::systemauthored::apply_authored;
    use crate::testdir::TestDir;

    #[test]
    fn a_waiting_change_is_recorded_with_its_item_and_an_unknown_system_records_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemwaits", "wait")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let file = json!({
            "name": "web", "logic": "build in steps", "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
            "package": {"version": 3, "docs": [], "elements": [{"id": "secrets", "kind": "guard",
                "class": "security", "topic": "secrets", "enabled": true, "text": "no secrets"}]},
        });
        apply_authored(&mut core, "system-1", None, &file.to_string())?;
        let before = core.events_after(0).to_vec();
        let unknown = wait_for_word(&mut core, "system-2", "docs", "new text", "why");
        assert_eq!(unknown, Err("there is no system docs".to_string()));
        assert_eq!(core.events_after(0), before);
        wait_for_word(&mut core, "system-2", "web", "new text", "secrets goes off")?;
        let reopened = Core::open(&path)?;
        let events = reopened.events_after(0);
        // The last record is the start of the reopened program.
        let [waits, added, _] = &events[before.len()..] else {
            return Err("not two records".into());
        };
        let waits = waits.event();
        assert_eq!((waits.kind.as_str(), waits.project.as_str()), (WAITS, KAPEL_WIDE));
        assert_eq!(waits.who.role, Role::Program);
        let data = json!({"session": "system-2", "system": "web", "version": 3, "text": "new text"});
        assert_eq!(waits.data, Some(data));
        let subject = added.event().data.as_ref().and_then(|data| data["subject"].as_str());
        assert_eq!(subject, Some("web"));
        let waiting = waiting_from_events(events);
        let [item] = waiting.as_slice() else {
            return Err("not one waiting item".into());
        };
        assert_eq!(
            (item.id.as_str(), item.project.as_str(), item.kind.as_str()),
            ("system-word/system-2", "kapel", "security_loosening")
        );
        assert_eq!(item.title, "System web waits for your word: secrets goes off");
        Ok(())
    }
}
