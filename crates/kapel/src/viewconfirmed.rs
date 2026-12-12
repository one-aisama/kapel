//! The recovered view the owner confirmed, what differs from it now and the one question about that (R-111).

use crate::projectfiles::{load_project_or, read_local};
use crate::retellshown;
use kapel_core::core::Core;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use kapel_project::retelling::Retelling;
use kapel_project::steplog::step_event;
use kapel_project::template::Step;
use kapel_reqs::doc::{self, Heading};
use kapel_reqs::recovered::{Recovered, check, parse};
use kapel_reqs::view::{self, Origin};
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_wire::planrebuild::from_journal;
use kapel_wire::word::words_from_events;
use kapel_word::{InboxItem, OwnerWord, Verdict, WordKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

pub(crate) const NO_WORD: &str = "no word of the owner on the recovered view";
const ITEM_SHOWN: &str = "view_shown";
const TITLE: &str = "Recovered requirements: is this how you see it?";
const SUBJECT: &str = "recovered@";

/// What the owner was shown: every view target, the requirements of the owner's view and the recovered entries.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    views: Vec<String>,
    #[serde(default)]
    owner_views: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovered: Option<BTreeMap<String, String>>,
    /// The requirement each recovered entry names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    links: BTreeMap<String, String>,
}

impl Snapshot {
    pub(crate) fn of(requirements: &str, repo: &Path) -> Self {
        let recovered = std::fs::read_to_string(repo.join(".kapel/recovered.toml"))
            .ok()
            .and_then(|text| parse(&text).ok());
        Self {
            views: doc::parse(requirements).iter().filter_map(view::target).collect(),
            owner_views: owner_views(requirements).map(|(id, _, text)| (id, text)).collect(),
            links: recovered.as_deref().map(links).unwrap_or_default(),
            recovered: recovered.as_deref().map(entries),
        }
    }
}

fn entries(items: &[Recovered]) -> BTreeMap<String, String> {
    items.iter().map(|item| (item.id.clone(), item.text.clone())).collect()
}

fn links(items: &[Recovered]) -> BTreeMap<String, String> {
    let named = items
        .iter()
        .filter_map(|item| Some((item.id.clone(), item.requirement.clone()?)));
    named.collect()
}

/// The id, view target and title with What of each requirement of the owner's view.
fn owner_views(requirements: &str) -> impl Iterator<Item = (String, String, String)> {
    doc::parse(requirements).into_iter().filter_map(|block| {
        let Heading::Requirement { number, name } = &block.heading else {
            return None;
        };
        if Origin::of(block.origin.as_deref()?)? != Origin::View {
            return None;
        }
        let text = format!("{name}: {}", block.what.as_deref().unwrap_or_default());
        Some((format!("R-{number:03}"), view::target(&block)?, text))
    })
}

/// The target of the latest yes that still stands on a snapshot with recovered entries, and that snapshot.
fn confirmed(events: &[Recorded], project: &str) -> Option<(String, Snapshot)> {
    let mut shown: HashMap<&str, &serde_json::Value> = HashMap::new();
    let mut said: Vec<(String, &serde_json::Value)> = Vec::new();
    for recorded in events {
        let event = recorded.event();
        if event.project == project
            && (event.kind == retellshown::SHOWN || event.kind == ITEM_SHOWN)
            && let Some(data) = event.data.as_ref()
            && let Some(target) = data["target"].as_str()
        {
            shown.insert(target, data);
        }
        for word in words_from_events(std::slice::from_ref(recorded)) {
            if word.kind != WordKind::View || word.subject.project != project {
                continue;
            }
            said.retain(|(target, _)| *target != word.subject.target);
            if word.verdict == Some(Verdict::Yes)
                && let Some(data) = shown.get(word.subject.target.as_str())
                && data.get("recovered").is_some()
            {
                said.push((word.subject.target, data));
            }
        }
    }
    let (target, data) = said.pop()?;
    Some((target, Snapshot::deserialize(data).ok()?))
}

fn line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One line per difference; the entries of changed requirements of the owner's view are asked on their own.
fn differences(seen: &Snapshot, requirements: &str, items: &[Recovered]) -> Vec<String> {
    let current: Vec<_> = owner_views(requirements).collect();
    let changed: BTreeSet<&String> = current
        .iter()
        .filter(|(_, target, _)| !seen.views.contains(target))
        .map(|(id, _, _)| id)
        .collect();
    let (now, named) = (entries(items), links(items));
    let asked_with = |id: &String| {
        let mut of = seen.links.get(id).into_iter().chain(named.get(id));
        of.any(|requirement| changed.contains(requirement))
    };
    let none = BTreeMap::new();
    let before = seen.recovered.as_ref().unwrap_or(&none);
    let ids: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    let mut lines: Vec<String> = ids
        .into_iter()
        .filter(|id| !asked_with(id))
        .filter_map(|id| match (before.get(id), now.get(id)) {
            (Some(old), Some(new)) if old != new => Some(format!("changed {id}: {} => {}", line(old), line(new))),
            (None, Some(new)) => Some(format!("added {id}: {}", line(new))),
            (Some(old), None) => Some(format!("removed {id}: {}", line(old))),
            _ => None,
        })
        .collect();
    let gone = seen
        .owner_views
        .iter()
        .filter(|(id, _)| current.iter().all(|(now, _, _)| now != *id));
    lines.extend(gone.map(|(id, text)| format!("removed requirement {id}: {}", line(text))));
    lines
}

/// The question that would give the missing word.
struct Ask {
    subject: String,
    title: String,
}

struct Refusal {
    why: String,
    ask: Option<Ask>,
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Self { why, ask: None }
    }
}

fn latest<'a>(words: &'a [OwnerWord], project: &str, target: &str) -> Option<&'a OwnerWord> {
    words
        .iter()
        .rev()
        .find(|word| word.kind == WordKind::View && word.subject.project == project && word.subject.target == target)
}

fn judge(events: &[Recorded], project: &str, repo: &Path) -> Result<(), Refusal> {
    let existing = registry(events)
        .iter()
        .any(|found| found.card.name == project && found.card.kind == ProjectKind::Existing);
    if !existing {
        return Ok(());
    }
    let text = std::fs::read_to_string(repo.join(".kapel/recovered.toml"))
        .map_err(|error| format!("the recovered requirements .kapel/recovered.toml: {error}"))?;
    let items = parse(&text)?;
    let problems = check(&items);
    if !problems.is_empty() {
        return Err(format!("the recovered requirements have problems: {}", problems.join("; ")).into());
    }
    let target = format!("{SUBJECT}{:x}", Sha256::digest(&text));
    let words = words_from_events(events);
    let ask = match confirmed(events, project) {
        Some((base, seen)) => {
            let path = repo.join(read_local(repo)?.1.requirements);
            let requirements =
                std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            let lines = differences(&seen, &requirements, &items).join("\n");
            if lines.is_empty() {
                return Ok(());
            }
            let change = Sha256::digest(format!("{base}\n{lines}"));
            Ask {
                subject: format!("{target}/{change:x}"),
                title: format!("{TITLE}\n{lines}"),
            }
        }
        None => {
            let accepted =
                |target: &str| latest(&words, project, target).is_some_and(|word| word.verdict != Some(Verdict::No));
            // Before anything was shown with the entries, the yes on the retelling is the word on them.
            let retold = || {
                std::fs::read_to_string(repo.join(".kapel/template/retelling.toml"))
                    .ok()
                    .and_then(|text| toml::from_str::<Retelling>(&text).ok())
                    .is_some_and(|retelling| accepted(&retelling.target()))
            };
            if accepted(&target) || retold() {
                return Ok(());
            }
            Ask {
                subject: target.clone(),
                title: TITLE.to_string(),
            }
        }
    };
    let no = latest(&words, project, &ask.subject).filter(|word| word.verdict == Some(Verdict::No));
    let reason = no.map_or_else(String::new, |word| {
        format!(": the owner said no: {}", word.reason.as_deref().unwrap_or(&word.text))
    });
    Err(Refusal {
        why: format!("{NO_WORD} {target}{reason}"),
        ask: Some(ask),
    })
}

/// The target `recovered@<sha>` of the recovered requirements file of `repo`, when it can be read.
pub fn recovered_target(repo: &Path) -> Option<String> {
    let text = std::fs::read_to_string(repo.join(".kapel/recovered.toml")).ok()?;
    Some(format!("{SUBJECT}{:x}", Sha256::digest(text)))
}

/// For a project of kind Existing: the recovered requirements file must be sound and be the view the owner
/// confirmed, apart from the changed requirements the owner answers one by one; other projects pass (R-111).
pub fn recovered_view_word(events: &[Recorded], project: &str, repo: &Path) -> Result<(), String> {
    judge(events, project, repo).map_err(|refusal| refusal.why)
}

/// Raises the question on the recovered view when its word is missing and it was not asked about this change;
/// tells whether such a question is open now.
pub(crate) fn raise_recovered(core: &mut Core, project_dir: &Path) -> Result<bool, String> {
    let events = core.events_after(0);
    let files = load_project_or(project_dir, |name| from_journal(events, name))?;
    let project = files.file.name.as_str();
    let Err(Refusal { ask: Some(ask), .. }) = judge(events, project, &files.repo) else {
        return Ok(false);
    };
    let waiting = waiting_from_events(events);
    let open: Vec<(&str, &str)> = events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.kind == "inbox_item_added" && event.project == project)
        .filter_map(|event| {
            let data = |key: &str| event.data.as_ref()?.get(key)?.as_str();
            let (id, subject) = (data("id")?, data("subject")?);
            let open = waiting.iter().any(|w| w.project == project && w.id == id);
            (open && subject.starts_with(SUBJECT)).then_some((id, subject))
        })
        .collect();
    if open.iter().any(|(_, subject)| *subject == ask.subject) {
        return Ok(true);
    }
    if latest(&words_from_events(events), project, &ask.subject).is_some() {
        return Ok(false);
    }
    let stale: Vec<String> = open.iter().map(|(id, _)| id.to_string()).collect();
    let id = format!("step/{project}/{}", events.last().map_or(0, |r| r.event().seq) + 1);
    let options = vec!["Yes".into(), "No".into()];
    let item =
        InboxItem::question(&id, project, &ask.title, &ask.subject, options, 0, None).map_err(|e| format!("{e:?}"))?;
    let shown = item_shown(project, &ask.subject, &Snapshot::of(&files.requirements, &files.repo))?;
    for id in stale {
        record_withdrawal(core, project, &id, "the recovered view changed").map_err(|e| format!("{e:?}"))?;
    }
    record_item(core, &item).map_err(|e| format!("{e:?}"))?;
    core.record(shown).map_err(|e| format!("{e:?}"))?;
    Ok(true)
}

fn item_shown(project: &str, target: &str, snapshot: &Snapshot) -> Result<Event, String> {
    let mut data = serde_json::to_value(snapshot).map_err(|e| e.to_string())?;
    data["target"] = target.into();
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    Ok(Event {
        kind: ITEM_SHOWN.into(),
        data: Some(data),
        ..step_event(project, Step::BaseVersion, who)
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
