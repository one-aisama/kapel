//! Sub-center start: a guarded session started by the center's session, with absolute write roots (R-016).

use crate::folderrule::check_folder_on;
use crate::params::SystemRef;
use crate::record::{NewSession, SessionRecord};
use crate::runcap::RunCap;
use crate::scope::{Scope, check_new_scope};
use crate::start::{Refused, StartError, check_guarded, refused};
use kapel_device::card::Os;
use kapel_model::Role;
use std::path::{Path, PathBuf};

/// A sub-center start that passed every check.
#[derive(Debug)]
pub struct SubcenterStart {
    pub record: SessionRecord,
    /// What `decide_guarded` gets as the write roots of the session; empty refuses every write.
    pub write_roots: Vec<PathBuf>,
    pub scope: Scope,
    /// The cap of line runs, with nothing started.
    pub cap: RunCap,
}

/// The start of a sub-center by the center's session; `existing` are the scopes already owned.
#[allow(
    clippy::too_many_arguments,
    reason = "each argument is a separate input of the start checks"
)]
pub fn start_subcenter(
    session: NewSession,
    system: SystemRef,
    number: String,
    project: &str,
    worktree_roots: Vec<PathBuf>,
    existing: &[Scope],
    scope: Scope,
    line_cap: u32,
) -> Result<SubcenterStart, Box<Refused>> {
    let record = SessionRecord::new(session, system, number).map_err(|e| {
        let error = StartError::Record(e);
        Box::new(Refused { error, event: None })
    })?;
    match check(&record, &worktree_roots, existing, &scope, line_cap) {
        Ok(cap) => Ok(SubcenterStart {
            record,
            write_roots: worktree_roots,
            scope,
            cap,
        }),
        Err(error) => Err(refused(&record, project, None, error)),
    }
}

/// The checks of a sub-center start with a valid record.
fn check(
    record: &SessionRecord,
    roots: &[PathBuf],
    existing: &[Scope],
    scope: &Scope,
    line_cap: u32,
) -> Result<RunCap, StartError> {
    if record.role != Role::Center {
        return Err(StartError::WrongRole(record.role));
    }
    if record.started_by.is_none() {
        return Err(StartError::NoStarter);
    }
    check_guarded(record)?;
    if scope.owner != record.number {
        return Err(StartError::OwnerMismatch(scope.owner.clone()));
    }
    check_new_scope(existing, scope).map_err(StartError::Scope)?;
    let cap = RunCap::new(line_cap).map_err(StartError::ZeroCap)?;
    if let Some(root) = roots.iter().find(|root| !root.is_absolute()) {
        return Err(StartError::RelativeRoot(root.clone()));
    }
    // The device OS is not known here, and refusing by either form is safe.
    for os in [Os::Linux, Os::Windows] {
        check_folder_on(os, Path::new(&record.folder), roots).map_err(StartError::RootInFolder)?;
    }
    Ok(cap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::{Asker, Decision, Effect, PermRequest, PermRule};
    use crate::folderrule::RootInFolder;
    use crate::guarded::decide_guarded;
    use crate::params::Permissions;
    use crate::record::SessionError;
    use crate::runcap::ZeroCap;
    use crate::scope::Overlap;
    use crate::start::tests::request;

    /// The session and roots of a good start; each test spoils one of them.
    fn good() -> (NewSession, Vec<PathBuf>) {
        let mut session = request().session;
        session.role = Role::Center;
        session.started_by = Some("S-0".into());
        (session, vec![std::env::temp_dir().join("wt")])
    }

    fn scope(owner: &str, item: &str) -> Scope {
        Scope {
            owner: owner.into(),
            items: vec![item.into()],
            areas: Vec::new(),
        }
    }

    fn start(good: (NewSession, Vec<PathBuf>)) -> Result<SubcenterStart, Box<Refused>> {
        start_with(good, scope("S-1", "P-001"), 2)
    }

    /// A start next to one other sub-center, which owns the item P-009.
    fn start_with(
        (session, roots): (NewSession, Vec<PathBuf>),
        scope_of_new: Scope,
        line_cap: u32,
    ) -> Result<SubcenterStart, Box<Refused>> {
        let existing = [scope("S-9", "P-009")];
        let system = request().system;
        start_subcenter(
            session,
            system,
            "S-1".into(),
            "p",
            roots,
            &existing,
            scope_of_new,
            line_cap,
        )
    }

    fn assert_refused(spoil: impl FnOnce(&mut NewSession, &mut Vec<PathBuf>), error: StartError) {
        let (mut session, mut roots) = good();
        spoil(&mut session, &mut roots);
        assert_event(start((session, roots)).expect_err("refused"), error);
    }

    fn assert_event(got: Box<Refused>, error: StartError) {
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
    fn folder_that_holds_a_write_root_is_refused_with_the_event() {
        // The second pair is absolute on every host and differs in case: only the Windows rules refuse it.
        let host = (std::env::temp_dir(), std::env::temp_dir().join("wt"));
        let share = ("//server/share/p".into(), "//SERVER/share/P/wt".into());
        for (folder, root) in [host, share] {
            let text = folder.to_string_lossy().into_owned();
            let error = StartError::RootInFolder(RootInFolder {
                folder: text.clone().into(),
                root: root.clone(),
            });
            assert_refused(|s, r| (s.folder, *r) = (text, vec![root]), error);
        }
    }

    #[test]
    fn foreign_owner_overlap_and_zero_cap_are_refused_with_the_event() {
        let overlap = Overlap::Item {
            other: "S-9".into(),
            item: "P-009".into(),
        };
        let cases = [
            (scope("S-2", "P-001"), 2, StartError::OwnerMismatch("S-2".into())),
            (scope("S-1", "P-009"), 2, StartError::Scope(overlap)),
            (scope("S-1", "P-001"), 0, StartError::ZeroCap(ZeroCap)),
        ];
        for (scope_of_new, line_cap, error) in cases {
            let got = start_with(good(), scope_of_new, line_cap).expect_err("refused");
            assert_event(got, error);
        }
    }

    #[test]
    fn good_start_returns_the_scope_and_an_unused_cap() {
        let got = start(good()).expect("started");
        assert_eq!(got.scope, scope("S-1", "P-001"));
        assert_eq!(Ok(got.cap), RunCap::new(2));
    }

    #[test]
    fn returned_roots_guard_the_writes() {
        let got = start(good()).expect("started");
        let rules = [PermRule {
            tool: "Write".into(),
            effect: Effect::Allow,
            class: None,
        }];
        // The roots come from the host temp dir, so the device has the host's OS.
        let host = if cfg!(windows) { Os::Windows } else { Os::Linux };
        let write = |path: PathBuf| {
            let req = PermRequest {
                tool_name: "Write".into(),
                input: serde_json::json!({ "file_path": path }),
                asker: Asker::Center,
            };
            decide_guarded(&rules, &req, Some(&got.write_roots), host)
        };
        let outside = write(std::env::temp_dir().join("a.rs"));
        assert!(matches!(outside, Decision::Deny { reason } if reason.starts_with("write guard: ")));
        assert_eq!(write(std::env::temp_dir().join("wt").join("a.rs")), Decision::Allow);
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
