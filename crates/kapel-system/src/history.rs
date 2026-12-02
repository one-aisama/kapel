//! The package history of one system listed for display, one row per saved version (R-084).

use crate::store::Entry;
use crate::system::System;

/// One saved version of a system's package as displayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub version: u32,
    /// The session that wrote this version.
    pub session: String,
    pub location: String,
    pub description: String,
}

/// The names of the parts that differ between two versions, in display order.
fn changed_parts(was: &System, became: &System) -> Vec<&'static str> {
    let parts = [
        ("logic", was.logic != became.logic),
        ("plan template", was.plan_template != became.plan_template),
        ("steps", was.steps != became.steps),
        ("rules", was.rules != became.rules),
        ("utilities", was.utilities != became.utilities),
        ("hooks", was.hooks != became.hooks),
        ("watchers", was.watchers != became.watchers),
        ("counters", was.counters != became.counters),
        ("guards and checks", was.package.elements != became.package.elements),
        ("documentation", was.package.docs != became.package.docs),
    ];
    let differing = parts.into_iter().filter(|(_, differs)| *differs);
    differing.map(|(name, _)| name).collect()
}

/// One row per saved version of the system, oldest first.
pub fn package_history(entry: &Entry) -> Vec<HistoryRow> {
    let revisions = entry.history();
    let previous = std::iter::once(None).chain(revisions.iter().map(Some));
    let rows = revisions.iter().zip(previous).map(|(revision, previous)| {
        let version = revision.system.version().0;
        let description = match previous {
            None => "created".into(),
            Some(was) => format!("changed: {}", changed_parts(&was.system, &revision.system).join(", ")),
        };
        HistoryRow {
            version,
            session: revision.session.clone(),
            location: format!("{}/package/v{version}", revision.system.name),
            description,
        }
    });
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Edit, Section};
    use crate::store::SystemStore;
    use crate::store::tests::{author, system};
    use kapel_env::change::{Actor, Change};

    #[test]
    fn create_and_two_changes_give_three_rows() {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        let mut part = system("web").rules.remove(0);
        part.body = "new".into();
        let edit = Edit::PutPart {
            section: Section::Rules,
            part,
        };
        store
            .change("web", &edit, &Actor::Center, "clearer", &author("s8"))
            .unwrap();
        let owner = Actor::owner_word("J-7").unwrap();
        store
            .change_guard("web", "secrets", Change::SwitchOff, &owner, "noisy", &author("s9"))
            .unwrap();
        let row = |version, session: &str, description: &str| HistoryRow {
            version,
            session: session.into(),
            location: format!("web/package/v{version}"),
            description: description.into(),
        };
        let expected = [
            row(1, "s7", "created"),
            row(2, "s8", "changed: rules"),
            row(3, "s9", "changed: guards and checks"),
        ];
        assert_eq!(package_history(store.get("web").unwrap()), expected);
    }
}
