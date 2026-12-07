//! Project overrides of declared settings, journaled with their level and folded back (R-144, R-106).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_env::change::Actor;
use kapel_env::declared::Value;
use kapel_env::declaredchange::{Accepted, Refusal, Setting, check_override};
use kapel_journal::Recorded;
use kapel_model::Role;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

const KIND: &str = "declared_setting_changed";

/// Why an override was not recorded.
#[derive(Debug, thiserror::Error)]
pub enum DeclaredLogError {
    #[error("override refused: {0:?}")]
    Refused(Refusal),
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error(transparent)]
    History(#[from] ReplayError),
}

fn json_of(value: &Value) -> Json {
    match value {
        Value::Number(number) => json!(number),
        Value::Text(text) => json!(text),
        Value::Words(words) => json!(words),
    }
}

/// Checks an override against the settings as they stand in the project and journals it if accepted;
/// a refused one records nothing. The recorded `was` is the value of the previous override of the
/// name, which differs from the value in force when that override is stale; else the value in force.
pub fn override_setting(
    core: &mut Core,
    project: &str,
    settings: &[Setting],
    name: &str,
    value: Value,
    actor: &Actor,
    reason: &str,
) -> Result<(), DeclaredLogError> {
    override_setting_in(core, project, settings, name, value, actor, reason, None)
}

/// `override_setting` for a change made in a session, which the event then names.
#[allow(clippy::too_many_arguments, reason = "the facts of one override and its session")]
pub(crate) fn override_setting_in(
    core: &mut Core,
    project: &str,
    settings: &[Setting],
    name: &str,
    value: Value,
    actor: &Actor,
    reason: &str,
    session: Option<&str>,
) -> Result<(), DeclaredLogError> {
    let mut accepted = check_override(settings, name, value, actor, reason).map_err(DeclaredLogError::Refused)?;
    let mut overrides = replay_overrides(core.events_after(0), project)?;
    if let Some(previous) = overrides.values.remove(&accepted.name) {
        accepted.was = previous;
    }
    let (role, who, word) = match &accepted.who {
        Actor::Center => (Role::Center, "center", None),
        Actor::OwnerWord(word) => (Role::Owner, "owner", Some(word.reference())),
    };
    let mut data = json!({"level": "project", "name": accepted.name, "who": who, "why": accepted.why});
    data["was"] = json_of(&accepted.was);
    data["became"] = json_of(&accepted.became);
    if let Some(word) = word {
        data["owner_word"] = json!(word);
    }
    let mut event = draft_in(project, KIND, role, None, data);
    event.who.session = session.map(str::to_string);
    core.record(event)?;
    Ok(())
}

/// One override read back from the journal, with the time the journal gave it.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub at_ms: u64,
    pub accepted: Accepted,
}

/// The overrides of one project: the value in force by name and every change in journal order.
#[derive(Debug, Default, PartialEq)]
pub struct Overrides {
    pub values: BTreeMap<String, Value>,
    pub history: Vec<Change>,
}

/// Why the overrides were not rebuilt from the journal; `seq` is the event at fault.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReplayError {
    /// The data of the event is missing or bad.
    #[error("override event {seq} has missing or bad data")]
    Unreadable { seq: u64 },
    /// The record does not start from the value the previous record of the setting left.
    #[error("override event {seq} of {name} does not start from the value in force")]
    WasMismatch { seq: u64, name: String },
}

/// The data of an override event as `override_setting` writes it.
#[derive(Deserialize)]
struct Stored {
    level: String,
    name: String,
    was: Value,
    became: Value,
    who: String,
    why: String,
    owner_word: Option<String>,
}

fn read_change(record: &Recorded) -> Option<Change> {
    let event = record.event();
    let stored = Stored::deserialize(event.data.as_ref()?).ok()?;
    let who = match (stored.who.as_str(), stored.owner_word, event.who.role) {
        ("center", None, Role::Center) => Actor::Center,
        ("owner", Some(word), Role::Owner) => Actor::owner_word(&word)?,
        _ => return None,
    };
    let accepted = Accepted {
        name: stored.name,
        was: stored.was,
        became: stored.became,
        who,
        why: stored.why,
    };
    (stored.level == "project").then_some(Change {
        at_ms: record.at_ms(),
        accepted,
    })
}

/// Folds the override events of the project in journal order; the first faulty record is the error.
pub fn replay_overrides(events: &[Recorded], project: &str) -> Result<Overrides, ReplayError> {
    let mut overrides = Overrides::default();
    for record in events {
        let event = record.event();
        if event.kind != KIND || event.project != project {
            continue;
        }
        let seq = event.seq;
        let change = read_change(record).ok_or(ReplayError::Unreadable { seq })?;
        let Accepted { name, was, became, .. } = &change.accepted;
        if overrides.values.get(name).is_some_and(|current| current != was) {
            return Err(ReplayError::WasMismatch {
                seq,
                name: name.clone(),
            });
        }
        overrides.values.insert(name.clone(), became.clone());
        overrides.history.push(change);
    }
    Ok(overrides)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::class::Class;
    use kapel_env::declared::parse_declaration;
    use kapel_journal::Recorded;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn text(t: &str) -> Value {
        Value::Text(t.into())
    }

    fn settings(current: &str, class: Class) -> Result<Vec<Setting>, Box<dyn std::error::Error>> {
        let toml = "name = 'tls'\ngroup = 'net'\ndomain = { values = ['off', 'on'] }\ndefault = 'on'\nreason = 'safe'";
        let declaration = parse_declaration(toml).map_err(|e| format!("{e:?}"))?;
        let current = text(current);
        Ok(vec![Setting {
            declaration,
            class,
            current,
        }])
    }

    #[test]
    fn accepted_overrides_are_recorded_with_their_data() -> R {
        let dir = TestDir::new("declaredlog", "accepted")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let (on, off) = (settings("on", Class::Quality)?, settings("off", Class::Security)?);
        let owner = Actor::owner_word("J-7").ok_or("blank")?;
        override_setting(&mut core, "p", &on, "tls", text("off"), &Actor::Center, "slow")?;
        override_setting(&mut core, "p", &off, "tls", text("on"), &owner, "")?;
        let all = core.events_after(0).iter().map(Recorded::event);
        let events: Vec<_> = all.filter(|e| e.kind == KIND).collect();
        let got: Vec<_> = events
            .iter()
            .map(|e| (e.project.as_str(), e.who.role, e.data.clone()))
            .collect();
        let first = json!({"level": "project", "name": "tls", "was": "on", "became": "off",
            "who": "center", "why": "slow"});
        let second = json!({"level": "project", "name": "tls", "was": "off", "became": "on",
            "who": "owner", "why": "", "owner_word": "J-7"});
        assert_eq!(
            got,
            [("p", Role::Center, Some(first)), ("p", Role::Owner, Some(second))]
        );
        Ok(())
    }

    #[test]
    fn a_refused_override_records_nothing() -> R {
        let dir = TestDir::new("declaredlog", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let cases = [
            (Class::Quality, "", Refusal::ReasonRequired),
            (Class::Security, "slow", Refusal::OwnerWordRequired),
        ];
        let before = core.events_after(0).len();
        for (class, why, refusal) in cases {
            let all = settings("on", class)?;
            let done = override_setting(&mut core, "p", &all, "tls", text("off"), &Actor::Center, why);
            assert!(matches!(done, Err(DeclaredLogError::Refused(r)) if r == refusal));
        }
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    fn record(core: &mut Core, project: &str, role: Role, data: Json) -> Result<(), CoreError> {
        core.record(draft_in(project, KIND, role, None, data))?;
        Ok(())
    }

    fn data(name: &str, was: &str, became: &str) -> Json {
        json!({"level": "project", "name": name, "was": was, "became": became, "who": "center", "why": "slow"})
    }

    #[test]
    fn a_reopened_journal_gives_values_and_history_of_the_project() -> R {
        let dir = TestDir::new("declaredlog", "folded")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let (on, off) = (settings("on", Class::Quality)?, settings("off", Class::Quality)?);
        let owner = Actor::owner_word("J-7").ok_or("blank")?;
        override_setting(&mut core, "p", &on, "tls", text("off"), &Actor::Center, "slow")?;
        record(&mut core, "q", Role::Center, data("tls", "x", "y"))?;
        record(&mut core, "p", Role::Center, data("log", "a", "b"))?;
        override_setting(&mut core, "p", &off, "tls", text("on"), &owner, "")?;
        drop(core);
        let core = Core::open(&path)?;
        let events = core.events_after(0);
        let got = replay_overrides(events, "p")?;
        let values = [("log".to_string(), text("b")), ("tls".to_string(), text("on"))];
        assert_eq!(got.values, BTreeMap::from(values));
        let own = events
            .iter()
            .filter(|r| r.event().kind == KIND && r.event().project == "p");
        let times: Vec<_> = own.map(Recorded::at_ms).collect();
        assert_eq!(got.history.iter().map(|c| c.at_ms).collect::<Vec<_>>(), times);
        let names: Vec<_> = got.history.iter().map(|c| c.accepted.name.as_str()).collect();
        assert_eq!(names, ["tls", "log", "tls"]);
        let last = Accepted {
            name: "tls".into(),
            was: text("off"),
            became: text("on"),
            who: owner,
            why: String::new(),
        };
        assert_eq!(got.history.last().map(|c| &c.accepted), Some(&last));
        Ok(())
    }

    #[test]
    fn a_record_that_does_not_follow_the_previous_one_is_a_violation() -> R {
        let dir = TestDir::new("declaredlog", "mismatch")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record(&mut core, "p", Role::Center, data("tls", "on", "off"))?;
        record(&mut core, "p", Role::Center, data("tls", "on", "off"))?;
        let events = core.events_after(0);
        let seq = events.last().ok_or("empty")?.event().seq;
        let name = "tls".to_string();
        let expected = Err(ReplayError::WasMismatch { seq, name });
        assert_eq!(replay_overrides(events, "p"), expected);
        Ok(())
    }

    #[test]
    fn unreadable_data_is_an_error() -> R {
        let dir = TestDir::new("declaredlog", "unreadable")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let bad = [
            ("level", json!("system")),
            ("name", Json::Null),
            ("was", json!(true)),
            ("who", json!("program")),
            ("who", json!("owner")),
            ("owner_word", json!("J-7")),
        ];
        for (at, (key, value)) in bad.into_iter().enumerate() {
            let project = format!("p{at}");
            let mut broken = data("tls", "on", "off");
            broken[key] = value;
            record(&mut core, &project, Role::Center, broken)?;
            let events = core.events_after(0);
            let seq = events.last().ok_or("empty")?.event().seq;
            let expected = Err(ReplayError::Unreadable { seq });
            assert_eq!(replay_overrides(events, &project), expected, "{key}");
        }
        Ok(())
    }
}
