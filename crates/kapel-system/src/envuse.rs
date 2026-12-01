//! What refuses the disconnect of an environment: open sessions and roles that use it (R-138).

use std::fmt;

/// An open session and the environment it runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSession {
    pub number: String,
    pub project: String,
    pub environment: String,
}

/// A project role and the environment it uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleUse {
    pub project: String,
    pub role: String,
    pub environment: String,
    pub project_archived: bool,
}

/// Everything that still holds an environment, in input order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InUse {
    pub environment: String,
    pub sessions: Vec<OpenSession>,
    pub roles: Vec<RoleUse>,
}

impl fmt::Display for InUse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "environment {} is in use", self.environment)?;
        for session in &self.sessions {
            write!(f, "; open session {} of project {}", session.number, session.project)?;
        }
        for used in &self.roles {
            write!(f, "; role {} of project {}", used.role, used.project)?;
        }
        Ok(())
    }
}

impl std::error::Error for InUse {}

/// Allows the disconnect only when no open session and no role of an unarchived project holds the
/// environment. The caller passes only open sessions.
pub fn check_disconnect(environment: &str, open: &[OpenSession], uses: &[RoleUse]) -> Result<(), InUse> {
    let sessions: Vec<OpenSession> = open
        .iter()
        .filter(|session| session.environment == environment)
        .cloned()
        .collect();
    let roles: Vec<RoleUse> = uses
        .iter()
        .filter(|used| used.environment == environment && !used.project_archived)
        .cloned()
        .collect();
    if sessions.is_empty() && roles.is_empty() {
        return Ok(());
    }
    Err(InUse {
        environment: environment.to_string(),
        sessions,
        roles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(number: &str, project: &str, environment: &str) -> OpenSession {
        OpenSession {
            number: number.into(),
            project: project.into(),
            environment: environment.into(),
        }
    }

    fn role(project: &str, role: &str, environment: &str) -> RoleUse {
        RoleUse {
            project: project.into(),
            role: role.into(),
            environment: environment.into(),
            project_archived: false,
        }
    }

    #[test]
    fn role_refuses_until_it_moves_to_another_environment() {
        let mut uses = [role("p", "executor", "x")];
        let refused = InUse {
            environment: "x".into(),
            sessions: vec![],
            roles: uses.to_vec(),
        };
        assert_eq!(check_disconnect("x", &[], &uses), Err(refused.clone()));
        assert_eq!(
            refused.to_string(),
            "environment x is in use; role executor of project p"
        );
        uses[0].environment = "y".into();
        assert_eq!(check_disconnect("x", &[], &uses), Ok(()));
    }

    #[test]
    fn role_of_an_archived_project_does_not_refuse() {
        let mut archived = role("p", "executor", "x");
        archived.project_archived = true;
        assert_eq!(check_disconnect("x", &[], &[archived]), Ok(()));
    }

    #[test]
    fn open_session_refuses_and_is_named() {
        let open = [session("7", "p", "x")];
        let refused = InUse {
            environment: "x".into(),
            sessions: open.to_vec(),
            roles: vec![],
        };
        assert_eq!(
            refused.to_string(),
            "environment x is in use; open session 7 of project p"
        );
        assert_eq!(check_disconnect("x", &open, &[]), Err(refused));
    }

    #[test]
    fn other_environments_do_not_count() {
        let open = [session("7", "p", "y")];
        let uses = [role("p", "executor", "y")];
        assert_eq!(check_disconnect("x", &open, &uses), Ok(()));
    }

    #[test]
    fn all_holders_of_this_environment_are_named_in_input_order() {
        let open = [session("9", "q", "x"), session("8", "p", "y"), session("7", "p", "x")];
        let uses = [
            role("q", "reviewer", "x"),
            role("p", "center", "y"),
            role("p", "executor", "x"),
        ];
        let refused = InUse {
            environment: "x".into(),
            sessions: vec![open[0].clone(), open[2].clone()],
            roles: vec![uses[0].clone(), uses[2].clone()],
        };
        assert_eq!(
            refused.to_string(),
            "environment x is in use; open session 9 of project q; open session 7 of project p; \
             role reviewer of project q; role executor of project p"
        );
        assert_eq!(check_disconnect("x", &open, &uses), Err(refused));
    }
}
