//! The owner item of a dependency-age red at the Skeleton step and what its answers do (R-110, R-125).

use std::collections::HashMap;

use kapel_core::core::Core;
use kapel_journal::{Recorded, Who};
use kapel_model::Role;
use kapel_sessions::NewEvent;
use kapel_wire::depaccept::{self, ACCEPT, PICK_OLDER};
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;

use crate::recover::program_event;
use crate::skeletonrun::RedOutput;
use crate::stepmail::{Creation, owner_words};

const RED: &str = "dependency_age_red";
const TOLD: &str = "dependency_age_told";

/// What a refused Skeleton step found to be too new.
pub(crate) struct AgeRed {
    days: u64,
    pairs: Vec<String>,
    /// Nothing but the dependency age is red.
    pub(crate) only: bool,
}

/// The pair and age limit of an age finding.
fn too_new(line: &str) -> Option<(String, u64)> {
    let (_, what) = line.strip_prefix("finding: ")?.rsplit_once(" | ")?;
    match what.split(' ').collect::<Vec<_>>()[..] {
        [name, version, "is", "newer", "than", days, "days"] => Some((format!("{name}@{version}"), days.parse().ok()?)),
        _ => None,
    }
}

/// The journal event of the too new dependencies among the red outputs of the `failed` checks, if there are any.
pub(crate) fn found(project: &str, outputs: &[RedOutput], failed: &[String], parts_red: bool) -> Option<NewEvent> {
    let (mut days, mut pairs) = (0, Vec::new());
    let mut only = !parts_red;
    for id in failed {
        let output = outputs.iter().find(|output| output.check.as_ref() == Some(id));
        let findings = output.into_iter().flat_map(|output| output.output.lines());
        let findings: Vec<_> = findings.filter(|line| line.starts_with("finding:")).collect();
        let aged: Vec<_> = findings.iter().filter_map(|line| too_new(line)).collect();
        only &= !aged.is_empty() && aged.len() == findings.len();
        for (pair, limit) in aged {
            days = limit;
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
    }
    if pairs.is_empty() {
        return None;
    }
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    Some(NewEvent {
        kind: RED.into(),
        project: project.into(),
        who,
        device: String::new(),
        package_version: None,
        data: json!({"days": days, "pairs": pairs, "only": only}),
    })
}

/// The too new dependencies that the events of an attempt name.
pub(crate) fn read(journal: &[NewEvent]) -> Option<AgeRed> {
    let data = &journal.iter().find(|event| event.kind == RED)?.data;
    let pairs = data["pairs"].as_array()?.iter();
    Some(AgeRed {
        days: data["days"].as_u64()?,
        pairs: pairs.filter_map(|pair| pair.as_str().map(str::to_owned)).collect(),
        only: data["only"].as_bool()?,
    })
}

fn listed(pairs: &[String]) -> impl Iterator<Item = String> {
    pairs.iter().map(|pair| match pair.rsplit_once('@') {
        Some((name, version)) => format!("{name} {version}"),
        None => pair.clone(),
    })
}

/// The ids and subjects of the items of the project that still wait.
fn open(events: &[Recorded], project: &str) -> Vec<(String, String)> {
    let waiting = waiting_from_events(events);
    let mut items = depaccept::items(events, project);
    items.retain(|(id, _)| waiting.iter().any(|item| &item.id == id));
    items
}

fn withdraw(core: &mut Core, project: &str, reason: &str) {
    for (id, _) in open(core.events_after(0), project) {
        if let Err(error) = record_withdrawal(core, project, &id, reason) {
            eprintln!("kapel: a dependency age item is not withdrawn: {error}");
        }
    }
}

/// Raises the item of these dependencies unless it already waits; an item with another list is withdrawn.
pub(crate) fn raise(core: &mut Core, project: &str, age: &AgeRed) {
    let subject = depaccept::subject(age.days, &age.pairs);
    if open(core.events_after(0), project).iter().any(|(_, s)| *s == subject) {
        return;
    }
    withdraw(core, project, "the list of too new dependencies changed");
    let list: Vec<String> = listed(&age.pairs).collect();
    let title = format!(
        "Dependencies of the Skeleton step are newer than {} days:\n{}",
        age.days,
        list.join("\n")
    );
    let raised = core.next_seq().map_err(|error| format!("{error:?}")).and_then(|seq| {
        let id = format!("{}{seq}", depaccept::item_prefix(project));
        let mut item = InboxItem::new(&id, project, InboxKind::SecurityLoosening, &title, &subject)
            .map_err(|error| format!("{error:?}"))?;
        item.options = vec![ACCEPT.into(), PICK_OLDER.into()];
        item.recommended = Some(1);
        record_item(core, &item).map_err(|error| error.to_string())
    });
    if let Err(error) = raised {
        eprintln!("kapel: cannot ask the owner about the dependency age: {error}");
    }
}

/// Tells the creation session once of each item the owner answered with older versions.
pub(crate) fn answered(core: &mut Core, project: &str, sessions: &mut HashMap<String, Creation>) {
    let events = core.events_after(0);
    let told = |id: &str| {
        let told = events.iter().map(Recorded::event).filter(|e| e.kind == TOLD);
        let mut told = told.filter_map(|e| e.data.as_ref()?.get("item")?.as_str());
        told.any(|item| item == id)
    };
    let older = depaccept::answers(events, project).into_iter();
    let older: Vec<_> = older
        .filter(|(id, _, choice)| *choice == 1 && !told(id))
        .filter_map(|(id, subject, _)| Some((id, depaccept::parse_subject(&subject)?)))
        .collect();
    if older.is_empty() {
        return;
    }
    let words = owner_words(project, events);
    let newest = |number: &&String| number.rsplit('-').next().and_then(|seq| seq.parse::<u64>().ok());
    let Some(number) = sessions.keys().max_by_key(newest).cloned() else {
        return;
    };
    for (id, (days, pairs)) in older {
        let Some(session) = sessions.get_mut(&number) else {
            return;
        };
        let list: Vec<String> = listed(&pairs).collect();
        session.outbox.push(format!(
            "The owner asks for older versions of these dependencies, newer than {days} days now: {}. \
             Pin versions at least {days} days old in the project's dependency list and end your turn; \
             the Skeleton step is then tried again.",
            list.join(", ")
        ));
        session.words = words;
        if let Some(refused) = &mut session.refused {
            refused.2 = words;
        }
        let mut event = program_event(project, TOLD, None);
        event.data = Some(json!({"item": id}));
        if let Err(error) = core.record(event) {
            eprintln!("kapel: an event is not recorded: {error}");
        }
    }
}

/// Withdraws the waiting items once the Skeleton step is done.
pub(crate) fn withdraw_passed(core: &mut Core, project: &str) {
    let mut events = core.events_after(0).iter().map(Recorded::event);
    let passed = events.any(|e| {
        e.kind == "project_step_done"
            && e.project == project
            && e.data.as_ref().is_some_and(|data| data["step"] == "skeleton")
    });
    if passed {
        withdraw(core, project, "the Skeleton step is done");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
