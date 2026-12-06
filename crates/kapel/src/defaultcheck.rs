//! Test of the default system as a new project gets it: five groups, a mark on every clause (R-155).

use crate::testdir::TestDir;
use crate::wire_register::register_event;
use kapel_core::core::Core;
use kapel_env::class::{Class, ElementKind};
use kapel_env::declared::{Fact, parse_declaration};
use kapel_env::normmark::mark_norms;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_system::shipped::DEFAULT_SYSTEM;
use kapel_wire::systemword::systems_from_journal;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;

#[test]
fn the_default_system_has_five_groups_and_a_mark_on_every_clause() -> Result<(), Box<dyn Error>> {
    let dir = TestDir::new("kapel-defaultcheck", "marks")?;
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    crate::firststart::prepare(&mut core)?;
    let who = Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    let (registration, event) =
        register_event(core.events_after(0), "demo", ProjectKind::New, who)?.ok_or("registered twice")?;
    core.record(event)?;
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let system = store.get(DEFAULT_SYSTEM).ok_or("no default system")?.system();
    let package = &system.package;
    assert_eq!(registration.package.elements, package.elements);

    let mut values = BTreeMap::new();
    let mut groups = BTreeSet::new();
    for element in package.elements.iter().filter(|e| e.kind == ElementKind::Setting) {
        let declared = parse_declaration(&element.text).map_err(|e| format!("{}: {e:?}", element.id))?;
        let security = declared.group == "security";
        assert_eq!(element.class == Class::Security, security, "{}", element.id);
        values.insert(declared.name.clone(), declared.default_for(&[Fact::New]).0.clone());
        groups.insert(declared.group);
    }
    let expected = ["observability", "release", "requirements", "security", "tests"];
    assert_eq!(groups.into_iter().collect::<Vec<_>>(), expected);

    let marks = mark_norms(package, &values);
    let norms = package.elements.iter().filter(|e| e.kind == ElementKind::Norm);
    assert_eq!(marks.norms.len(), norms.count());
    for (norm, clauses) in &marks.norms {
        assert_eq!(clauses.len(), norm.clauses.len(), "{}", norm.name);
    }
    Ok(())
}
