//! The checks of the list of connections of a project and its primary one (R-140).

use std::fmt;

/// The connections of one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectConnections {
    pub connections: Vec<String>,
    pub primary: String,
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

#[cfg(test)]
mod tests {
    use super::*;
    use ConnectionsError::{NoneListed, NotOwner, NotRegistered, PrimaryNotListed, Repeated, Unknown};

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
}
