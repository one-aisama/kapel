//! Project overrides of declared settings, journaled with their level (R-144, R-106).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_env::change::Actor;
use kapel_env::declared::Value;
use kapel_env::declaredchange::{Refusal, Setting, check_override};
use kapel_model::Role;
use serde_json::{Value as Json, json};

const KIND: &str = "declared_setting_changed";

/// Why an override was not recorded.
#[derive(Debug, thiserror::Error)]
pub enum DeclaredLogError {
    #[error("override refused: {0:?}")]
    Refused(Refusal),
    #[error(transparent)]
    Core(#[from] CoreError),
}

fn json_of(value: &Value) -> Json {
    match value {
        Value::Number(number) => json!(number),
        Value::Text(text) => json!(text),
        Value::Words(words) => json!(words),
    }
}

/// Checks an override against the settings as they stand in the project and journals it if accepted;
/// a refused one records nothing.
pub fn override_setting(
    core: &mut Core,
    project: &str,
    settings: &[Setting],
    name: &str,
    value: Value,
    actor: &Actor,
    reason: &str,
) -> Result<(), DeclaredLogError> {
    let accepted = check_override(settings, name, value, actor, reason).map_err(DeclaredLogError::Refused)?;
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
    core.record(draft_in(project, KIND, role, None, data))?;
    Ok(())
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
}
