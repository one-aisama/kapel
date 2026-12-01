//! The sessions of a project as a tree (R-126).

use crate::data::sessions::{Place, SessionInfo, SessionState};

/// Finished, system and outside sessions are not in the tree.
fn shown(session: &SessionInfo) -> bool {
    session.state != SessionState::Done && !matches!(session.place, Place::System | Place::Outside)
}

/// The live central session of the project with all under it: (index in `sessions`, tree prefix).
pub fn tree(sessions: &[SessionInfo], project: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (index, session) in sessions.iter().enumerate() {
        let root = session.place == Place::Central && session.parent.is_none();
        if root && shown(session) && session.project.as_deref() == Some(project) {
            out.push((index, String::new()));
            walk(sessions, &session.id, "", &mut out);
        }
    }
    out
}

/// Adds the sessions under `parent`; `indent` continues the branches above them.
fn walk(sessions: &[SessionInfo], parent: &str, indent: &str, out: &mut Vec<(usize, String)>) {
    let mut children = sessions
        .iter()
        .enumerate()
        .filter(|(_, s)| s.parent.as_deref() == Some(parent) && shown(s))
        .peekable();
    while let Some((index, child)) = children.next() {
        let (branch, below) = if children.peek().is_some() {
            ("├─ ", "│  ")
        } else {
            ("└─ ", "   ")
        };
        out.push((index, format!("{indent}{branch}")));
        walk(sessions, &child.id, &format!("{indent}{below}"), out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::tests::session;

    fn rows(sessions: &[SessionInfo]) -> Vec<(&str, String)> {
        tree(sessions, "alpha")
            .into_iter()
            .map(|(index, prefix)| (sessions[index].id.as_str(), prefix))
            .collect()
    }

    fn row<'a>(id: &'a str, prefix: &str) -> (&'a str, String) {
        (id, prefix.to_owned())
    }

    #[test]
    fn three_levels_keep_order_and_prefixes() {
        let mut other = session("other", Place::Central, None);
        other.project = Some("beta".to_owned());
        let sessions = [
            session("deep-a", Place::Line, Some("sub-a")),
            session("center", Place::Central, None),
            session("sub-a", Place::Sub, Some("center")),
            other,
            session("sub-b", Place::Sub, Some("center")),
            session("deep-b", Place::Review, Some("sub-b")),
        ];
        assert_eq!(
            rows(&sessions),
            [
                row("center", ""),
                row("sub-a", "├─ "),
                row("deep-a", "│  └─ "),
                row("sub-b", "└─ "),
                row("deep-b", "   └─ "),
            ]
        );
    }

    #[test]
    fn finished_system_and_outside_sessions_are_not_in_the_tree() {
        let mut finished = session("finished", Place::Line, Some("center"));
        finished.state = SessionState::Done;
        let mut old = session("old-center", Place::Central, None);
        old.state = SessionState::Done;
        let sessions = [
            old,
            session("center", Place::Central, None),
            session("line", Place::Line, Some("center")),
            finished,
            session("system", Place::System, Some("center")),
            session("outside", Place::Outside, None),
        ];
        assert_eq!(rows(&sessions), [row("center", ""), row("line", "└─ ")]);
    }
}
