//! The wording lists of the project's system chosen by the requirements language and the stack (R-146).

use crate::declaredvalue::{DeclaredValueError, effective_settings};
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_env::class::ElementKind;
use kapel_env::datadecl::{DataError, data_kind, parse_wording};
use kapel_env::declared::Value;
use kapel_journal::Recorded;
use kapel_project::projectsystem::current_system;

/// The words that are vague and the words that say how, which may not stand in "What".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lists {
    pub vague: Vec<String>,
    pub how: Vec<String>,
}

/// Why the lists cannot be told.
#[derive(Debug, thiserror::Error)]
pub enum ReqWordingError {
    #[error(transparent)]
    Settings(#[from] DeclaredValueError),
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    Systems(JournalSystemsError),
    #[error("the current system of the project is not known: {0}")]
    Unknown(String),
    #[error("the wording element {id} cannot be read: {error}")]
    Data { id: String, error: DataError },
}

/// The union of the lists of the project's system for the requirements language that fit no stack or
/// one of the stacks; none when the project has no system or no list matches.
pub fn lists(events: &[Recorded], project: &str, stacks: &[String]) -> Result<Option<Lists>, ReqWordingError> {
    let Some(name) = current_system(project, events) else {
        return Ok(None);
    };
    let settings = effective_settings(events, project)?;
    let language = settings
        .iter()
        .find(|e| e.setting.declaration.name == "req_wording_language");
    let Some(Value::Words(words)) = language.map(|e| &e.setting.current) else {
        return Ok(None);
    };
    let Some(language) = words.first().map(|w| w.to_lowercase()) else {
        return Ok(None);
    };
    let store = systems_from_journal(events).map_err(ReqWordingError::Systems)?;
    let entry = store.get(&name).ok_or(ReqWordingError::Unknown(name))?;
    let stacks: Vec<String> = stacks.iter().map(|s| s.to_lowercase()).collect();
    let mut found: Option<Lists> = None;
    for element in &entry.system().package.elements {
        let data_error = |error| ReqWordingError::Data {
            id: element.id.clone(),
            error,
        };
        if element.kind != ElementKind::Data || !element.enabled {
            continue;
        }
        if data_kind(&element.text).map_err(data_error)? != "wording" {
            continue;
        }
        let spec = parse_wording(&element.text).map_err(data_error)?;
        if spec.language != language || spec.stack.is_some_and(|s| !stacks.contains(&s)) {
            continue;
        }
        let lists = found.get_or_insert(Lists {
            vague: Vec::new(),
            how: Vec::new(),
        });
        for (all, more) in [(&mut lists.vague, spec.vague), (&mut lists.how, spec.how)] {
            for word in more {
                if !all.contains(&word) {
                    all.push(word);
                }
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::class::Element;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;

    fn element(id: &str, kind: ElementKind, text: &str) -> Element {
        let text = text.to_string();
        let id = id.to_string();
        Element {
            id,
            kind,
            text,
            ..package().elements.remove(0)
        }
    }

    fn wording(id: &str, language: &str, stack: &str, vague: &str) -> Element {
        let stack = if stack.is_empty() {
            String::new()
        } else {
            format!("stack = '{stack}'\n")
        };
        let text =
            format!("kind = 'wording'\nlanguage = '{language}'\n{stack}vague = ['{vague}']\nhow = ['{vague}-how']\n");
        element(id, ElementKind::Data, &text)
    }

    fn open(dir: &TestDir, with_system: bool) -> Result<Core, Box<dyn std::error::Error>> {
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        if with_system {
            let language = "name = 'req_wording_language'\ngroup = 'requirements'\ndomain = 'words'\n\
                            default = ['English']\nreason = 'one language'\n";
            let mut web = system();
            web.package.elements = vec![
                element("req_wording_language", ElementKind::Setting, language),
                wording("en", "english", "", "fast"),
                wording("en-rust", "english", "Rust", "borrow"),
                wording("ru", "russian", "", "bystro"),
                element("signs", ElementKind::Signs, "kind = 'other'"),
            ];
            let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
            let asked = Asked {
                project: "p",
                actor: &Actor::Center,
                author: &author,
            };
            create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
            switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        }
        Ok(core)
    }

    #[test]
    fn the_language_list_alone_then_a_stack_list_for_its_stack_and_no_second_language()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("reqwording", "lists")?;
        let core = open(&dir, true)?;
        let events = core.events_after(0);
        let words = |v: &str| vec![v.to_string()];
        let alone = lists(events, "p", &[])?;
        assert_eq!(
            alone,
            Some(Lists {
                vague: words("fast"),
                how: words("fast-how")
            })
        );
        let other = lists(events, "p", &words("go"))?;
        assert_eq!(other, alone);
        let rust = lists(events, "p", &words("rust"))?.ok_or("no lists")?;
        assert_eq!(rust.vague, ["fast", "borrow"]);
        assert_eq!(rust.how, ["fast-how", "borrow-how"]);
        Ok(())
    }

    #[test]
    fn no_system_gives_none() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("reqwording", "none")?;
        let core = open(&dir, false)?;
        assert_eq!(lists(core.events_after(0), "p", &[])?, None);
        Ok(())
    }
}
