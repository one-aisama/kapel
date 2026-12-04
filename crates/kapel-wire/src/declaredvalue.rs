//! The declared settings of a project's current system with their effective values (R-144).

use crate::declaredfacts::project_facts;
use crate::declaredlog::{ReplayError, replay_overrides};
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_env::class::ElementKind;
use kapel_env::declared::{DeclarationError, parse_declaration};
use kapel_env::declaredchange::Setting;
use kapel_journal::Recorded;
use kapel_project::projectsystem::current_system;

/// A declared setting as it takes effect in a project.
#[derive(Debug, Clone, PartialEq)]
pub struct Effective {
    /// The declaration, the class of its element and the value in force.
    pub setting: Setting,
    /// True when the value in force is the system's default, not a project override.
    pub is_default: bool,
    /// True when the project's override no longer fits the declaration and is therefore ignored.
    pub stale: bool,
    /// Reason of the default for the facts of the project, overridden or not.
    pub default_reason: String,
}

/// Why the effective values cannot be told.
#[derive(Debug, thiserror::Error)]
pub enum DeclaredValueError {
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    Systems(JournalSystemsError),
    #[error("the current system of the project is not known: {0}")]
    Unknown(String),
    #[error(transparent)]
    Overrides(#[from] ReplayError),
    #[error("the declaration of the setting {id} cannot be read: {error:?}")]
    Declaration { id: String, error: DeclarationError },
}

/// The settings the enabled elements of the project's current system declare, in package order; none
/// without a system.
/// An override counts while it fits the declaration, else it is stale and the default for the
/// project's facts holds.
pub fn effective_settings(events: &[Recorded], project: &str) -> Result<Vec<Effective>, DeclaredValueError> {
    let Some(name) = current_system(project, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(DeclaredValueError::Systems)?;
    let Some(entry) = store.get(&name) else {
        return Err(DeclaredValueError::Unknown(name));
    };
    let overrides = replay_overrides(events, project)?;
    let facts = project_facts(events, project);
    let elements = entry.system().package.elements.iter();
    elements
        .filter(|element| element.kind == ElementKind::Setting && element.enabled)
        .map(|element| {
            let declaration = parse_declaration(&element.text).map_err(|error| DeclaredValueError::Declaration {
                id: element.id.clone(),
                error,
            })?;
            let (default, reason) = declaration.default_for(&facts);
            let recorded = overrides.values.get(&declaration.name);
            let own = recorded.filter(|value| declaration.domain.fits(value));
            let is_default = own.is_none();
            let stale = recorded.is_some() && is_default;
            let current = own.unwrap_or(default).clone();
            let default_reason = reason.to_string();
            let setting = Setting {
                declaration,
                class: element.class,
                current,
            };
            Ok(Effective {
                setting,
                is_default,
                stale,
                default_reason,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::declaredfacts::record_networked;
    use crate::declaredlog::{DeclaredLogError, override_setting};
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element};
    use kapel_env::declared::{Domain, Value};
    use kapel_env::declaredchange::Refusal;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use serde_json::json;

    fn setting(name: &str, class: Class) -> Element {
        let text = format!(
            "name = '{name}'\ngroup = 'net'\ndomain = {{ values = ['off', 'on'] }}\ndefault = 'off'\n\
             reason = 'local'\n[[fact_defaults]]\nfact = 'networked'\ndefault = 'on'\nreason = 'exposed'"
        );
        Element {
            id: name.into(),
            kind: ElementKind::Setting,
            class,
            text,
            ..package().elements.remove(0)
        }
    }

    fn rows(core: &Core) -> Result<Vec<String>, DeclaredValueError> {
        let all = effective_settings(core.events_after(0), "p")?;
        let row = |e: &Effective| {
            let s = &e.setting;
            let head = format!("{} {:?} {:?}", s.declaration.name, s.class, s.current);
            let mark = if e.stale { " stale" } else { "" };
            format!("{head} {} {}{mark}", e.is_default, e.default_reason)
        };
        Ok(all.iter().map(row).collect())
    }

    #[test]
    fn an_override_that_fits_wins_over_the_default_for_the_facts() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("declaredvalue", "values")?;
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
        web.package.elements.push(setting("tls", Class::Security));
        web.package.elements.push(setting("log", Class::Quality));
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        assert!(rows(&core)?.is_empty());
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        let first = [
            r#"tls Security Text("off") true local"#,
            r#"log Quality Text("off") true local"#,
        ];
        assert_eq!(rows(&core)?, first);
        record_networked(&mut core, "p", Role::Owner, true)?;
        let all = effective_settings(core.events_after(0), "p")?;
        let mut settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "log", off, &Actor::Center, "noisy")?;
        let tls = r#"tls Security Text("on") true exposed"#;
        assert_eq!(rows(&core)?, [tls, r#"log Quality Text("off") false exposed"#]);
        // An override recorded under a wider declaration no longer fits the present one.
        settings[1].declaration.domain = Domain::Words;
        settings[1].current = Value::Text("off".into());
        let words = Value::Words(vec!["all".into()]);
        override_setting(&mut core, "p", &settings, "log", words.clone(), &Actor::Center, "wide")?;
        assert_eq!(rows(&core)?, [tls, r#"log Quality Text("on") true exposed stale"#]);
        // A new override over the stale one: equality is checked against the value in force.
        let all = effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let on = Value::Text("on".into());
        let same = override_setting(&mut core, "p", &settings, "log", on, &Actor::Center, "same");
        assert!(matches!(same, Err(DeclaredLogError::Refused(Refusal::SameValue))));
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "log", off, &Actor::Center, "renew")?;
        assert_eq!(rows(&core)?, [tls, r#"log Quality Text("off") false exposed"#]);
        let history = replay_overrides(core.events_after(0), "p")?.history;
        assert_eq!(history.last().map(|c| &c.accepted.was), Some(&words));
        // A record from a value the previous one did not leave breaks the history.
        let broken = json!({"level": "project", "name": "log", "was": "on", "became": "off",
            "who": "center", "why": "again"});
        core.record(draft_in("p", "declared_setting_changed", Role::Center, None, broken))?;
        assert!(matches!(rows(&core), Err(DeclaredValueError::Overrides(_))));
        Ok(())
    }
}
