//! The leading lines of a center answer by which the center acts on the project (R-144, R-155).

use crate::centerapply::ApplyError;
use crate::centergap::object;
use crate::declaredlog::{DeclaredLogError, override_setting};
use crate::declaredvalue::effective_settings;
use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_env::declared::Value;
use kapel_env::declaredchange::Refusal;
use serde::Deserialize;

/// A change of a setting of the project, with the center's reason.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingChange {
    pub name: String,
    pub value: Value,
    pub reason: String,
}

/// What the center does besides its decision.
#[derive(Debug, PartialEq)]
pub enum Act {
    Setting(SettingChange),
}

/// Reads the JSON object of a `SETTING:` line.
pub(crate) fn setting(body: &str) -> Result<Act, String> {
    object("SETTING", body).map(Act::Setting)
}

/// Applies the acts in order; a value already in force is skipped, so a repeated answer records nothing twice.
pub fn apply(core: &mut Core, project: &str, acts: &[Act]) -> Result<(), ApplyError> {
    for Act::Setting(change) in acts {
        let effective =
            effective_settings(core.events_after(0), project).map_err(|e| ApplyError::Failed(e.to_string()))?;
        let settings: Vec<_> = effective.into_iter().map(|e| e.setting).collect();
        let (name, value) = (&change.name, change.value.clone());
        match override_setting(core, project, &settings, name, value, &Actor::Center, &change.reason) {
            Ok(()) | Err(DeclaredLogError::Refused(Refusal::SameValue)) => {}
            Err(e @ DeclaredLogError::Refused(_)) => {
                return Err(ApplyError::Refused(format!("the setting `{name}`: {e}")));
            }
            Err(e) => return Err(ApplyError::Failed(e.to_string())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centeranswer::ANSWER_FORMAT;
    use crate::centergap::split_lines;
    use crate::declaredlog::replay_overrides;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn declared(name: &str, class: Class) -> Element {
        let text = format!(
            "name = '{name}'\ngroup = 'net'\ndomain = {{ values = ['off', 'on'] }}\ndefault = 'on'\nreason = 'safe'"
        );
        Element {
            id: name.into(),
            kind: ElementKind::Setting,
            class,
            text,
            ..package().elements.remove(0)
        }
    }

    fn project(name: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("centeracts", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let mut web = system();
        web.package.elements.push(declared("tls", Class::Security));
        web.package.elements.push(declared("mutants", Class::Quality));
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        Ok((dir, core))
    }

    fn example() -> R<Vec<Act>> {
        let line = ANSWER_FORMAT.lines().find(|l| l.starts_with("SETTING:"));
        Ok(split_lines(line.ok_or("no example")?)?.3)
    }

    #[test]
    fn a_quality_setting_is_changed_once_by_the_center_with_the_reason() -> R {
        let (_dir, mut core) = project("quality")?;
        let acts = example()?;
        apply(&mut core, "p", &acts).map_err(|e| format!("{e:?}"))?;
        apply(&mut core, "p", &acts).map_err(|e| format!("{e:?}"))?;
        let history = replay_overrides(core.events_after(0), "p")?.history;
        let got: Vec<_> = history.iter().map(|c| &c.accepted).collect();
        let [change] = got.as_slice() else {
            return Err(format!("one change expected: {got:?}").into());
        };
        assert_eq!((change.name.as_str(), &change.who), ("mutants", &Actor::Center));
        assert_eq!(change.became, Value::Text("off".into()));
        assert_eq!(change.why, "the runs are too slow on this device");
        Ok(())
    }

    #[test]
    fn a_security_setting_and_a_blank_reason_are_refused_and_record_nothing() -> R {
        let (_dir, mut core) = project("refused")?;
        let before = core.events_after(0).len();
        let cases = [("tls", "slow", "OwnerWordRequired"), ("mutants", " ", "ReasonRequired")];
        for (name, reason, why) in cases {
            let line = format!("SETTING: {{\"name\":\"{name}\",\"value\":\"off\",\"reason\":\"{reason}\"}}");
            let got = apply(&mut core, "p", &split_lines(&line)?.3);
            assert!(
                matches!(&got, Err(ApplyError::Refused(r)) if r.contains(why)),
                "{got:?}"
            );
        }
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
