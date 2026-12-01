//! Sub-center start: a guarded session started by the center's session, with absolute write roots (R-016).

use crate::params::SystemRef;
use crate::record::{NewSession, SessionRecord};
use crate::start::{Refused, StartError, check_guarded, refused};
use kapel_model::Role;
use std::path::PathBuf;

/// A sub-center start that passed every check.
#[derive(Debug)]
pub struct SubcenterStart {
    pub record: SessionRecord,
    /// What `decide_guarded` gets as the write roots of the session; empty refuses every write.
    pub write_roots: Vec<PathBuf>,
}

/// The start of a sub-center by the center's session.
pub fn start_subcenter(
    session: NewSession,
    system: SystemRef,
    number: String,
    project: &str,
    worktree_roots: Vec<PathBuf>,
) -> Result<SubcenterStart, Box<Refused>> {
    let record = SessionRecord::new(session, system, number).map_err(|e| {
        let error = StartError::Record(e);
        Box::new(Refused { error, event: None })
    })?;
    match check(&record, &worktree_roots) {
        Ok(()) => Ok(SubcenterStart {
            record,
            write_roots: worktree_roots,
        }),
        Err(error) => Err(refused(&record, project, None, error)),
    }
}

/// The checks of a sub-center start with a valid record.
fn check(record: &SessionRecord, roots: &[PathBuf]) -> Result<(), StartError> {
    if record.role != Role::Center {
        return Err(StartError::WrongRole(record.role));
    }
    if record.started_by.is_none() {
        return Err(StartError::NoStarter);
    }
    check_guarded(record)?;
    match roots.iter().find(|root| !root.is_absolute()) {
        Some(root) => Err(StartError::RelativeRoot(root.clone())),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Permissions;
    use crate::record::SessionError;
    use crate::start::tests::request;

    /// The session and roots of a good start; each test spoils one of them.
    fn good() -> (NewSession, Vec<PathBuf>) {
        let mut session = request().session;
        session.role = Role::Center;
        session.started_by = Some("S-0".into());
        (session, vec![std::env::temp_dir().join("wt")])
    }

    fn start((session, roots): (NewSession, Vec<PathBuf>)) -> Result<SubcenterStart, Box<Refused>> {
        start_subcenter(session, request().system, "S-1".into(), "p", roots)
    }

    fn assert_refused(spoil: impl FnOnce(&mut NewSession, &mut Vec<PathBuf>), error: StartError) {
        let (mut session, mut roots) = good();
        spoil(&mut session, &mut roots);
        let got = start((session, roots)).expect_err("refused");
        let event = got.event.expect("event");
        assert_eq!(
            (event.kind.as_str(), event.project.as_str()),
            ("session_start_rejected", "p")
        );
        assert_eq!(event.data.get("unit"), None);
        assert_eq!(event.data["reason"], error.to_string());
        assert_eq!(got.error, error);
    }

    #[test]
    fn each_refusal_has_its_event() {
        assert_refused(|s, _| s.role = Role::Executor, StartError::WrongRole(Role::Executor));
        assert_refused(|s, _| s.started_by = None, StartError::NoStarter);
        for p in [Permissions::AcceptEdits, Permissions::Bypass] {
            assert_refused(|s, _| s.permissions = p, StartError::UnguardedPermissions(p));
        }
        assert_refused(|s, _| s.folder = "wt".into(), StartError::RelativeFolder);
        let relative = StartError::RelativeRoot("rel".into());
        assert_refused(|_, r| r.push("rel".into()), relative);
    }

    #[test]
    fn invalid_record_has_no_event() {
        let (mut session, roots) = good();
        session.model = " ".into();
        let got = start((session, roots)).expect_err("invalid record");
        assert_eq!(got.error, StartError::Record(SessionError::Empty("model")));
        assert_eq!(got.event, None);
    }

    #[test]
    fn good_start_returns_the_record_and_its_roots() {
        let got = start(good()).expect("started");
        assert_eq!(got.record.number, "S-1");
        assert_eq!(got.write_roots, good().1);
        let (session, _) = good();
        let got = start((session, Vec::new())).expect("no roots");
        assert!(got.write_roots.is_empty());
    }
}
