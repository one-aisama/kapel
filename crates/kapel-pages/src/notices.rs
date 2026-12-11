//! The notifications window: items that wait for the owner, folded from the journal (R-124, R-139).

use kapel_env::toolneed::{gate_runner, install_command, install_failed, nothing_to_install, tool_setting};
use kapel_journal::Recorded;
use kapel_link::{Notification, NotificationKind};
use kapel_project::archive::archived;
use kapel_sessions::oldestopen::oldest_open;
use kapel_sessions::{Group, QUESTION_TOOL, Registry, sessions_by_state};
use kapel_wire::inbox::waiting_from_events;
use serde_json::Value;
use std::collections::BTreeSet;

/// The start of the notification id of an inbox item for a held session request; the session number follows (R-006).
const HELD_ITEM: &str = "inbox/owner-request/";

/// Whether an item of this kind without recorded options is answered by an acknowledgement.
pub(crate) fn acknowledged(kind: &str) -> bool {
    matches!(
        kind,
        "center_question" | "stack_choice" | "device_needed" | "rollback_message" | "usage_threshold"
    )
}

/// Whether the inbox item tells of a tool a gate run could not install: the owner picks one of two answers.
pub(crate) fn missing_tool(id: &str, kind: &str) -> bool {
    id.starts_with("tool/") && kind == "device_needed"
}

/// Whether the inbox item tells of a history that cannot be read: its second answer builds without safety nets.
pub(crate) fn unread_history(id: &str, kind: &str) -> bool {
    id.starts_with("hot-spots-") && kind == "center_question"
}

/// The open inbox items first (the ones that block work above the others, each group newest first), then one item for every session that needs the owner. An item for a held request of
/// such a session is not listed apart: the oldest of them gives the session's row its title. The items of an archived
/// project are not listed until it is returned (R-134).
pub fn notifications(events: &[Recorded], now_ms: u64) -> Vec<Notification> {
    let waiting = waiting_from_events(events);
    let blocking: BTreeSet<String> = waiting
        .iter()
        .filter(|item| item.waits_unit.is_some() || item.id.starts_with("dirty-main-"))
        .map(|item| format!("inbox/{}", item.id))
        .collect();
    let mut items: Vec<Notification> = waiting
        .into_iter()
        .map(|item| {
            let added = events.iter().map(Recorded::event).find(|e| {
                e.kind == "inbox_item_added"
                    && e.data.as_ref().and_then(|d| d.get("id")).and_then(Value::as_str) == Some(&item.id)
            });
            let data = added.and_then(|e| e.data.as_ref());
            let options = data.and_then(|d| d.get("options")).and_then(Value::as_array);
            let recommended = data.and_then(|d| d.get("recommended")).and_then(Value::as_u64);
            let mut listed: Vec<String> = options.map_or_else(Vec::new, |o| {
                o.iter().filter_map(Value::as_str).map(String::from).collect()
            });
            let tool = missing_tool(&item.id, &item.kind);
            if tool {
                let subject = data.and_then(|d| d.get("subject")).and_then(Value::as_str);
                listed = Vec::new();
                if let Some(name) = subject.filter(|name| !nothing_to_install(name)) {
                    if install_failed(&item.title) {
                        listed.push("Try the install again".into());
                    }
                    listed.push(if install_failed(&item.title) {
                        "I installed it myself".into()
                    } else if install_command(name).is_some() {
                        "Install the tool".into()
                    } else {
                        format!("I installed {name} myself, check again")
                    });
                }
                if subject.and_then(tool_setting).is_some() {
                    listed.push("Switch the check off".into());
                } else if subject.is_some_and(gate_runner) {
                    listed.push("Leave the unit red".into());
                }
            }
            let seen = listed.is_empty() && acknowledged(&item.kind);
            if seen {
                listed.push("Seen".into());
            }
            Notification {
                id: format!("inbox/{}", item.id),
                project: item.project,
                kind: match item.kind.as_str() {
                    "usage_threshold" => NotificationKind::Usage,
                    _ if seen || tool => NotificationKind::Question,
                    "view_question" | "center_question" | "stack_choice" | "plan_item_change" => {
                        NotificationKind::Question
                    }
                    "version_release" => NotificationKind::VersionRelease,
                    "security_loosening" | "security_permission" => NotificationKind::Security,
                    _ => NotificationKind::Other,
                },
                title: item.title,
                session: held_session(&item.id, &item.kind),
                options: if item.kind == "plan_item_change" {
                    vec!["Yes".into(), "No".into()]
                } else {
                    listed
                },
                recommended: recommended.and_then(|n| u32::try_from(n).ok()),
                questions: Vec::new(),
            }
        })
        .collect();
    let asks: Vec<_> = items.iter().map(|item| same_ask(events, item)).collect();
    let mut at = 0;
    items.retain(|_| {
        at += 1;
        asks[at - 1].is_none() || !asks[at..].contains(&asks[at - 1])
    });
    let registry = Registry::from_events(events);
    let overview = sessions_by_state(&registry, events, &[], now_ms);
    let asking = overview.groups.iter().filter(|(group, _)| *group == Group::NeedsOwner);
    for row in asking.flat_map(|(_, rows)| rows) {
        let latest = events
            .iter()
            .map(Recorded::event)
            .rfind(|e| e.kind == "permission_request" && e.who.session.as_deref() == Some(row.number.as_str()));
        let tool = latest
            .and_then(|e| e.data.as_ref()?.get("tool")?.as_str())
            .unwrap_or_default();
        let own = format!("{HELD_ITEM}{}/", row.number);
        let mut held = None;
        items.retain(|item| {
            let beside = item.project == row.project && item.id.starts_with(&own);
            if beside {
                held.get_or_insert_with(|| item.title.clone());
            }
            !beside
        });
        items.push(Notification {
            id: format!("session/{}", row.number),
            project: row.project.clone(),
            kind: if tool == QUESTION_TOOL {
                NotificationKind::Question
            } else {
                NotificationKind::Permission
            },
            title: held.unwrap_or_else(|| format!("{}: {tool}", row.name)),
            session: Some(row.number.clone()),
            options: Vec::new(),
            recommended: None,
            questions: Vec::new(),
        });
    }
    fold_held_questions(&mut items, events);
    let projects: BTreeSet<String> = items.iter().map(|item| item.project.clone()).collect();
    let gone: BTreeSet<String> = projects.into_iter().filter(|p| archived(p, events)).collect();
    items.retain(|item| !gone.contains(&item.project));
    let (mut inbox, rest): (Vec<_>, Vec<_>) = items.into_iter().partition(|item| item.id.starts_with("inbox/"));
    inbox.reverse();
    inbox.sort_by_key(|item| !blocking.contains(&item.id));
    inbox.into_iter().chain(rest).collect()
}

/// What makes two open questions one: the project, kind, subject, options and plan change of a question item, and its
/// title in place of the options when it has none (None for any other item).
pub(crate) fn same_ask(events: &[Recorded], item: &Notification) -> Option<(String, String, String, Value)> {
    let id = item.id.strip_prefix("inbox/")?;
    let data = events.iter().map(Recorded::event).find_map(|e| {
        let data = e.data.as_ref()?;
        (e.kind == "inbox_item_added" && data.get("id")?.as_str() == Some(id)).then_some(data)
    })?;
    let kind = data.get("kind")?.as_str()?;
    let subject = data.get("subject")?.as_str().filter(|s| !s.is_empty())?;
    matches!(kind, "center_question" | "view_question" | "plan_item_change").then_some(())?;
    let mut options = data.get("options").cloned().unwrap_or_default();
    if options.is_null() || options.as_array().is_some_and(Vec::is_empty) {
        options = serde_json::json!({"title": item.title});
    }
    let change = data.get("plan_change").cloned().unwrap_or_default();
    let asked = Value::Array(vec![options, change]);
    Some((item.project.clone(), kind.to_owned(), subject.to_owned(), asked))
}

/// The other open inbox items that ask what the item `id` asks.
pub(crate) fn open_twins(events: &[Recorded], id: &str) -> Vec<kapel_wire::inbox::WaitingItem> {
    let asking = |item: &kapel_wire::inbox::WaitingItem| {
        let shown = Notification {
            id: format!("inbox/{}", item.id),
            project: item.project.clone(),
            kind: NotificationKind::Other,
            title: item.title.clone(),
            session: None,
            options: Vec::new(),
            recommended: None,
            questions: Vec::new(),
        };
        same_ask(events, &shown)
    };
    let waiting = waiting_from_events(events);
    let Some(ask) = waiting.iter().find(|item| item.id == id).and_then(asking) else {
        return Vec::new();
    };
    let same = |item: &kapel_wire::inbox::WaitingItem| item.id != id && asking(item).as_ref() == Some(&ask);
    waiting.into_iter().filter(same).collect()
}

/// The number of the session that asked, for an inbox item of a project question held for it (R-125).
fn held_session(id: &str, kind: &str) -> Option<String> {
    let asked = matches!(kind, "center_question" | "view_question");
    let rest = id.strip_prefix(HELD_ITEM.trim_start_matches("inbox/"))?;
    let number = rest.split('/').next().filter(|n| !n.is_empty())?;
    asked.then(|| number.to_owned())
}

/// An inbox item of a held request whose session is not marked as needing the owner (it finished a turn and went on)
/// is still the session's question when the oldest open request uses the question tool: it becomes the session's
/// item, with no acknowledgement to offer.
fn fold_held_questions(items: &mut Vec<Notification>, events: &[Recorded]) {
    let mut at = 0;
    while at < items.len() {
        let rest = items[at].id.strip_prefix(HELD_ITEM);
        let number = rest.and_then(|rest| rest.split('/').next()).map(str::to_owned);
        if let Some(number) = number.filter(|n| oldest_open(events, n) == Some(QUESTION_TOOL)) {
            let id = format!("session/{number}");
            if items.iter().any(|item| item.id == id) {
                items.remove(at);
                continue;
            }
            let item = &mut items[at];
            item.id = id;
            item.kind = NotificationKind::Question;
            item.session = Some(number);
            item.options.clear();
        }
        at += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_project::archive::{archive_project, return_project};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::store::SystemStore;
    use serde_json::json;
    use std::path::PathBuf;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// Records an event of `project`; with a session number it carries that session's record.
    fn put(core: &mut Core, project: &str, session: Option<&str>, kind: &str, extra: Value) -> R {
        let mut data = json!({
            "number": session, "device": "d", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "started_by": null,
        });
        if let (Some(data), Some(extra)) = (data.as_object_mut(), extra.as_object()) {
            data.extend(extra.clone());
        }
        let who = json!({"role": "executor", "session": session});
        let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "data": data});
        Ok(core.record(serde_json::from_value(event)?).map(drop)?)
    }

    #[test]
    fn open_items_of_the_inbox_and_the_sessions_are_listed() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-notices-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let item = |id: &str, kind: &str| json!({"id": id, "project": "p", "kind": kind, "title": "t", "options": ["a", "b"], "recommended": 1});
        put(&mut core, "p", None, "inbox_item_added", item("i1", "version_release"))?;
        put(
            &mut core,
            "p",
            None,
            "inbox_item_added",
            item("i2", "security_permission"),
        )?;
        put(&mut core, "p", None, "inbox_item_answered", json!({"item_id": "i2"}))?;
        for (number, tool, role) in [("1", QUESTION_TOOL, "center"), ("2", "Bash", "executor")] {
            let own = json!({"role": role});
            put(&mut core, "p", Some(number), "session_created", own.clone())?;
            put(&mut core, "p", Some(number), "session_init", own)?;
            put(
                &mut core,
                "p",
                Some(number),
                "permission_request",
                json!({"tool": tool}),
            )?;
        }
        let items = notifications(core.events_after(0), 0);
        let got: Vec<_> = items.iter().map(|n| format!("{} {:?}", n.id, n.kind)).collect();
        assert_eq!(
            got,
            ["inbox/i1 VersionRelease", "session/1 Question", "session/2 Permission"]
        );
        assert_eq!(
            (items[0].options.clone(), items[0].recommended),
            (vec!["a".into(), "b".into()], Some(1))
        );
        assert_eq!(items[2].title, "session 2: Bash");
        assert_eq!(items[2].session.as_deref(), Some("2"));
        Ok(())
    }

    #[test]
    fn blocking_items_come_first_and_each_group_lists_the_newest_first_with_nothing_cut() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-notices-order-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for n in 0..50 {
            let id = if n == 3 {
                "dirty-main-early".to_owned()
            } else {
                format!("i{n}")
            };
            let item = json!({"id": id, "project": "p", "kind": "center_question", "title": "t"});
            put(&mut core, "p", None, "inbox_item_added", item)?;
        }
        let items = notifications(core.events_after(0), 0);
        let ids: Vec<_> = items.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(items.len(), 50);
        assert_eq!(ids[..3], ["inbox/dirty-main-early", "inbox/i49", "inbox/i48"]);
        assert_eq!(ids[49], "inbox/i0");
        Ok(())
    }

    #[test]
    fn an_item_of_a_held_request_and_its_session_are_one_row() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-notices-held-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let security = "permission request of class \"security\": Bash";
        let question = "center's question";
        for (number, tool, role) in [("1", QUESTION_TOOL, "center"), ("2", "Bash", "executor")] {
            let own = json!({"role": role});
            put(&mut core, "p", Some(number), "session_created", own.clone())?;
            put(&mut core, "p", Some(number), "session_init", own)?;
            let asked = json!({"tool": tool});
            put(&mut core, "p", Some(number), "permission_request", asked)?;
        }
        // The last item belongs to a session that has no row: it stays listed.
        for (id, kind, title) in [
            ("owner-request/1/4", "center_question", question),
            ("owner-request/2/8", "security_permission", security),
            ("owner-request/9/9", "center_question", question),
            ("owner-request/2/10", "security_permission", "a later request"),
        ] {
            let item = json!({"id": id, "project": "p", "kind": kind, "title": title});
            put(&mut core, "p", None, "inbox_item_added", item)?;
        }
        let items = notifications(core.events_after(0), 0);
        assert_eq!(items[0].session.as_deref(), Some("9"));
        let got: Vec<_> = items
            .iter()
            .map(|n| (n.id.as_str(), n.kind.clone(), n.title.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("inbox/owner-request/9/9", NotificationKind::Question, question),
                ("session/1", NotificationKind::Question, question),
                ("session/2", NotificationKind::Permission, security),
            ]
        );
        Ok(())
    }

    #[test]
    fn the_item_of_a_question_after_a_finished_turn_is_the_session_row_without_seen() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-notices-again-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for kind in ["session_created", "session_init", "session_result", "session_init"] {
            put(&mut core, "p", Some("11"), kind, json!({"role": "center"}))?;
        }
        let asked = json!({"tool": QUESTION_TOOL});
        put(&mut core, "p", Some("11"), "permission_request", asked)?;
        let item = json!({"id": "owner-request/11/241", "project": "p", "kind": "center_question", "title": "Which?"});
        put(&mut core, "p", None, "inbox_item_added", item)?;
        let items = notifications(core.events_after(0), 0);
        let got: Vec<_> = items.iter().map(|n| (n.id.as_str(), n.options.len())).collect();
        assert_eq!(got, [("session/11", 0)]);
        assert_eq!(items[0].kind, NotificationKind::Question);
        Ok(())
    }

    #[test]
    fn the_items_of_an_archived_project_are_listed_again_after_its_return() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-notices-archive-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let reg = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let owner: Who = serde_json::from_value(json!({"role": "owner"}))?;
        core.record(registration_event(&reg, owner.clone())?)?;
        for project in ["p", "q"] {
            let item = json!({"id": project, "project": project, "kind": "version_release", "title": "t"});
            put(&mut core, project, None, "inbox_item_added", item)?;
        }
        for kind in ["session_created", "session_init"] {
            put(&mut core, "p", Some("1"), kind, json!({}))?;
        }
        put(&mut core, "p", Some("1"), "permission_request", json!({"tool": "Bash"}))?;
        let listed = |core: &Core| -> Vec<String> {
            let items = notifications(core.events_after(0), 0);
            items.into_iter().map(|n| n.id).collect()
        };
        let all = ["inbox/q", "inbox/p", "session/1"];
        assert_eq!(listed(&core), all);
        let archive = archive_project("p", core.events_after(0), owner.clone()).map_err(|e| format!("{e:?}"))?;
        core.record(archive)?;
        assert_eq!(listed(&core), ["inbox/q"]);
        let back = return_project("p", core.events_after(0), owner, &SystemStore::default());
        core.record(back.map_err(|e| format!("{e:?}"))?)?;
        assert_eq!(listed(&core), all);
        Ok(())
    }

    /// Records open `view_question` items as (id, title, subject, options) and returns the listed titles.
    fn listed_asks(
        asks: &[(&str, &str, &str, &str)],
        answer: Option<&str>,
    ) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-notices-same-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for (id, title, subject, options) in asks {
            let options: Vec<&str> = options.split(',').filter(|o| !o.is_empty()).collect();
            let item = json!({"id": id, "project": "p", "kind": "view_question", "title": title, "subject": subject, "options": options});
            put(&mut core, "p", None, "inbox_item_added", item)?;
        }
        if let Some(id) = answer {
            put(&mut core, "p", None, "inbox_item_answered", json!({"item_id": id}))?;
        }
        Ok(notifications(core.events_after(0), 0)
            .into_iter()
            .map(|n| n.title)
            .collect())
    }

    #[test]
    fn open_questions_of_one_subject_and_options_are_one_row_with_the_newest_title() -> R {
        let same = [
            ("a", "old", "RULE-6-1", "Keep,Drop"),
            ("b", "new", "RULE-6-1", "Keep,Drop"),
        ];
        assert_eq!(listed_asks(&same, None)?, ["new"]);
        let options = [
            ("a", "old", "RULE-6-1", "Keep,Drop"),
            ("b", "new", "RULE-6-1", "Keep,Cut"),
        ];
        assert_eq!(listed_asks(&options, None)?, ["new", "old"]);
        let subjects = [
            ("a", "old", "RULE-6-1", "Keep,Drop"),
            ("b", "new", "RULE-6-2", "Keep,Drop"),
        ];
        assert_eq!(listed_asks(&subjects, None)?, ["new", "old"]);
        assert_eq!(listed_asks(&same, Some("b"))?, ["old"]);
        let different = [("a", "old", "RULE-6-1", ""), ("b", "new", "RULE-6-1", "")];
        assert_eq!(listed_asks(&different, None)?, ["new", "old"]);
        let equal = [("a", "same", "RULE-6-1", ""), ("b", "same", "RULE-6-1", "")];
        assert_eq!(listed_asks(&equal, None)?, ["same"]);
        Ok(())
    }
}
