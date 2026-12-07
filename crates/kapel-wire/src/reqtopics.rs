//! The topics of the project's system that the requirements text does not cover yet (R-148).

use crate::declaredvalue::{DeclaredValueError, effective_settings};
use crate::systemword::systems_from_journal;
use kapel_env::class::ElementKind;
use kapel_env::datadecl::{DataError, parse_topics};
use kapel_env::declared::Value;
use kapel_journal::Recorded;
use kapel_project::card::ProjectKind;
use kapel_project::projectsystem::current_system;
use kapel_project::registry::registry;
use kapel_reqs::topics::{Topic, gaps, missing, missing_without_gaps};

/// Why the topics cannot be told.
#[derive(Debug, thiserror::Error)]
pub enum ReqTopicsError {
    #[error(transparent)]
    Settings(#[from] DeclaredValueError),
    #[error("the topics declaration {id} cannot be read: {error}")]
    Declaration { id: String, error: DataError },
}

/// The topics element that follows the setting personal_data instead of req_characteristics (R-158).
const PERSONAL: &str = "data-topics-personal-data";

/// The topics of the enabled topics elements of the project's system that the requirements neither
/// name nor mark not relevant; none without a system. The personal data topics count while the setting
/// personal_data is on, the others while req_characteristics is on.
/// For an existing project a gap line covers its topic too (R-111).
pub fn uncovered_topics(events: &[Recorded], project: &str, requirements: &str) -> Result<Vec<String>, ReqTopicsError> {
    let topics = system_topics(events, project)?;
    let existing = registry(events)
        .iter()
        .any(|found| found.card.name == project && found.card.kind == ProjectKind::Existing);
    Ok(if existing {
        missing_without_gaps(requirements, &topics)
    } else {
        missing(requirements, &topics)
    })
}

/// The same topics that the requirements mark as a gap, each with its note.
pub fn gap_topics(
    events: &[Recorded],
    project: &str,
    requirements: &str,
) -> Result<Vec<(String, String)>, ReqTopicsError> {
    Ok(gaps(requirements, &system_topics(events, project)?))
}

/// The topics of the project's system whose setting is on; none without a system.
fn system_topics(events: &[Recorded], project: &str) -> Result<Vec<Topic>, ReqTopicsError> {
    let settings = effective_settings(events, project)?;
    let on = |name: &str| {
        let found = settings.iter().find(|e| e.setting.declaration.name == name);
        found.is_some_and(|e| e.setting.current == Value::Text("on".into()))
    };
    let (characteristics, personal) = (on("req_characteristics"), on("personal_data"));
    let entry = current_system(project, events).and_then(|name| systems_from_journal(events).ok()?.get(&name).cloned());
    let Some(entry) = entry else {
        return Ok(Vec::new());
    };
    let mut topics = Vec::new();
    for element in &entry.system().package.elements {
        let counted = if element.id == PERSONAL {
            personal
        } else {
            characteristics
        };
        if element.kind != ElementKind::Data || !element.enabled || !counted {
            continue;
        }
        match parse_topics(&element.text) {
            Ok(list) => topics.extend(list.into_iter().map(|t| Topic {
                name: t.name,
                aliases: t.aliases,
            })),
            Err(DataError::WrongKind { .. }) => {}
            Err(error) => {
                let id = element.id.clone();
                return Err(ReqTopicsError::Declaration { id, error });
            }
        }
    }
    Ok(topics)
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
    use kapel_env::class::{Class, Element};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;

    fn element(id: &str, kind: ElementKind, text: String) -> Element {
        Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            text,
            ..package().elements.remove(0)
        }
    }

    fn journal(
        name: &str,
        default: &str,
        personal: &str,
        with_system: bool,
        kind: ProjectKind,
    ) -> Result<Core, Box<dyn std::error::Error>> {
        let dir = TestDir::new("reqtopics", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = Who {
            role: Role::Owner,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(Who {
            role: Role::Center,
            ..who.clone()
        })
        .map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let setting = format!(
            "name = 'req_characteristics'\ngroup = 'requirements'\ndomain = {{ values = ['off', 'on'] }}\n\
             default = '{default}'\nreason = 'test'"
        );
        let topics = "kind = 'topics'\n[[topic]]\nname = 'performance'\naliases = ['speed']".to_string();
        let mut web = system();
        web.package
            .elements
            .push(element("req_characteristics", ElementKind::Setting, setting));
        web.package.elements.push(element("topics", ElementKind::Data, topics));
        let setting = format!(
            "name = 'personal_data'\ngroup = 'security'\ndomain = {{ values = ['none', 'on'] }}\n\
             default = '{personal}'\nreason = 'test'"
        );
        let topics = "kind = 'topics'\n[[topic]]\nname = 'personal data'\naliases = ['privacy']".to_string();
        web.package
            .elements
            .push(element("personal_data", ElementKind::Setting, setting));
        web.package.elements.push(element(PERSONAL, ElementKind::Data, topics));
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", kind, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who.clone())?)?;
        if with_system {
            switch_project_system(&mut core, "p", who, "web")?;
        }
        Ok(core)
    }

    #[test]
    fn a_missing_topic_is_given_only_while_the_setting_is_on() -> Result<(), Box<dyn std::error::Error>> {
        let covered = "### R-001 Fast\n- What: the speed of a page stays low.\n";
        let on = journal("on", "on", "none", true, ProjectKind::New)?;
        assert_eq!(uncovered_topics(on.events_after(0), "p", "")?, ["performance"]);
        assert!(uncovered_topics(on.events_after(0), "p", covered)?.is_empty());
        let off = journal("off", "off", "none", true, ProjectKind::New)?;
        assert!(uncovered_topics(off.events_after(0), "p", "")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_project_without_a_system_has_no_topics() -> Result<(), Box<dyn std::error::Error>> {
        let core = journal("none", "on", "on", false, ProjectKind::New)?;
        assert!(uncovered_topics(core.events_after(0), "p", "")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_gap_line_covers_a_topic_only_for_an_existing_project() -> Result<(), Box<dyn std::error::Error>> {
        let text = "Gap: performance: ask the owner\n";
        let existing = journal("existing", "on", "none", true, ProjectKind::Existing)?;
        assert!(uncovered_topics(existing.events_after(0), "p", text)?.is_empty());
        let found = gap_topics(existing.events_after(0), "p", text)?;
        assert_eq!(found, [("performance".to_string(), "ask the owner".to_string())]);
        let new = journal("new", "on", "none", true, ProjectKind::New)?;
        assert_eq!(uncovered_topics(new.events_after(0), "p", text)?, ["performance"]);
        Ok(())
    }

    #[test]
    fn the_personal_data_topic_follows_only_its_own_setting() -> Result<(), Box<dyn std::error::Error>> {
        let both = journal("both", "on", "on", true, ProjectKind::New)?;
        assert_eq!(
            uncovered_topics(both.events_after(0), "p", "")?,
            ["performance", "personal data"]
        );
        let alone = journal("alone", "off", "on", true, ProjectKind::New)?;
        assert_eq!(uncovered_topics(alone.events_after(0), "p", "")?, ["personal data"]);
        let covered = "### R-001 Privacy\n- What: privacy of the visitors is kept.\n";
        assert!(uncovered_topics(alone.events_after(0), "p", covered)?.is_empty());
        Ok(())
    }
}
