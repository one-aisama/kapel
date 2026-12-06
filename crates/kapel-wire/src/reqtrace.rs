//! The table of requirements to the tests of a project's main branch, by the marks of its system (R-149).

use crate::declaredvalue::{DeclaredValueError, Effective, effective_settings};
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_env::class::ElementKind;
use kapel_env::datadecl::parse_test_mark;
use kapel_env::declared::Value;
use kapel_journal::Recorded;
use kapel_project::projectsystem::current_system;
use kapel_reqs::trace::{Table, build};
use std::collections::BTreeMap;

/// Why the table cannot be built.
#[derive(Debug, thiserror::Error)]
pub enum ReqTraceError {
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    Systems(JournalSystemsError),
    #[error(transparent)]
    Setting(#[from] DeclaredValueError),
}

/// The table for the requirements text and the files (path, text) of the main branch; none when
/// req_traceability is off or the system has no test mark. A requirement is tested when any mark names it.
pub fn table_of(
    events: &[Recorded],
    project: &str,
    requirements: &str,
    files: &[(String, String)],
) -> Result<Option<Table>, ReqTraceError> {
    let Some(name) = current_system(project, events) else {
        return Ok(None);
    };
    let off = Value::Text("off".into());
    let traced = |e: &Effective| e.setting.declaration.name == "req_traceability" && e.setting.current == off;
    if effective_settings(events, project)?.iter().any(traced) {
        return Ok(None);
    }
    let store = systems_from_journal(events).map_err(ReqTraceError::Systems)?;
    let Some(entry) = store.get(&name) else {
        return Ok(None);
    };
    let mut joined: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    let mut marks = 0;
    for element in &entry.system().package.elements {
        if element.kind != ElementKind::Data || !element.enabled {
            continue;
        }
        let Ok(mark) = parse_test_mark(&element.text) else {
            continue;
        };
        marks += 1;
        let own: Vec<(String, String)> = files
            .iter()
            .filter(|(path, _)| {
                path.rsplit_once('.')
                    .is_some_and(|(_, ext)| mark.extensions.iter().any(|x| x == ext))
            })
            .cloned()
            .collect();
        let table = build(requirements, &own, &mark.marker);
        for (number, paths) in table.rows {
            joined.entry(number).or_default().extend(paths);
        }
        for number in table.untested {
            joined.entry(number).or_default();
        }
    }
    if marks == 0 {
        return Ok(None);
    }
    let (rows, untested) = joined
        .into_iter()
        .partition::<Vec<_>, _>(|(_, paths)| !paths.is_empty());
    let untested = untested.into_iter().map(|(number, _)| number).collect();
    Ok(Some(Table { rows, untested }))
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

    const DOC: &str = "### R-001 One\n- What: a\n- Check: test: a\n### R-002 Two\n- What: b\n- Check: test: b\n### R-003 Three\n- What: c\n- Check: test: c\n";

    fn journal(dir: &TestDir, default: &str, marks: &[&str]) -> Result<Core, Box<dyn std::error::Error>> {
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
        let element = |id: &str, kind, text: String| Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            text,
            ..package().elements.remove(0)
        };
        let decl = format!(
            "name = 'req_traceability'\ngroup = 'r'\ndomain = {{ values = ['off', 'on'] }}\ndefault = '{default}'\nreason = 'x'"
        );
        let mut web = system();
        web.package
            .elements
            .push(element("req_traceability", ElementKind::Setting, decl));
        for (i, mark) in marks.iter().enumerate() {
            let (marker, ext) = mark.split_once('/').unwrap_or_default();
            let text = format!("kind = 'test_mark'\nlanguage = 'l{i}'\nextensions = ['{ext}']\nmarker = '{marker}'");
            web.package
                .elements
                .push(element(&format!("mark{i}"), ElementKind::Data, text));
        }
        create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        Ok(core)
    }

    #[test]
    fn two_of_three_named_by_any_mark_and_off_gives_none() -> Result<(), Box<dyn std::error::Error>> {
        let files = [
            ("a.rs", "// covers: R-001"),
            ("b.py", "# checks: R-002"),
            ("c.txt", "covers: R-003"),
        ];
        let files: Vec<(String, String)> = files.iter().map(|(p, t)| ((*p).into(), (*t).into())).collect();
        let dir = TestDir::new("reqtrace", "table")?;
        let core = journal(&dir, "on", &["covers:/rs", "checks:/py"])?;
        let table = table_of(core.events_after(0), "p", DOC, &files)?.ok_or("no table")?;
        assert_eq!(
            table.rows,
            vec![(1, vec!["a.rs".to_owned()]), (2, vec!["b.py".to_owned()])]
        );
        assert_eq!(table.share(), (1, 3));
        let dir = TestDir::new("reqtrace", "off")?;
        let core = journal(&dir, "off", &["covers:/rs"])?;
        assert!(table_of(core.events_after(0), "p", DOC, &files)?.is_none());
        Ok(())
    }
}
