//! The too new dependency versions the owner accepted for a project, folded from the journal (R-110).

use kapel_journal::Recorded;
use serde_json::Value;

pub const ACCEPT: &str = "Accept these versions for this project";
pub const PICK_OLDER: &str = "Pick older versions";
pub const VARIABLE: &str = "KAPEL_ACCEPTED_DEPENDENCIES";

/// How the id of a dependency age item of `project` starts.
pub fn item_prefix(project: &str) -> String {
    format!("depage/{project}/")
}

/// The subject of an item: the age limit in days, then each `name@version`.
pub fn subject(days: u64, pairs: &[String]) -> String {
    format!("{days} {}", pairs.join(" "))
}

pub fn parse_subject(subject: &str) -> Option<(u64, Vec<String>)> {
    let mut words = subject.split_whitespace();
    let days = words.next()?.parse().ok()?;
    Some((days, words.map(str::to_owned).collect()))
}

/// The id and subject of each dependency age item of the project, in journal order.
pub fn items(events: &[Recorded], project: &str) -> Vec<(String, String)> {
    let prefix = item_prefix(project);
    let added = events.iter().map(Recorded::event);
    let added = added.filter(|e| e.kind == "inbox_item_added" && e.project == project);
    let read = added.filter_map(|e| {
        let data = e.data.as_ref()?;
        let text = |key: &str| data.get(key)?.as_str().map(str::to_owned);
        Some((text("id")?, text("subject")?))
    });
    read.filter(|(id, _)| id.starts_with(&prefix)).collect()
}

/// The id, subject and chosen option of each answered dependency age item of the project.
pub fn answers(events: &[Recorded], project: &str) -> Vec<(String, String, u64)> {
    let chosen = |id: &str| {
        let answered = events.iter().map(Recorded::event);
        let mut answered = answered.filter(|e| e.kind == "inbox_item_answered");
        answered.find_map(|e| {
            let data = e.data.as_ref()?;
            (data.get("item_id").and_then(Value::as_str) == Some(id)).then(|| data.get("choice")?.as_u64())?
        })
    };
    let items = items(events, project).into_iter();
    items
        .filter_map(|(id, subject)| chosen(&id).map(|choice| (id, subject, choice)))
        .collect()
}

fn safe(pair: &str) -> bool {
    let plain = |text: &str, more: &str| {
        !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || more.contains(c))
    };
    pair.rsplit_once('@')
        .is_some_and(|(name, version)| plain(name, "_.-@/") && plain(version, "_.+-"))
}

/// The accepted `name@version` pairs of the project that are safe to hand to a script.
pub fn accepted(events: &[Recorded], project: &str) -> Vec<String> {
    let answers = answers(events, project).into_iter();
    let yes = answers.filter(|(_, _, choice)| *choice == 0);
    let mut pairs: Vec<String> = yes
        .filter_map(|(_, subject, _)| parse_subject(&subject))
        .flat_map(|(_, pairs)| pairs)
        .filter(|pair| safe(pair))
        .collect();
    pairs.sort();
    pairs.dedup();
    pairs
}

/// The export of the accepted pairs for the check scripts; empty with none.
pub fn export(events: &[Recorded], project: &str) -> String {
    let pairs = accepted(events, project);
    if pairs.is_empty() {
        return String::new();
    }
    format!("export {VARIABLE}='{}'\n", pairs.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use serde_json::json;

    fn put(core: &mut Core, project: &str, kind: &str, data: Value) -> Result<(), Box<dyn std::error::Error>> {
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn only_safe_pairs_of_accepted_items_of_the_project_are_exported() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("depaccept", "fold")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let first = ["b@2.0", "@scope/a@1.0.0-rc.1", "x';rm@1", "y@$(id)", "noversion"].map(str::to_owned);
        let second = ["b@2.0".to_owned()];
        let refused = ["c@3.0".to_owned()];
        let open = ["d@4.0".to_owned()];
        let items = [
            ("p", "depage/p/1", subject(7, &first), Some(0)),
            ("p", "depage/p/2", subject(7, &second), Some(0)),
            ("p", "depage/p/3", subject(7, &refused), Some(1)),
            ("p", "depage/p/4", subject(7, &open), None),
            ("q", "depage/q/5", subject(7, &open), Some(0)),
            ("p", "other/p/6", subject(7, &open), Some(0)),
        ];
        assert_eq!(export(core.events_after(0), "p"), "");
        for (project, id, subject, choice) in items {
            put(
                &mut core,
                project,
                "inbox_item_added",
                json!({"id": id, "subject": subject}),
            )?;
            if let Some(choice) = choice {
                let data = json!({"item_id": id, "choice": choice});
                put(&mut core, "kapel", "inbox_item_answered", data)?;
            }
        }
        let want = "export KAPEL_ACCEPTED_DEPENDENCIES='@scope/a@1.0.0-rc.1 b@2.0'\n";
        assert_eq!(export(core.events_after(0), "p"), want);
        Ok(())
    }
}
