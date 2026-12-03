//! The live Sessions page: the active sessions of the link as session rows (R-126).

use kapel_link::{ContextUse, Page, Query, SessionNode};

use super::Live;
use crate::data::sessions::{Place, SessionInfo, SessionState, SessionsSource};

/// The context in thousands of tokens.
fn thousands(context: ContextUse) -> Option<(u32, u32)> {
    let part = |tokens: u64| u32::try_from(tokens / 1000).ok();
    Some((part(context.used)?, part(context.available)?))
}

/// Adds an active session and all under it. The parent is the node above in the tree: a root
/// is central and has none, even when its record names a finished one.
fn add_node(node: SessionNode, project: &str, parent: Option<&str>, out: &mut Vec<SessionInfo>) {
    let state = match node.state {
        kapel_link::SessionState::NeedsOwner => SessionState::Approval,
        kapel_link::SessionState::Working => SessionState::Active,
        kapel_link::SessionState::Waiting => SessionState::Waiting,
        kapel_link::SessionState::Finished => SessionState::Done,
    };
    let id = node.number.clone();
    out.push(SessionInfo {
        id: node.number,
        name: node.name,
        project: Some(project.to_owned()),
        place: if parent.is_some() { Place::Sub } else { Place::Central },
        parent: parent.map(str::to_owned),
        device: node.details.device,
        dir: node.details.folder,
        // The age stays empty, and the link carries no connection.
        age: String::new(),
        state,
        model: node.details.model,
        effort: node.details.effort,
        connection: String::new(),
        context: node.context.and_then(thousands),
        ended: None,
    });
    for child in node.children {
        add_node(child, project, Some(&id), out);
    }
}

impl SessionsSource for Live {
    fn sessions(&self) -> Vec<SessionInfo> {
        let mut out = Vec::new();
        if let Some(Page::Sessions(projects)) = self.page(&Query::Sessions) {
            for sessions in projects {
                for node in sessions.active {
                    add_node(node, &sessions.project, None, &mut out);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::projects::SessionDetails;
    use kapel_link::{Done, LinkError, ProjectSessions};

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

    #[test]
    fn a_failed_query_gives_no_sessions() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert!(source.sessions().is_empty());
    }
}
