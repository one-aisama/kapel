//! The connections of a project and its primary one: the checks of a list, the event that sets it and its fold (R-140, R-099).

use crate::registry::registry;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_system::connection::Connections;
use serde::Deserialize;
use serde_json::json;
use std::fmt;

/// The kind of the event of a listing, with data `{connections, primary}`.
pub const CONNECTIONS_SET: &str = "project_connections_set";

/// The connections of one project.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProjectConnections {
    pub connections: Vec<String>,
    pub primary: String,
}

impl ProjectConnections {
    /// The names with the primary first, then the others in listed order.
    pub fn order(&self) -> Vec<&str> {
        let primary = self.primary.as_str();
        let others = self
            .connections
            .iter()
            .map(String::as_str)
            .filter(|name| *name != primary);
        std::iter::once(primary).chain(others).collect()
    }
}

/// Why a listing of connections is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionsError {
    NotRegistered,
    NotOwner,
    NoneListed,
    Repeated(String),
    Unknown(String),
    PrimaryNotListed(String),
}

impl fmt::Display for ConnectionsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRegistered => write!(f, "the project is not registered"),
            Self::NotOwner => write!(f, "only the owner sets the connections of a project"),
            Self::NoneListed => write!(f, "no connection is listed"),
            Self::Repeated(name) => write!(f, "connection {name} is listed twice"),
            Self::Unknown(name) => write!(f, "there is no connection named {name}"),
            Self::PrimaryNotListed(name) => write!(f, "the primary connection {name} is not in the list"),
        }
    }
}

impl std::error::Error for ConnectionsError {}

/// Checks a listing against the names of the `known` connections.
/// The first bad name in list order decides between a repeated and an unknown one.
pub fn check_list(known: &[&str], connections: &[String], primary: &str) -> Result<(), ConnectionsError> {
    if connections.is_empty() {
        return Err(ConnectionsError::NoneListed);
    }
    for (index, name) in connections.iter().enumerate() {
        if connections[..index].contains(name) {
            return Err(ConnectionsError::Repeated(name.clone()));
        }
        if !known.contains(&name.as_str()) {
            return Err(ConnectionsError::Unknown(name.clone()));
        }
    }
    if !connections.iter().any(|name| name == primary) {
        return Err(ConnectionsError::PrimaryNotListed(primary.to_string()));
    }
    Ok(())
}

/// The project's last counted listing: the owner's, after the counted registration, holding its primary.
pub fn project_connections(project: &str, events: &[Recorded]) -> Option<ProjectConnections> {
    let counted = registry(events).into_iter().find(|reg| reg.card.name == project)?;
    events
        .iter()
        .skip_while(|event| registry(std::slice::from_ref(*event)).first() != Some(&counted))
        .map(Recorded::event)
        .filter(|event| event.kind == CONNECTIONS_SET && event.project == project && event.who.role == Role::Owner)
        .filter_map(|event| ProjectConnections::deserialize(event.data.as_ref()?).ok())
        // A list that holds the primary is not empty.
        .filter(|set| set.connections.contains(&set.primary))
        .last()
}

/// The event of the owner's listing with `seq` 0, for the caller to append.
pub fn set_connections(
    project: &str,
    events: &[Recorded],
    who: Who,
    connections: &[String],
    primary: &str,
) -> Result<Event, ConnectionsError> {
    if !registry(events).iter().any(|reg| reg.card.name == project) {
        return Err(ConnectionsError::NotRegistered);
    }
    if who.role != Role::Owner {
        return Err(ConnectionsError::NotOwner);
    }
    let added = Connections::from_events(events);
    let known: Vec<&str> = added.list().iter().map(|c| c.name.as_str()).collect();
    check_list(&known, connections, primary)?;
    Ok(Event {
        seq: 0,
        kind: CONNECTIONS_SET.to_string(),
        project: project.to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(json!({"connections": connections, "primary": primary})),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{ProjectCard, ProjectKind, Registration};
    use crate::registry::registration_event;
    use ConnectionsError::{NoneListed, NotOwner, NotRegistered, PrimaryNotListed, Repeated, Unknown};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Journal, read_all};
    use kapel_model::testdir::TestDir;
    use kapel_system::connection::{Connection, added_event};

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    /// A list with its primary (none for a refusal the check does not give), the refusal and its text.
    type Refusal = (
        Option<(&'static [&'static str], &'static str)>,
        ConnectionsError,
        &'static str,
    );

    #[test]
    fn a_listing_is_refused_with_its_reason_in_words() {
        let refusals: [Refusal; 8] = [
            (None, NotRegistered, "the project is not registered"),
            (None, NotOwner, "only the owner sets the connections of a project"),
            (Some((&[], "a")), NoneListed, "no connection is listed"),
            (
                Some((&["a", "b", "a", "c"], "a")),
                Repeated("a".into()),
                "connection a is listed twice",
            ),
            (
                Some((&["a", "c", "a"], "a")),
                Unknown("c".into()),
                "there is no connection named c",
            ),
            (
                Some((&["c", "c"], "a")),
                Unknown("c".into()),
                "there is no connection named c",
            ),
            (
                Some((&["a", "c"], "b")),
                Unknown("c".into()),
                "there is no connection named c",
            ),
            (
                Some((&["a"], "b")),
                PrimaryNotListed("b".into()),
                "the primary connection b is not in the list",
            ),
        ];
        for (listing, error, text) in refusals {
            assert_eq!(error.to_string(), text);
            if let Some((list, primary)) = listing {
                assert_eq!(check_list(&["a", "b"], &names(list), primary), Err(error));
            }
        }
    }

    #[test]
    fn a_list_of_known_connections_with_a_listed_primary_is_accepted() {
        assert_eq!(check_list(&["a", "b", "c"], &names(&["b", "a"]), "a"), Ok(()));
    }

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    /// A journal read back: `early`, the registered project "p", the connections "a" and "b", then `later`.
    fn journaled(
        test: &str,
        early: Vec<Event>,
        later: Vec<Event>,
    ) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let registration = Registration { card, package };
        let dir = TestDir::new(&format!("project-connections-{test}"))?;
        let path = dir.join("journal.jsonl");
        let mut journal = Journal::open(&path)?;
        let added = ["a", "b"].map(|name| {
            added_event(&Connection {
                name: name.into(),
                harness: "claude_code".into(),
                login: name.into(),
                device: "d1".into(),
            })
        });
        let registered = registration_event(&registration, who(Role::Owner))?;
        for event in early.into_iter().chain([registered]).chain(added).chain(later) {
            journal.append(event)?;
        }
        let events = read_all(&path)?.events;
        Ok(events)
    }

    #[test]
    fn only_the_owner_sets_the_connections_of_a_registered_project() -> Result<(), Box<dyn std::error::Error>> {
        let events = journaled("refused", vec![], vec![])?;
        let refusals = [("r", Role::Center, NotRegistered), ("p", Role::Center, NotOwner)];
        for (project, role, error) in refusals {
            // The empty list shows that these refusals come before the checks of the list.
            let refused = set_connections(project, &events, who(role), &[], "a");
            assert_eq!(refused, Err(error));
        }
        Ok(())
    }

    #[test]
    fn the_event_lists_connections_known_from_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let events = journaled("set", vec![], vec![])?;
        let set = |list: &[&str]| set_connections("p", &events, who(Role::Owner), &names(list), "a");
        assert_eq!(set(&["a", "c"]), Err(Unknown("c".into())));
        let event = set(&["b", "a"])?;
        assert_eq!(
            (event.seq, event.kind.as_str(), event.project.as_str()),
            (0, "project_connections_set", "p")
        );
        assert_eq!(event.who, who(Role::Owner));
        assert_eq!(event.data, Some(json!({"connections": ["b", "a"], "primary": "a"})));
        Ok(())
    }

    #[test]
    fn the_last_counted_listing_is_folded_from_a_journal() -> Result<(), Box<dyn std::error::Error>> {
        let events = journaled("plain", vec![], vec![])?;
        let set = |list: &[&str], primary| set_connections("p", &events, who(Role::Owner), &names(list), primary);
        let (first, changed) = (set(&["a", "b"], "a")?, set(&["a", "b"], "b")?);
        let forged = |project: &str, role, data| Event {
            project: project.into(),
            who: who(role),
            data,
            ..first.clone()
        };
        let other = || Some(json!({"connections": ["a"], "primary": "a"}));
        let early = vec![forged("p", Role::Owner, other())];
        assert_eq!(
            project_connections("p", &journaled("early", early.clone(), vec![])?),
            None
        );

        let mut later = vec![first.clone(), changed];
        later.push(forged("q", Role::Owner, other()));
        later.push(forged("p", Role::Center, other()));
        let broken = [
            json!({"connections": [], "primary": "a"}),
            json!({"connections": ["a"], "primary": "b"}),
            json!({"connections": "a", "primary": "a"}),
            json!({"connections": ["a"]}),
        ];
        later.extend(broken.map(|data| forged("p", Role::Owner, Some(data))));
        later.push(forged("p", Role::Owner, None));
        let expected = ProjectConnections {
            connections: names(&["a", "b"]),
            primary: "b".into(),
        };
        let events = journaled("fold", early, later)?;
        assert_eq!(project_connections("p", &events), Some(expected));
        assert_eq!(project_connections("q", &events), None);
        Ok(())
    }

    #[test]
    fn the_order_is_the_primary_then_the_others_as_listed() {
        let set = ProjectConnections {
            connections: names(&["c", "a", "b"]),
            primary: "a".into(),
        };
        assert_eq!(set.order(), ["a", "c", "b"]);
    }
}
