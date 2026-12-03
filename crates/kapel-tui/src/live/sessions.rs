//! The live Sessions page: the sessions of the link as session rows (R-126).

use kapel_link::projects::SessionDetails;
use kapel_link::{ContextUse, FinishedSession, Page, ProjectSessions, Query, SessionNode};

use super::Live;
use crate::data::sessions::{Place, SessionInfo, SessionState, SessionsSource};
use crate::text::t;

/// A session as its record tells it; the link carries no connection, and the age stays empty.
fn row(id: String, name: String, project: &str, state: SessionState, details: SessionDetails) -> SessionInfo {
    let place = if details.parent.is_some() {
        Place::Sub
    } else {
        Place::Central
    };
    SessionInfo {
        id,
        name,
        project: Some(project.to_owned()),
        place,
        parent: details.parent,
        device: details.device,
        dir: details.folder,
        age: String::new(),
        state,
        model: details.model,
        effort: details.effort,
        connection: String::new(),
        context: None,
        ended: None,
    }
}

/// The context in thousands of tokens.
fn thousands(context: ContextUse) -> Option<(u32, u32)> {
    let part = |tokens: u64| u32::try_from(tokens / 1000).ok();
    Some((part(context.used)?, part(context.available)?))
}

/// Adds an active session and all under it. The parent is the node above in the tree: a root
/// is central and has none, even when its record names a finished one.
fn add_node(mut node: SessionNode, project: &str, parent: Option<&str>, out: &mut Vec<SessionInfo>) {
    let state = match node.state {
        kapel_link::SessionState::NeedsOwner => SessionState::Approval,
        kapel_link::SessionState::Working => SessionState::Active,
        kapel_link::SessionState::Waiting => SessionState::Waiting,
        kapel_link::SessionState::Finished => SessionState::Done,
    };
    node.details.parent = parent.map(str::to_owned);
    let id = node.number.clone();
    out.push(SessionInfo {
        context: node.context.and_then(thousands),
        ..row(node.number, node.name, project, state, node.details)
    });
    for child in node.children {
        add_node(child, project, Some(&id), out);
    }
}

/// How a session ended: a known word of the link as its text, another word as it is.
fn ending(word: String) -> String {
    match word.as_str() {
        "finished" => t("sessions.ended_finished"),
        "error" => t("sessions.ended_error"),
        "dropped" => t("sessions.ended_dropped"),
        _ => word,
    }
}

/// An entry of the journal as a session.
fn finished(entry: FinishedSession, project: &str) -> SessionInfo {
    SessionInfo {
        ended: Some(ending(entry.ended)),
        ..row(entry.number, entry.name, project, SessionState::Done, entry.details)
    }
}

/// An outside session is only a line of text for an open session: its id is made from its
/// position, and nothing else is known of it.
fn outside(index: usize, line: String, project: &str) -> SessionInfo {
    let unknown = SessionDetails {
        device: String::new(),
        folder: String::new(),
        model: String::new(),
        effort: String::new(),
        role: String::new(),
        permissions: String::new(),
        parent: None,
    };
    let id = format!("outside/{project}/{index}");
    SessionInfo {
        place: Place::Outside,
        ..row(id, line, project, SessionState::Active, unknown)
    }
}

/// Adds the sessions of one project: the active trees, the journal, then the outside ones.
fn add_project(sessions: ProjectSessions, out: &mut Vec<SessionInfo>) {
    let project = sessions.project;
    for node in sessions.active {
        add_node(node, &project, None, out);
    }
    out.extend(sessions.finished.into_iter().map(|entry| finished(entry, &project)));
    let lines = sessions.outside.into_iter().enumerate();
    out.extend(lines.map(|(index, line)| outside(index, line, &project)));
}

impl SessionsSource for Live {
    fn sessions(&self) -> Vec<SessionInfo> {
        let mut out = Vec::new();
        if let Some(Page::Sessions(projects)) = self.page(&Query::Sessions) {
            for sessions in projects {
                add_project(sessions, &mut out);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError};

    use super::super::tests::live;
    use super::*;
    use crate::tree::tree;

    fn node(number: &str, context: Option<(u64, u64)>, children: Vec<SessionNode>) -> SessionNode {
        SessionNode {
            number: number.to_owned(),
            name: "n".to_owned(),
            state: kapel_link::SessionState::NeedsOwner,
            context: context.map(|(used, available)| ContextUse { used, available }),
            age_ms: 5,
            notification: None,
            children,
            details: SessionDetails {
                device: "d".to_owned(),
                folder: "f".to_owned(),
                model: "m".to_owned(),
                effort: "e".to_owned(),
                role: "r".to_owned(),
                permissions: "p".to_owned(),
                parent: Some("0".to_owned()),
            },
        }
    }

    #[test]
    fn active_sessions_form_a_tree_with_parents() {
        let below = node("2", None, vec![node("3", None, Vec::new())]);
        let page = Page::Sessions(vec![ProjectSessions {
            project: "p".to_owned(),
            active: vec![node("1", Some((42_900, 200_000)), vec![below])],
            finished: Vec::new(),
            outside: Vec::new(),
        }]);
        let rows = live(Ok(page), Ok(Done { seq: None })).0.sessions();
        let shown: Vec<_> = tree(&rows, "p")
            .into_iter()
            .map(|(index, prefix)| prefix + &rows[index].id)
            .collect();
        assert_eq!(shown, ["1", "└─ 2", "   └─ 3"]);
        let parents: Vec<_> = rows.iter().map(|s| s.parent.as_deref()).collect();
        assert_eq!(parents, [None, Some("1"), Some("2")]);
        let places: Vec<_> = rows.iter().map(|s| s.place).collect();
        assert_eq!(places, [Place::Central, Place::Sub, Place::Sub]);
        assert_eq!(rows[0].context, Some((42, 200)));
        assert_eq!(rows[1].context, None);
        assert_eq!(rows[0].state, SessionState::Approval);
        let record = [&rows[0].device, &rows[0].dir, &rows[0].model, &rows[0].effort];
        assert_eq!(record, ["d", "f", "m", "e"]);
    }

    fn entry(number: &str, ended: &str) -> FinishedSession {
        FinishedSession {
            number: number.to_owned(),
            name: "old".to_owned(),
            at_ms: 5,
            details: node(number, None, Vec::new()).details,
            ended: ended.to_owned(),
        }
    }

    #[test]
    fn finished_and_outside_sessions_are_mapped() {
        let words = ["finished", "error", "dropped", "other word"];
        let page = Page::Sessions(vec![ProjectSessions {
            project: "p".to_owned(),
            active: Vec::new(),
            finished: words.iter().map(|word| entry(word, word)).collect(),
            outside: vec!["fix in f".to_owned()],
        }]);
        let rows = live(Ok(page), Ok(Done { seq: None })).0.sessions();
        assert_eq!(rows.len(), 5);
        let ended: Vec<_> = rows[..4].iter().filter_map(|s| s.ended.clone()).collect();
        let keys = [
            "sessions.ended_finished",
            "sessions.ended_error",
            "sessions.ended_dropped",
        ];
        let mut expected = keys.map(t).to_vec();
        assert!(keys.iter().zip(&expected).all(|(key, text)| key != text));
        expected.push("other word".to_owned());
        assert_eq!(ended, expected);
        let old = &rows[0];
        assert_eq!((old.id.as_str(), old.name.as_str()), ("finished", "old"));
        assert_eq!((old.state, old.parent.as_deref()), (SessionState::Done, Some("0")));
        assert_eq!((old.age.as_str(), old.context), ("", None));
        let outside = &rows[4];
        let named = (outside.id.as_str(), outside.name.as_str());
        assert_eq!(named, ("outside/p/0", "fix in f"));
        assert_eq!((outside.place, outside.project.as_deref()), (Place::Outside, Some("p")));
        assert_eq!((outside.device.as_str(), outside.context), ("", None));
        assert_eq!(outside.ended, None);
    }

    #[test]
    fn a_failed_query_gives_no_sessions() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert!(source.sessions().is_empty());
    }
}
