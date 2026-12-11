//! Journals the retellings shown to the owner with the views of their requirements (R-111, R-023).

use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_reqs::{doc, view};
use kapel_word::{OwnerWord, WordKind};
use serde_json::json;
use sha2::{Digest, Sha256};

const SHOWN: &str = "retelling_shown";

/// A retelling shown to the owner, read back from the journal.
#[allow(dead_code, reason = "read by the parts that follow this one")]
struct Shown {
    target: String,
    sha: String,
    views: Vec<String>,
}

fn sha(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}

/// The event of a retelling shown to the owner: its target, the sha of the requirements and their view targets.
#[allow(dead_code, reason = "called by the parts that follow this one")]
pub fn shown_event(project: &str, target: &str, requirements: &str) -> Event {
    let views: Vec<String> = doc::parse(requirements).iter().filter_map(view::target).collect();
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    Event {
        seq: 0,
        kind: SHOWN.to_string(),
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
        data: Some(json!({"target": target, "requirements_sha256": sha(requirements), "views": views})),
    }
}

#[allow(dead_code, reason = "read by the parts that follow this one")]
fn shown(events: &[Recorded], project: &str) -> Vec<Shown> {
    let mine = events.iter().map(Recorded::event);
    let mine = mine.filter(|e| e.project == project && e.kind == SHOWN);
    let read = |e: &Event| {
        let data = e.data.as_ref()?;
        let text = |key: &str| Some(data.get(key)?.as_str()?.to_string());
        let views = data.get("views")?.as_array()?;
        Some(Shown {
            target: text("target")?,
            sha: text("requirements_sha256")?,
            views: views.iter().filter_map(|v| Some(v.as_str()?.to_string())).collect(),
        })
    };
    mine.filter_map(read).collect()
}

/// The latest View word of the project on a target that `matches`.
#[allow(dead_code, reason = "read by the parts that follow this one")]
fn latest<'a>(words: &'a [OwnerWord], project: &str, matches: impl Fn(&str) -> bool) -> Option<&'a OwnerWord> {
    let view = |w: &&OwnerWord| w.kind == WordKind::View && w.subject.project == project;
    words.iter().rev().filter(view).find(|w| matches(&w.subject.target))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "### R-001 A\n- What: a\n- Check: c\n- Origin: owner's view\n";

    #[test]
    fn the_event_holds_the_target_the_sha_and_the_views() {
        let event = shown_event("p", "v1", TEXT);
        let data = event.data.unwrap_or_default();
        let views: Vec<String> = doc::parse(TEXT).iter().filter_map(view::target).collect();
        assert_eq!(data["target"], "v1");
        assert_eq!(data["requirements_sha256"], sha(TEXT));
        assert_eq!(data["views"], json!(views));
        assert!(!views.is_empty());
        assert_eq!(event.who.role, Role::Program);
    }
}
