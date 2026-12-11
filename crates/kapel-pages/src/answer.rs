//! The owner's answer to a session permission notification (R-124, R-139).

use crate::live::Live;
use crate::viewaction::{asked_view, confirmed};
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_env::toolneed::{install_command, install_failed, nothing_to_install, off_value, tool_setting};
use kapel_journal::Recorded;
use kapel_link::{Done, Reply};
use kapel_model::Role;
use kapel_sessions::oldestopen::oldest_open;
use kapel_sessions::openrequest::OwnerReply;
use kapel_sessions::{Group, QUESTION_TOOL, Registry, SessionRecord, SessionState, group_of};
use kapel_wire::planrebuild::from_journal;
use kapel_wire::systemwaits;
use kapel_word::{
    Inbox, InboxItem, InboxKind, ItemState, Origin, OwnerWord, PlanChange, Subject, Verdict, WordKind, WordRecorder,
};
use serde_json::Value;

fn refused(text: impl Into<String>) -> Refusal {
    Refusal::Refused(text.into())
}

/// Answers the notification `session/<n>` as the owner.
pub fn answer(
    core: &mut Core,
    live: &mut impl Live,
    notification: &str,
    reply: &Reply,
    now_ms: u64,
) -> Result<Done, Refusal> {
    match notification.split_once('/') {
        Some(("session", number)) => answer_session(core, live, number, reply, now_ms),
        Some(("inbox", id)) => answer_inbox(core, live, id, reply, now_ms),
        _ => Err(refused(format!("no notification {notification}"))),
    }
}

fn panel() -> Origin {
    Origin::OwnerPanel { panel: "tui".into() }
}

/// The owner's word that this reply to the session's oldest open request is, if it is one.
fn session_word(
    events: &[Recorded],
    record: &SessionRecord,
    project: &str,
    reply: &OwnerReply,
    now_ms: u64,
) -> Result<Option<OwnerWord>, Refusal> {
    let tool = oldest_open(events, &record.number).unwrap_or_default();
    let (kind, text, verdict, reason) = if tool == QUESTION_TOOL {
        if record.role != Role::Center {
            return Ok(None);
        }
        let text = match reply {
            OwnerReply::Allow => String::new(),
            OwnerReply::Deny(text) | OwnerReply::Text(text) => text.clone(),
            OwnerReply::Answers(answers) => {
                let lines = answers
                    .iter()
                    .map(|(question, values)| format!("{question}: {}", values.join(", ")));
                lines.collect::<Vec<_>>().join("\n")
            }
        };
        (WordKind::CenterAnswer, text, None, None)
    } else {
        let kind = WordKind::PermissionAnswer;
        match reply {
            OwnerReply::Allow => (kind, format!("{tool}: allow"), Some(Verdict::Yes), None),
            OwnerReply::Deny(why) => (kind, why.clone(), Some(Verdict::No), Some(why.clone())),
            OwnerReply::Text(_) | OwnerReply::Answers(_) => return Ok(None),
        }
    };
    let subject = Subject {
        project: project.into(),
        target: format!("session/{}", record.number),
    };
    WordRecorder::new()
        .record(panel(), kind, text, subject, now_ms, verdict, reason, None)
        .map(Some)
        .map_err(|e| refused(e.to_string()))
}

fn answer_session(
    core: &mut Core,
    live: &mut dyn Live,
    number: &str,
    reply: &Reply,
    now_ms: u64,
) -> Result<Done, Refusal> {
    let events = core.events_after(0);
    let registry = Registry::from_events(events);
    // The reply goes to the oldest open request, so that one has to be the owner's.
    let oldest = oldest_open(events, number);
    // A request still open means the session waits, whatever state the registry holds: a session of
    // several turns is back from `Finished` by a new init, which the state machine does not take.
    let entry = registry.get(number).filter(|entry| {
        let state = Some(SessionState::WaitingPermission);
        oldest.is_some_and(|tool| group_of(state, entry.record.role, Some(tool)) == Group::NeedsOwner)
    });
    let entry = entry.ok_or_else(|| refused(format!("session {number} does not wait for the owner")))?;
    let (record, project) = (entry.record.clone(), entry.project.clone());
    let owner_reply = match reply {
        Reply::Allow => OwnerReply::Allow,
        Reply::Deny { reason } => OwnerReply::Deny(reason.clone()),
        Reply::Text { text } => OwnerReply::Text(text.clone()),
        Reply::Answers { answers } => OwnerReply::Answers(answers.clone()),
        _ => return Err(refused("this reply does not fit a session request")),
    };
    let word = session_word(events, &record, &project, &owner_reply, now_ms)?;
    live.answer(number, &owner_reply)?;
    let recorded = core
        .batch(|core| {
            if let Some(word) = &word {
                kapel_wire::word::record_word(core, word)?;
            }
            kapel_wire::session::record_permission_answered(core, &record, &project)
        })
        .map_err(|e| Refusal::Unavailable(e.to_string()))?;
    Ok(Done {
        seq: Some(recorded.event().seq),
    })
}

fn answer_inbox(core: &mut Core, live: &mut impl Live, id: &str, reply: &Reply, now_ms: u64) -> Result<Done, Refusal> {
    let events = core.events_after(0);
    if !kapel_wire::inbox::waiting_from_events(events)
        .iter()
        .any(|w| w.id == id)
    {
        return Err(refused(format!("inbox item {id} does not wait for the owner")));
    }
    let added = events.iter().map(|r| r.event());
    let added = added.filter(|e| e.kind == "inbox_item_added");
    let mut added = added.filter(|e| e.data.as_ref().and_then(|d| d.get("id")).and_then(Value::as_str) == Some(id));
    let event = added
        .next_back()
        .ok_or_else(|| refused(format!("inbox item {id} has no record")))?;
    let data = event.data.clone().unwrap_or_default();
    let text = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let kind: InboxKind = serde_json::from_value(Value::String(text("kind"))).map_err(|e| refused(e.to_string()))?;
    let options = data.get("options").and_then(Value::as_array);
    let mut item = InboxItem {
        id: text("id"),
        project: text("project"),
        kind,
        title: text("title"),
        subject: text("subject"),
        options: options
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect(),
        recommended: data
            .get("recommended")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok()),
        waits_unit: event.unit.clone(),
        plan_change: None,
        state: ItemState::Open,
    };
    let mut reply = reply.clone();
    if kind == InboxKind::PlanItemChange {
        let change = data.get("plan_change").cloned().unwrap_or_default();
        let change: PlanChange = serde_json::from_value(change)
            .map_err(|_| refused(format!("inbox item {id} has no recorded plan change")))?;
        let rebuilt = InboxItem::plan_item(id, &item.project, &item.title, &item.subject, change);
        item = InboxItem {
            waits_unit: item.waits_unit,
            ..rebuilt.map_err(|e| refused(e.to_string()))?
        };
    }
    // The owner's word on a template step, a retold view or a waiting system change, like a plan item change,
    // is a yes or a no, not an option.
    let view = asked_view(events, &item).map(str::to_string);
    let system_waits = id.starts_with(systemwaits::ITEM_PREFIX);
    // The Base version item at the review round limit reuses View: raise_item makes it a ViewQuestion,
    // which records a View word on its target, so no new WordKind is needed.
    let confirms = id.starts_with("step/") || system_waits || view.is_some();
    // A choice among the offered stacks names one of them. A choice on a bare Yes and No is still a verdict.
    let picked = match &reply {
        Reply::Choice { index, .. } if kind == InboxKind::StackChoice && item.options != ["Yes", "No"] => {
            let name = usize::try_from(*index).ok().and_then(|n| item.options.get(n));
            name.cloned().map(|name| (*index, name))
        }
        _ => None,
    };
    if let Some((index, text)) = &picked {
        reply = Reply::Choice {
            index: *index,
            text: text.clone(),
        };
    } else if confirms {
        item.options.clear();
    }
    if (confirms && picked.is_none()) || kind == InboxKind::PlanItemChange {
        reply = verdict_reply(reply)?;
    }
    // The second answer on a missing tool or an unread history switches the check off, as does the only answer of a
    // check with nothing to analyse; a refused change leaves the item waiting.
    let failed = crate::notices::missing_tool(id, kind.machine_name()) && install_failed(&item.title);
    let switched = if crate::notices::missing_tool(id, kind.machine_name()) {
        let setting = tool_setting(&item.subject);
        let second = if failed { 2 } else { 1 };
        if setting.is_none() && matches!(reply, Reply::Choice { index, .. } if index == second) {
            let tool = &item.subject;
            return Err(refused(format!("no check can be switched off for the tool {tool}")));
        }
        setting
    } else {
        crate::notices::unread_history(id, kind.machine_name()).then_some("safety_nets")
    };
    let nothing = crate::notices::missing_tool(id, kind.machine_name()) && nothing_to_install(&item.subject);
    let off_index = if failed { 2 } else { u32::from(!nothing) };
    if let Reply::Choice { index, text } = &reply
        && *index == off_index
        && let Some(setting) = switched
    {
        // Another item or an earlier try may have left it off; a blank reason still goes to be refused.
        let settings = kapel_wire::declaredvalue::effective_settings(core.events_after(0), &item.project);
        let off_text = off_value(setting);
        let off = kapel_env::declared::Value::Text(off_text.into());
        let stands = settings.is_ok_and(|all| {
            let mut all = all.iter().map(|e| &e.setting);
            all.any(|s| s.declaration.name == setting && s.current == off)
        });
        if !stands || text.trim().is_empty() {
            crate::declared::set(core, &item.project, setting, off_text, text, now_ms)?;
        }
        // An item with recorded options keeps its choice: the inbox refuses a bare text for it.
        if item.options.is_empty() {
            reply = Reply::Text { text: text.clone() };
        }
    }
    let seen = item.options.is_empty() && crate::notices::acknowledged(kind.machine_name());
    let picked_first = matches!(reply, Reply::Choice { index: 0, .. });
    let (choice, words, verdict, reason) = match &reply {
        Reply::Yes { text } => (None, text.clone(), Some(Verdict::Yes), None),
        Reply::No { reason } => (None, reason.clone(), Some(Verdict::No), Some(reason.clone())),
        Reply::Text { text } => (None, text.clone(), None, None),
        Reply::Choice { index, text } if seen && (*index == 0 || failed && *index == 1) => {
            (None, text.clone(), None, None)
        }
        Reply::Choice { index, text } => (usize::try_from(*index).ok(), text.clone(), None, None),
        _ => return Err(refused("this reply does not fit an inbox item")),
    };
    // A yes on a retelling needs the plan: without it nothing is recorded and the item keeps waiting.
    let redirect = match view.filter(|_| verdict == Some(Verdict::Yes)) {
        Some(view) => {
            // Without a live plan the journal's own records of it are the plan (R-031).
            let plan = live.plan(&item.project);
            let plan = plan.or_else(|| from_journal(core.events_after(0), &item.project));
            let plan = plan.ok_or_else(|| Refusal::Unavailable("no plan for this project".to_string()))?;
            Some((view, plan))
        }
        None => None,
    };
    let mut inbox = Inbox::default();
    inbox.add(item).map_err(|e| refused(e.to_string()))?;
    let origin = panel();
    let mut recorder = WordRecorder::new();
    let answer = inbox.answer(id, origin, choice, words, now_ms, verdict, reason, &mut recorder);
    let answer = answer.map_err(|e| refused(e.to_string()))?;
    core.batch(|core| {
        kapel_wire::word::record_word(core, &answer.word)?;
        kapel_wire::inbox::record_answer(core, &answer)
    })
    .map_err(|e| Refusal::Unavailable(e.to_string()))?;
    if kind == InboxKind::VersionRelease {
        live.version_answered(core, &text("project"), &text("subject"))
            .map_err(after_record)?;
    }
    if crate::notices::missing_tool(id, kind.machine_name()) && !nothing && picked_first {
        let tool = text("subject");
        live.tool_answered(
            core,
            &text("project"),
            &tool,
            failed || install_command(&tool).is_some(),
        )
        .map_err(after_record)?;
    }
    if system_waits {
        systemwaits::answered(core, id).map_err(|e| after_record(refused(e)))?;
    }
    if let Some((view, plan)) = redirect {
        confirmed(core, live, &plan, &text("project"), &view).map_err(after_record)?;
    }
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

/// A failure that came after the owner's word was recorded.
fn after_record(refusal: Refusal) -> Refusal {
    let (Refusal::Refused(why) | Refusal::Unavailable(why)) = refusal;
    refused(format!("the answer is recorded; {why}"))
}

/// A reply to an item that takes only a yes or a no as a verdict: the first choice is yes, the second is no.
fn verdict_reply(reply: Reply) -> Result<Reply, Refusal> {
    match reply {
        Reply::Yes { .. } | Reply::No { .. } => Ok(reply),
        Reply::Choice { index: 0, text } => Ok(Reply::Yes { text }),
        Reply::Choice { index: 1, text } => Ok(Reply::No { reason: text }),
        _ => Err(refused("this reply does not fit a yes or no item")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[derive(Default)]
    struct Host {
        fail: bool,
        got: Vec<(String, OwnerReply)>,
        versions: Vec<(String, String)>,
        tools: Vec<(String, bool)>,
    }

    impl Live for Host {
        fn plan(&mut self, _project: &str) -> Option<kapel_plan::PlanFile> {
            kapel_plan::parse_plan("wave=1\n").ok()
        }

        fn answer(&mut self, session: &str, reply: &OwnerReply) -> Result<(), Refusal> {
            if self.fail {
                return Err(refused("gone"));
            }
            self.got.push((session.into(), reply.clone()));
            Ok(())
        }

        fn version_answered(&mut self, _core: &mut Core, project: &str, version: &str) -> Result<(), Refusal> {
            self.versions.push((project.into(), version.into()));
            if self.fail { Err(refused("no channel")) } else { Ok(()) }
        }

        fn tool_answered(
            &mut self,
            _core: &mut Core,
            _project: &str,
            tool: &str,
            install: bool,
        ) -> Result<(), Refusal> {
            self.tools.push((tool.into(), install));
            Ok(())
        }
    }

    type R = Result<(), Box<dyn std::error::Error>>;

    fn put(core: &mut Core, session: Option<&str>, kind: &str, extra: Value) -> R {
        let mut data = json!({
            "number": session, "device": "d", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "started_by": null,
        });
        if let (Some(data), Some(extra)) = (data.as_object_mut(), extra.as_object()) {
            data.extend(extra.clone());
        }
        let who = json!({"role": "executor", "session": session});
        let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who, "data": data});
        Ok(core.record(serde_json::from_value(event)?).map(drop)?)
    }

    #[test]
    fn session_request_is_answered_and_unknown_inbox_refused() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-answer-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        assert!(answer(&mut core, &mut host, "inbox/i1", &Reply::Allow, 5).is_err());
        let own = json!({"role": "executor"});
        put(&mut core, Some("1"), "session_created", own.clone())?;
        put(&mut core, Some("1"), "session_init", own)?;
        put(&mut core, Some("1"), "permission_request", json!({"tool": "Bash"}))?;
        let before = core.events_after(0).len();
        host.fail = true;
        assert!(answer(&mut core, &mut host, "session/1", &Reply::Allow, 7).is_err());
        assert_eq!(core.events_after(0).len(), before);
        host.fail = false;
        let done = answer(&mut core, &mut host, "session/1", &Reply::Allow, 7).map_err(|e| format!("{e:?}"))?;
        assert_eq!(host.got, [("1".to_string(), OwnerReply::Allow)]);
        assert_eq!(done.seq, core.events_after(0).last().map(|r| r.event().seq));
        assert_eq!(core.events_after(0).len(), before + 2);
        Ok(())
    }

    #[test]
    fn session_answers_are_recorded_as_the_owners_word() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-word-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        for (number, role, tool) in [
            ("1", "executor", "Bash"),
            ("2", "executor", "Write"),
            ("3", "center", QUESTION_TOOL),
            ("4", "executor", QUESTION_TOOL),
        ] {
            let own = json!({"role": role});
            put(&mut core, Some(number), "session_created", own.clone())?;
            put(&mut core, Some(number), "session_init", own)?;
            put(&mut core, Some(number), "permission_request", json!({"tool": tool}))?;
        }
        let blank = Reply::Deny { reason: " ".into() };
        let refusal = answer(&mut core, &mut host, "session/2", &blank, 4);
        assert!(matches!(&refusal, Err(Refusal::Refused(why)) if why == "the word has no text"));
        assert!(host.got.is_empty());
        let deny = Reply::Deny {
            reason: "not here".into(),
        };
        let text = Reply::Text { text: " Blue\n".into() };
        let cases = [
            (
                "1",
                Reply::Allow,
                "permission_answer",
                "Bash: allow",
                json!("yes"),
                Value::Null,
            ),
            (
                "2",
                deny,
                "permission_answer",
                "not here",
                json!("no"),
                json!("not here"),
            ),
            ("3", text.clone(), "center_answer", " Blue\n", Value::Null, Value::Null),
        ];
        for (at, (number, reply, kind, said, verdict, reason)) in (5_u64..).zip(cases) {
            let before = core.events_after(0).len();
            answer(&mut core, &mut host, &format!("session/{number}"), &reply, at).map_err(|e| format!("{e:?}"))?;
            let added: Vec<_> = core.events_after(0)[before..].iter().map(Recorded::event).collect();
            let kinds: Vec<&str> = added.iter().map(|e| e.kind.as_str()).collect();
            assert_eq!(kinds, ["owner_word", "permission_answered"]);
            let word = added[0].data.clone().ok_or("no owner word")?;
            assert_eq!(word["text"], said);
            assert_eq!(
                word["subject"],
                json!({"project": "p", "target": format!("session/{number}")})
            );
            assert_eq!(word["at_ms"], at);
            assert_eq!(
                (&word["kind"], &word["verdict"], &word["reason"]),
                (&json!(kind), &verdict, &reason)
            );
        }
        // An executor's question goes to the center, so no owner word comes of it.
        let before = core.events_after(0).len();
        assert!(answer(&mut core, &mut host, "session/4", &text, 9).is_err());
        assert_eq!(core.events_after(0).len(), before);
        let record = Registry::from_events(core.events_after(0))
            .get("4")
            .map(|e| e.record.clone());
        let record = record.ok_or("no session 4")?;
        let said = OwnerReply::Text("Blue".into());
        let word = session_word(core.events_after(0), &record, "p", &said, 9);
        assert_eq!(word.map_err(|e| format!("{e:?}"))?, None);
        Ok(())
    }

    #[test]
    fn a_question_of_a_later_turn_is_answered_after_an_earlier_turn_finished() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-turns-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        let own = json!({"role": "center"});
        put(&mut core, Some("1"), "session_created", own.clone())?;
        put(&mut core, Some("1"), "session_init", own.clone())?;
        put(&mut core, Some("1"), "session_result", json!({"is_error": false}))?;
        put(&mut core, Some("1"), "session_init", own)?;
        put(&mut core, Some("1"), "owner_request", json!({"class": "question"}))?;
        put(
            &mut core,
            Some("1"),
            "permission_request",
            json!({"tool": QUESTION_TOOL}),
        )?;
        let answers = [("Which?".to_string(), vec!["Any".to_string()])].into();
        let reply = Reply::Answers { answers };
        answer(&mut core, &mut host, "session/1", &reply, 3).map_err(|e| format!("{e:?}"))?;
        assert_eq!(host.got.len(), 1);
        Ok(())
    }

    #[test]
    fn the_word_is_about_the_oldest_open_request() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-oldest-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        let ask = |tool: &str| ("permission_request", json!({"tool": tool}));
        let security = || ("owner_request", json!({"tool": "Bash", "class": "security"}));
        let question = || ("executor_question", json!({}));
        let ruled = ("permission_answered", json!({}));
        let start = [("session_created", json!({})), ("session_init", json!({}))];
        let held = [
            ask("Read"),
            ruled,
            security(),
            ask("Bash"),
            question(),
            ask(QUESTION_TOOL),
        ];
        for (kind, data) in start.clone().into_iter().chain(held) {
            put(&mut core, Some("1"), kind, data)?;
        }
        let asked_first = [question(), ask(QUESTION_TOOL), security(), ask("Bash")];
        for (kind, data) in start.into_iter().chain(asked_first) {
            put(&mut core, Some("2"), kind, data)?;
        }
        // The reply would reach the question, which is the center's.
        let before = core.events_after(0).len();
        assert!(answer(&mut core, &mut host, "session/2", &Reply::Allow, 4).is_err());
        assert_eq!(core.events_after(0).len(), before);
        answer(&mut core, &mut host, "session/1", &Reply::Allow, 5).map_err(|e| format!("{e:?}"))?;
        let words = kapel_wire::word::words_from_events(core.events_after(0));
        let word = words.last().ok_or("no owner word")?;
        assert_eq!(
            (word.kind, word.text.as_str()),
            (WordKind::PermissionAnswer, "Bash: allow")
        );
        assert_eq!(oldest_open(core.events_after(0), "1"), Some(QUESTION_TOOL));
        // The host's record of the same reply closes nothing more; the next one closes the question.
        put(&mut core, Some("1"), "permission_answered", json!({}))?;
        assert_eq!(oldest_open(core.events_after(0), "1"), Some(QUESTION_TOOL));
        put(&mut core, Some("1"), "permission_answered", json!({}))?;
        assert_eq!(oldest_open(core.events_after(0), "1"), None);
        put(&mut core, Some("2"), "session_result", json!({"is_error": false}))?;
        assert_eq!(oldest_open(core.events_after(0), "2"), None);
        Ok(())
    }

    #[test]
    fn version_release_is_answered_once() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-inbox-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let item =
            InboxItem::new("i1", "p", InboxKind::VersionRelease, "Release?", "v1").map_err(|e| format!("{e:?}"))?;
        kapel_wire::inbox::record_item(&mut core, &item)?;
        let mut host = Host::default();
        let blank = Reply::Yes { text: " ".into() };
        let refusal = answer(&mut core, &mut host, "inbox/i1", &blank, 8);
        assert!(matches!(&refusal, Err(Refusal::Refused(why)) if why == "the word has no text"));
        let yes = Reply::Yes { text: "go".into() };
        answer(&mut core, &mut host, "inbox/i1", &yes, 9).map_err(|e| format!("{e:?}"))?;
        let kinds: Vec<&str> = core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds[1..], ["inbox_item_added", "owner_word", "inbox_item_answered"]);
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        assert!(answer(&mut core, &mut host, "inbox/i1", &yes, 10).is_err());
        assert_eq!(core.events_after(0).len(), 4);
        Ok(())
    }

    #[test]
    fn plan_item_change_is_answered_by_choice_as_yes_or_no() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-plan-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        for (index, id, verdict) in [(0, "i1", "yes"), (1, "i2", "no")] {
            let item = InboxItem::plan_item(id, "p", "Withdraw?", "P-7", PlanChange::Withdraw);
            kapel_wire::inbox::record_item(&mut core, &item.map_err(|e| format!("{e:?}"))?)?;
            let listed = crate::notices::notifications(core.events_after(0), 0);
            assert_eq!(listed[0].id, format!("inbox/{id}"));
            assert_eq!(listed[0].kind, kapel_link::NotificationKind::Question);
            assert_eq!(listed[0].options, ["Yes", "No"]);
            let other = Reply::Text { text: "maybe".into() };
            assert!(answer(&mut core, &mut host, &listed[0].id, &other, 4).is_err());
            let text = listed[0].options[index as usize].clone();
            let choice = Reply::Choice { index, text };
            answer(&mut core, &mut host, &listed[0].id, &choice, 5).map_err(|e| format!("{e:?}"))?;
            let mut events = core.events_after(0).iter().map(|r| r.event());
            let word = events.rfind(|e| e.kind == "owner_word").and_then(|e| e.data.clone());
            let word = word.ok_or("no owner word")?;
            assert_eq!(word["kind"], "plan_item");
            assert_eq!(word["verdict"], verdict);
            assert_eq!(word["plan_change"], "withdraw");
            assert_eq!(word["subject"]["target"], "P-7");
            assert_eq!(word["reason"], if index == 0 { Value::Null } else { json!("No") });
            assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        }
        let bare = json!({"id": "i3", "kind": "plan_item_change", "title": "t", "subject": "P-8"});
        put(&mut core, None, "inbox_item_added", bare)?;
        let yes = Reply::Yes { text: "go".into() };
        assert!(answer(&mut core, &mut host, "inbox/i3", &yes, 6).is_err());
        Ok(())
    }

    #[test]
    fn waiting_template_step_records_the_owners_yes_or_no() -> R {
        use kapel_project::retelling::{Retelling, confirmed};
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-step-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        for (number, index, yes) in [(1, 0, true), (2, 1, false)] {
            let told = Retelling {
                number,
                text: "a list".into(),
                open: Vec::new(),
            };
            let id = format!("step/{number}");
            let options = vec!["Yes".to_string(), "No".to_string()];
            let item = InboxItem::question(&id, "p", "View?", &told.target(), options.clone(), 0, None);
            kapel_wire::inbox::record_item(&mut core, &item.map_err(|e| format!("{e:?}"))?)?;
            let listed = crate::notices::notifications(core.events_after(0), 0);
            assert_eq!(listed[0].options, options);
            let other = Reply::Text { text: "maybe".into() };
            assert!(answer(&mut core, &mut host, &listed[0].id, &other, 4).is_err());
            let text = options[index as usize].clone();
            let choice = Reply::Choice { index, text };
            answer(&mut core, &mut host, &listed[0].id, &choice, 5).map_err(|e| format!("{e:?}"))?;
            let words = kapel_wire::word::words_from_events(core.events_after(0));
            let word = words.last().ok_or("no owner word")?;
            assert_eq!((word.kind, &word.subject.target), (WordKind::View, &told.target()));
            assert_eq!(word.verdict, Some(if yes { Verdict::Yes } else { Verdict::No }));
            assert_eq!(confirmed("p", &told, &words), yes);
            assert!(crate::notices::notifications(core.events_after(0), 0).is_empty());
        }
        Ok(())
    }

    #[test]
    fn a_stack_question_records_the_chosen_option_or_a_no() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-stack-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        let options = ["Rust", "Go", "Pick it yourself"].map(String::from).to_vec();
        for id in ["step/1", "step/2"] {
            let mut item =
                InboxItem::new(id, "p", InboxKind::StackChoice, "Stack?", "stack").map_err(|e| format!("{e:?}"))?;
            item.options = options.clone();
            kapel_wire::inbox::record_item(&mut core, &item)?;
        }
        let choice = |index| Reply::Choice {
            index,
            text: "any".into(),
        };
        let before = core.events_after(0).len();
        assert!(answer(&mut core, &mut host, "inbox/step/1", &choice(3), 4).is_err());
        assert_eq!(core.events_after(0).len(), before);
        let no = Reply::No {
            reason: "neither".into(),
        };
        for (id, reply, said, verdict) in [
            ("inbox/step/1", choice(1), "Go", None),
            ("inbox/step/2", no, "neither", Some(Verdict::No)),
        ] {
            answer(&mut core, &mut host, id, &reply, 5).map_err(|e| format!("{e:?}"))?;
            let words = kapel_wire::word::words_from_events(core.events_after(0));
            let word = words.last().ok_or("no owner word")?;
            assert_eq!((word.kind, word.subject.target.as_str()), (WordKind::Stack, "stack"));
            assert_eq!((word.text.as_str(), word.verdict), (said, verdict));
        }
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }

    #[test]
    fn a_retold_view_is_answered_as_the_owners_yes_or_no() -> R {
        use kapel_wire::viewchange::{record_request, record_retelling, view_record};
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-view-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        for (index, text, verdict, reason) in [(1, "No", Verdict::No, Some("No")), (0, "Yes", Verdict::Yes, None)] {
            let id = record_request(&mut core, "p", "a new view").map_err(|e| format!("{e:?}"))?;
            record_retelling(&mut core, "p", &id, "retold", &[46]).map_err(|e| format!("{e:?}"))?;
            let choice = Reply::Choice {
                index,
                text: text.into(),
            };
            let asked = format!("inbox/{id}-confirm");
            answer(&mut core, &mut host, &asked, &choice, 5).map_err(|e| format!("{e:?}"))?;
            let words = kapel_wire::word::words_from_events(core.events_after(0));
            let word = words.last().ok_or("no owner word")?;
            let record = view_record(core.events_after(0), "p", &id).ok_or("no record")?;
            assert_eq!((word.kind, &word.subject.target), (WordKind::View, &record.target()));
            assert_eq!((word.verdict, word.reason.as_deref()), (Some(verdict), reason));
        }
        Ok(())
    }

    #[test]
    fn a_yes_on_a_retelling_works_on_the_journals_plan_without_a_live_one() -> R {
        use crate::live::NoLive;
        use kapel_journal::State;
        use kapel_model::UnitStatus;
        use kapel_plan::{MoveProof, parse_plan};
        use kapel_wire::planjournal::record_plan_file;
        use kapel_wire::status::record_move_in;
        use kapel_wire::viewchange::{record_request, record_retelling};
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-view-journal-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let text = "wave=1\nitem=[{id='A',title='t',wave=1,parent=['R-046']}]\n\
                    unit=[{id='U-1',item='A',title='t',files=[],size=1,what='w'}]\n";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        record_plan_file(&mut core, "p", &plan)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let id = record_request(&mut core, "p", "new").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "p", &id, "retold", &[46]).map_err(|e| format!("{e:?}"))?;
        let yes = Reply::Yes { text: "Yes".into() };
        let asked = format!("inbox/{id}-confirm");
        answer(&mut core, &mut NoLive, &asked, &yes, 5).map_err(|e| format!("{e:?}"))?;
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::WaitsAnswer));
        Ok(())
    }

    #[test]
    fn a_yes_on_a_retelling_without_any_plan_is_refused_and_records_nothing() -> R {
        use crate::live::NoLive;
        use kapel_wire::viewchange::{record_request, record_retelling};
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-view-noplan-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let id = record_request(&mut core, "p", "new").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "p", &id, "retold", &[46]).map_err(|e| format!("{e:?}"))?;
        let before = core.events_after(0).len();
        let yes = Reply::Yes { text: "Yes".into() };
        let asked = format!("{id}-confirm");
        let refusal = answer(&mut core, &mut NoLive, &format!("inbox/{asked}"), &yes, 5);
        let Err(Refusal::Unavailable(why)) = refusal else {
            return Err("a yes without a plan must be refused".into());
        };
        assert_eq!(why, "no plan for this project");
        assert_eq!(core.events_after(0).len(), before);
        let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        assert!(waiting.iter().any(|w| w.id == asked));
        Ok(())
    }

    #[test]
    fn a_waiting_system_change_is_carried_out_by_the_owners_yes_or_no() -> R {
        use kapel_wire::systemauthored::apply_authored;
        use kapel_wire::systemword::systems_from_journal;
        let file = |enabled: bool| {
            json!({
                "name": "web", "logic": "build in steps", "plan_template": "template",
                "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
                "package": {"version": 3, "docs": [], "elements": [{"id": "secrets", "kind": "guard",
                    "class": "security", "topic": "secrets", "enabled": enabled, "text": "no secrets"}]},
            })
            .to_string()
        };
        let yes = Reply::Choice {
            index: 0,
            text: "Yes".into(),
        };
        let no = Reply::No {
            reason: "keep it".into(),
        };
        for (name, reply, enabled) in [("yes", yes, false), ("no", no, true)] {
            let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-system-{name}-{}", std::process::id())));
            std::fs::create_dir_all(&dir.0)?;
            let mut core = Core::open(&dir.0.join("j.jsonl"))?;
            let mut host = Host::default();
            apply_authored(&mut core, "system-1", None, &file(true)).map_err(|e| e.reason)?;
            systemwaits::wait_for_word(&mut core, "system-2", "web", &file(false), "secrets goes off")?;
            let asked = format!("inbox/{}system-2", systemwaits::ITEM_PREFIX);
            let before = core.events_after(0).len();
            let other = Reply::Text { text: "maybe".into() };
            assert!(answer(&mut core, &mut host, &asked, &other, 4).is_err());
            assert_eq!(core.events_after(0).len(), before);
            answer(&mut core, &mut host, &asked, &reply, 5).map_err(|e| format!("{e:?}"))?;
            let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
            let system = store.get("web").ok_or("no web")?.system();
            assert_eq!(system.package.elements[0].enabled, enabled);
            assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        }
        Ok(())
    }

    #[test]
    fn a_yes_on_a_stale_system_change_is_recorded_and_says_why_nothing_changed() -> R {
        use kapel_wire::systemauthored::apply_authored;
        use kapel_wire::systemword::systems_from_journal;
        let file = |logic: &str, enabled: bool| {
            json!({
                "name": "web", "logic": logic, "plan_template": "template",
                "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
                "package": {"version": 3, "docs": [], "elements": [{"id": "secrets", "kind": "guard",
                    "class": "security", "topic": "secrets", "enabled": enabled, "text": "no secrets"}]},
            })
            .to_string()
        };
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-system-stale-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        apply_authored(&mut core, "system-1", None, &file("build in steps", true)).map_err(|e| e.reason)?;
        let waiting = file("build in steps", false);
        systemwaits::wait_for_word(&mut core, "system-2", "web", &waiting, "secrets goes off")?;
        let between = file("build in small steps", true);
        apply_authored(&mut core, "system-3", Some("web"), &between).map_err(|e| e.reason)?;
        let before = core.events_after(0).len();
        let asked = format!("inbox/{}system-2", systemwaits::ITEM_PREFIX);
        let yes = Reply::Yes { text: "go".into() };
        let Err(Refusal::Refused(why)) = answer(&mut core, &mut host, &asked, &yes, 5) else {
            return Err("a stale change must be refused".into());
        };
        assert_eq!(
            why,
            "the answer is recorded; the text is stale: system web changed while it waited"
        );
        let added: Vec<_> = core.events_after(0)[before..].iter().map(Recorded::event).collect();
        let kinds: Vec<&str> = added.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["owner_word", "inbox_item_answered", "system_session_failed"]);
        let words = kapel_wire::word::words_from_events(core.events_after(0));
        let word = words.last().ok_or("no owner word")?;
        assert_eq!(
            (word.subject.target.as_str(), word.verdict),
            ("web", Some(Verdict::Yes))
        );
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let system = store.get("web").ok_or("no web")?.system();
        assert_eq!(system.logic, "build in small steps");
        assert!(system.package.elements[0].enabled);
        Ok(())
    }

    #[test]
    fn version_hook_gets_yes_and_no_but_not_other_kinds_and_keeps_the_answer() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-hook-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let new = |id, kind| InboxItem::new(id, "p", kind, "t", "v1").map_err(|e| format!("{e:?}"));
        for (id, kind) in [("i1", InboxKind::VersionRelease), ("i2", InboxKind::VersionRelease)] {
            kapel_wire::inbox::record_item(&mut core, &new(id, kind)?)?;
        }
        kapel_wire::inbox::record_item(&mut core, &new("i3", InboxKind::SecurityPermission)?)?;
        kapel_wire::inbox::record_item(&mut core, &new("i4", InboxKind::VersionRelease)?)?;
        let mut host = Host::default();
        let yes = Reply::Yes { text: "go".into() };
        let no = Reply::No { reason: "wait".into() };
        answer(&mut core, &mut host, "inbox/i1", &yes, 1).map_err(|e| format!("{e:?}"))?;
        answer(&mut core, &mut host, "inbox/i2", &no, 2).map_err(|e| format!("{e:?}"))?;
        answer(&mut core, &mut host, "inbox/i3", &yes, 3).map_err(|e| format!("{e:?}"))?;
        assert_eq!(host.versions.len(), 2);
        assert!(host.versions.iter().all(|v| *v == ("p".to_string(), "v1".to_string())));
        host.fail = true;
        let Err(Refusal::Refused(text)) = answer(&mut core, &mut host, "inbox/i4", &yes, 4) else {
            return Err("the failing hook must refuse".into());
        };
        assert!(text.contains("recorded") && text.ends_with("no channel"));
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }

    #[test]
    fn a_missing_tool_is_answered_by_install_or_by_switching_the_check_off() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-tool-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut host = Host::default();
        let elements = ["static_analysis", "safety_nets", "dependency_audit", "mutants"].map(|name| {
            let (values, default) = if name == "mutants" {
                ("'none', 'all'", "all")
            } else {
                ("'off', 'on'", "on")
            };
            let text = format!(
                "name = '{name}'\ngroup = 'g'\ndomain = {{ values = [{values}] }}\n\
                 default = '{default}'\nreason = 'r'\nnorm = 'n'\nclause = '1'"
            );
            json!({"id": name, "kind": "setting", "class": "quality", "topic": "other", "enabled": true, "text": text})
        });
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let package = json!({"version": 1, "elements": elements, "docs": []});
        let system = json!({"name": "web", "logic": "l", "plan_template": "t", "steps": [], "rules": [],
            "utilities": [], "hooks": [], "watchers": [], "counters": [], "package": package});
        kapel_wire::systemauthored::apply_authored(&mut core, "system-1", None, &system.to_string())
            .map_err(|e| e.reason)?;
        let registered = json!({"card": card, "package": package});
        put(&mut core, None, "project_registered", registered)?;
        let switched = json!({"seq": 0, "kind": "project_system_switched", "project": "p",
            "who": {"role": "owner"}, "data": {"system": "web"}});
        core.record(serde_json::from_value(switched)?)?;
        let nothing = "nothing-to-analyse-dependencies";
        for tool in ["zip", "bandit", "eslint", "advisory-list", nothing, "cargo-mutants"] {
            let id = format!("tool/p/{tool}");
            let item = InboxItem::new(&id, "p", InboxKind::DeviceNeeded, "t", tool);
            kapel_wire::inbox::record_item(&mut core, &item.map_err(|e| format!("{e:?}"))?)?;
        }
        let mut listed = crate::notices::notifications(core.events_after(0), 0);
        listed.reverse();
        assert_eq!(listed[0].kind, kapel_link::NotificationKind::Question);
        assert_eq!(listed[0].options, ["I installed zip myself, check again"]);
        assert_eq!(
            listed[1].options,
            ["I installed bandit myself, check again", "Switch the check off"]
        );
        assert_eq!(listed[4].options, ["Switch the check off"]);
        assert_eq!(listed[5].options, ["Install the tool", "Switch the check off"]);
        let choice = |index, text: &str| Reply::Choice {
            index,
            text: text.into(),
        };
        let before = core.events_after(0).len();
        let unknown = choice(1, "no such check");
        assert!(answer(&mut core, &mut host, "inbox/tool/p/zip", &unknown, 1).is_err());
        assert_eq!(core.events_after(0).len(), before);
        let own = choice(0, "I installed zip myself, check again");
        answer(&mut core, &mut host, "inbox/tool/p/zip", &own, 1).map_err(|e| format!("{e:?}"))?;
        let words = kapel_wire::word::words_from_events(core.events_after(0));
        assert_eq!(
            words.last().ok_or("no owner word")?.text,
            "I installed zip myself, check again"
        );
        assert_eq!(host.tools, [("zip".to_string(), false)]);
        let before = core.events_after(0).len();
        assert!(answer(&mut core, &mut host, "inbox/tool/p/bandit", &choice(1, " "), 2).is_err());
        assert_eq!(core.events_after(0).len(), before);
        let off = choice(1, "no analyser here");
        answer(&mut core, &mut host, "inbox/tool/p/bandit", &off, 3).map_err(|e| format!("{e:?}"))?;
        answer(&mut core, &mut host, "inbox/tool/p/eslint", &off, 4).map_err(|e| format!("{e:?}"))?;
        let audit = choice(1, "no list here");
        answer(&mut core, &mut host, "inbox/tool/p/advisory-list", &audit, 4).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0).iter().map(Recorded::event);
        let changes: Vec<_> = events.filter(|e| e.kind == "declared_setting_changed").collect();
        assert_eq!(changes.len(), 2);
        let audited = changes[1].data.clone().ok_or("no change")?;
        assert_eq!(
            (&audited["name"], &audited["became"]),
            (&json!("dependency_audit"), &json!("off"))
        );
        let data = changes[0].data.clone().ok_or("no change")?;
        assert_eq!(
            (&data["name"], &data["became"], &data["why"]),
            (&json!("static_analysis"), &json!("off"), &json!("no analyser here"))
        );
        let id = format!("inbox/tool/p/{nothing}");
        assert!(answer(&mut core, &mut host, &id, &choice(0, " "), 4).is_err());
        // The audit is switched on again, so that this answer is seen to switch it off.
        crate::declared::set(&mut core, "p", "dependency_audit", "on", "back", 4).map_err(|e| format!("{e:?}"))?;
        answer(&mut core, &mut host, &id, &choice(0, "no packages here"), 4).map_err(|e| format!("{e:?}"))?;
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let change = events.rfind(|e| e.kind == "declared_setting_changed");
        let data = change.and_then(|e| e.data.clone()).ok_or("no change")?;
        assert_eq!(
            (&data["name"], &data["became"], &data["why"]),
            (&json!("dependency_audit"), &json!("off"), &json!("no packages here"))
        );
        let mutants = choice(1, "no mutation run here");
        answer(&mut core, &mut host, "inbox/tool/p/cargo-mutants", &mutants, 5).map_err(|e| format!("{e:?}"))?;
        assert_eq!(host.tools.len(), 1);
        let item = InboxItem::new(
            "tool/p/cargo-llvm-cov",
            "p",
            InboxKind::DeviceNeeded,
            "t",
            "cargo-llvm-cov",
        );
        kapel_wire::inbox::record_item(&mut core, &item.map_err(|e| format!("{e:?}"))?)?;
        let install = choice(0, "Install the tool");
        answer(&mut core, &mut host, "inbox/tool/p/cargo-llvm-cov", &install, 6).map_err(|e| format!("{e:?}"))?;
        assert_eq!(host.tools[1], ("cargo-llvm-cov".to_string(), true));
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let data = events
            .rfind(|e| e.kind == "declared_setting_changed")
            .and_then(|e| e.data.clone());
        let data = data.ok_or("no change")?;
        assert_eq!((&data["name"], &data["became"]), (&json!("mutants"), &json!("none")));
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        for tool in ["c8", "cargo-clippy", "pytest", "xz"] {
            let id = format!("tool/p/{tool}");
            let item = InboxItem::new(&id, "p", InboxKind::DeviceNeeded, "The install failed: no space", tool);
            kapel_wire::inbox::record_item(&mut core, &item.map_err(|e| format!("{e:?}"))?)?;
        }
        let again = ["Try the install again", "I installed it myself"];
        let mut listed = crate::notices::notifications(core.events_after(0), 0);
        listed.reverse();
        assert_eq!(listed[0].options, [again[0], again[1], "Switch the check off"]);
        assert_eq!(listed[3].options, again);
        answer(&mut core, &mut host, "inbox/tool/p/c8", &choice(0, again[0]), 8).map_err(|e| format!("{e:?}"))?;
        assert_eq!(host.tools[2], ("c8".to_string(), true));
        answer(&mut core, &mut host, "inbox/tool/p/xz", &choice(1, again[1]), 8).map_err(|e| format!("{e:?}"))?;
        assert_eq!(host.tools.len(), 3);
        let changes = |core: &Core| {
            core.events_after(0)
                .iter()
                .filter(|r| r.event().kind == "declared_setting_changed")
                .count()
        };
        let before = changes(&core);
        let by_hand = choice(1, again[1]);
        answer(&mut core, &mut host, "inbox/tool/p/cargo-clippy", &by_hand, 8).map_err(|e| format!("{e:?}"))?;
        assert_eq!((host.tools.len(), changes(&core)), (3, before));
        crate::declared::set(&mut core, "p", "mutants", "all", "back", 8).map_err(|e| format!("{e:?}"))?;
        let before = changes(&core);
        assert!(answer(&mut core, &mut host, "inbox/tool/p/pytest", &choice(2, " "), 9).is_err());
        assert_eq!(changes(&core), before);
        answer(&mut core, &mut host, "inbox/tool/p/pytest", &choice(2, "no tests"), 9).map_err(|e| format!("{e:?}"))?;
        assert_eq!(changes(&core), before + 1);
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        for id in ["hot-spots-p-1", "hot-spots-p-2"] {
            let item = InboxItem::new(id, "p", InboxKind::CenterQuestion, "t", "p");
            let mut item = item.map_err(|e| format!("{e:?}"))?;
            item.options = vec!["read the history again".into(), "build without safety nets".into()];
            kapel_wire::inbox::record_item(&mut core, &item)?;
        }
        let before = core.events_after(0).len();
        let again = choice(0, "read the history again");
        answer(&mut core, &mut host, "inbox/hot-spots-p-1", &again, 5).map_err(|e| format!("{e:?}"))?;
        assert_eq!(core.events_after(0).len(), before + 2);
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let answered = events.rfind(|e| e.kind == "inbox_item_answered");
        let data = answered.and_then(|e| e.data.clone()).ok_or("no answer")?;
        assert_eq!(data["choice"], json!(0));
        assert!(answer(&mut core, &mut host, "inbox/hot-spots-p-2", &choice(1, " "), 6).is_err());
        assert_eq!(core.events_after(0).len(), before + 2);
        let without = choice(1, "no history to read");
        answer(&mut core, &mut host, "inbox/hot-spots-p-2", &without, 7).map_err(|e| format!("{e:?}"))?;
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let change = events.rfind(|e| e.kind == "declared_setting_changed");
        let data = change.and_then(|e| e.data.clone()).ok_or("no change")?;
        assert_eq!(
            (&data["name"], &data["became"], &data["why"]),
            (&json!("safety_nets"), &json!("off"), &json!("no history to read"))
        );
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }

    #[test]
    fn every_inbox_kind_is_listed_and_answered() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-kinds-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut projects = Vec::new();
        for (n, kind) in InboxKind::all().into_iter().enumerate() {
            let (id, project) = (format!("i{n}"), ["p1", "p2"][n % 2]);
            let item = match kind {
                InboxKind::ViewQuestion => {
                    let options = vec!["a".into(), "b".into()];
                    InboxItem::question(&id, project, "t", "U-1", options, 0, None)
                }
                InboxKind::PlanItemChange => InboxItem::plan_item(&id, project, "t", "P-1", PlanChange::Defer),
                _ => InboxItem::new(&id, project, kind, "t", "s"),
            };
            kapel_wire::inbox::record_item(&mut core, &item.map_err(|e| format!("{e:?}"))?)?;
            projects.push(project);
        }
        let mut listed = crate::notices::notifications(core.events_after(0), 0);
        listed.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(listed.iter().map(|n| n.project.as_str()).collect::<Vec<_>>(), projects);
        assert_eq!(listed.len(), 10);
        let mut host = Host::default();
        for (n, item) in listed.iter().enumerate() {
            let reply = match item.options.first() {
                Some(text) => Reply::Choice {
                    index: 0,
                    text: text.clone(),
                },
                None => {
                    use kapel_link::NotificationKind::{Security, VersionRelease};
                    assert!(matches!(item.kind, VersionRelease | Security));
                    // An item that needs a verdict is not closed by a choice.
                    let seen = Reply::Choice {
                        index: 0,
                        text: "Seen".into(),
                    };
                    assert!(answer(&mut core, &mut host, &item.id, &seen, 1).is_err());
                    Reply::Yes { text: "go".into() }
                }
            };
            if item.options == ["Seen"] {
                use kapel_link::NotificationKind::{Question, Usage};
                let usage = InboxKind::all()[n] == InboxKind::UsageThreshold;
                assert_eq!(item.kind, if usage { Usage } else { Question });
                let other = Reply::Choice {
                    index: 1,
                    text: "Seen".into(),
                };
                assert!(answer(&mut core, &mut host, &item.id, &other, 2).is_err());
            }
            answer(&mut core, &mut host, &item.id, &reply, 3).map_err(|e| format!("{e:?}"))?;
            if item.options == ["Seen"] {
                let mut events = core.events_after(0).iter().map(|r| r.event());
                let word = events.rfind(|e| e.kind == "owner_word").and_then(|e| e.data.clone());
                let word = word.ok_or("no owner word")?;
                assert_eq!((&word["text"], &word["verdict"]), (&json!("Seen"), &Value::Null));
            }
            assert_eq!(crate::notices::notifications(core.events_after(0), 0).len(), 9 - n);
        }
        Ok(())
    }
}
