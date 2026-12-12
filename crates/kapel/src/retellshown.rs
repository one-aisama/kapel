//! Journals the retellings shown to the owner with the views of their requirements (R-111, R-023).

use crate::viewconfirmed::Snapshot;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_reqs::doc::{self, Heading};
use kapel_reqs::view;
use kapel_wire::word::words_from_events;
use kapel_word::{OwnerWord, Verdict, WordKind};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) const SHOWN: &str = "retelling_shown";

/// A retelling shown to the owner, read back from the journal.
struct Shown {
    target: String,
    sha: String,
    views: Vec<String>,
}

fn sha(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}

/// The event of a retelling shown to the owner: its target, the sha of the requirements and what was shown with it.
pub fn shown_event(project: &str, target: &str, requirements: &str, repo: &Path) -> Event {
    let mut data = json!(Snapshot::of(requirements, repo));
    data["target"] = target.into();
    data["requirements_sha256"] = sha(requirements).into();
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
        data: Some(data),
    }
}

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
fn latest<'a>(words: &'a [OwnerWord], project: &str, matches: impl Fn(&str) -> bool) -> Option<&'a OwnerWord> {
    let view = |w: &&OwnerWord| w.kind == WordKind::View && w.subject.project == project;
    words.iter().rev().filter(view).find(|w| matches(&w.subject.target))
}

/// The message that refuses the next retelling while the requirements are as they were when the owner said No or
/// chose an option.
pub fn unchanged_since_no(events: &[Recorded], project: &str, requirements: &str) -> Option<String> {
    let words = words_from_events(events);
    let all = shown(events, project);
    let word = |s: &Shown| latest(&words, project, |t| t == s.target);
    let at = all
        .iter()
        .rposition(|s| word(s).is_some_and(|w| w.verdict != Some(Verdict::Yes)))?;
    let yes_later = all[at + 1..]
        .iter()
        .any(|s| word(s).is_some_and(|w| w.verdict == Some(Verdict::Yes)));
    if yes_later || all[at].sha != sha(requirements) {
        return None;
    }
    let no = word(&all[at])?;
    let reason = no.reason.as_deref().unwrap_or(&no.text);
    Some(format!(
        "write the owner's answers into the requirements file before the next retelling: {reason}"
    ))
}

/// The `waiting` numbers without those the owner already answered: a yes on a retelling shown with the current
/// text of the view, or, after the latest baseline, a reasoned no on an earlier text of that number.
pub fn unanswered(events: &[Recorded], project: &str, requirements: &str, waiting: Vec<u16>) -> Vec<u16> {
    let words = words_from_events(events);
    let all = shown(events, project);
    let based = events
        .iter()
        .filter(|r| r.event().project == project && r.event().kind == "baseline_made");
    let based = based.map(Recorded::at_ms).max();
    let blocks = doc::parse(requirements);
    let current = |n: u16| {
        let block = blocks
            .iter()
            .find(|b| matches!(b.heading, Heading::Requirement { number, .. } if number == n));
        block.and_then(view::target)
    };
    let answered = |n: u16| {
        let Some(now) = current(n) else { return false };
        let yes =
            |s: &Shown| latest(&words, project, |t| t == s.target).is_some_and(|w| w.verdict == Some(Verdict::Yes));
        let prefix = format!("R-{n:03}@");
        let no = latest(&words, project, |t| t.starts_with(&prefix)).is_some_and(|w| {
            let reason = w.reason.as_deref().unwrap_or_default().trim();
            let given = !reason.is_empty() && !reason.eq_ignore_ascii_case("no");
            w.verdict == Some(Verdict::No) && given && w.subject.target != now && based.is_none_or(|b| w.at_ms > b)
        });
        no || all.iter().any(|s| s.views.contains(&now) && yes(s))
    };
    waiting.into_iter().filter(|n| !answered(*n)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_wire::word::word_event;
    use kapel_word::Subject;

    type R = Result<(), Box<dyn std::error::Error>>;

    const TEXT: &str = "### R-001 A\n- What: a\n- Check: c\n- Origin: owner's view\n";

    #[test]
    fn the_event_holds_the_target_the_sha_and_the_views() {
        let event = shown_event("p", "v1", TEXT, Path::new("absent"));
        let data = event.data.unwrap_or_default();
        let views: Vec<String> = doc::parse(TEXT).iter().filter_map(view::target).collect();
        assert_eq!(data["target"], "v1");
        assert_eq!(data["requirements_sha256"], sha(TEXT));
        assert_eq!(data["views"], json!(views));
        assert!(!views.is_empty());
        assert_eq!(event.who.role, Role::Program);
    }

    fn events(steps: &[(&str, Option<Verdict>)]) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let dir = TestDir::new("retellshown", &format!("events-{:?}", std::thread::current().id()))?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut out = Vec::new();
        for (target, verdict) in steps {
            out.push(
                core.record(shown_event("p", target, TEXT, Path::new("absent")))?
                    .clone(),
            );
            if let Some(v) = verdict {
                let subject = Subject {
                    project: "p".to_string(),
                    target: target.to_string(),
                };
                let reason = Some("too vague".to_string());
                let word = OwnerWord::new(WordKind::View, "view".into(), subject, 1, Some(*v), reason, None)
                    .map_err(|e| format!("{e:?}"))?;
                out.push(core.record(word_event(&word))?.clone());
            }
        }
        Ok(out)
    }

    #[test]
    fn the_message_stays_until_the_text_changes_or_a_yes_comes() -> R {
        let no = events(&[("v1", Some(Verdict::No))])?;
        let message = unchanged_since_no(&no, "p", TEXT).ok_or("message")?;
        assert!(message.ends_with("next retelling: too vague"));
        assert_eq!(unchanged_since_no(&no, "p", "### R-002 B\n"), None);
        assert_eq!(unchanged_since_no(&no, "q", TEXT), None);
        let yes = events(&[("v1", Some(Verdict::No)), ("v2", Some(Verdict::Yes))])?;
        assert_eq!(unchanged_since_no(&yes, "p", TEXT), None);
        let waiting = events(&[("v1", Some(Verdict::No)), ("v2", None)])?;
        assert!(unchanged_since_no(&waiting, "p", TEXT).is_some());
        assert_eq!(unchanged_since_no(&events(&[("v1", None)])?, "p", TEXT), None);
        Ok(())
    }

    #[test]
    fn a_yes_covers_the_texts_shown_with_it_and_a_reasoned_no_covers_a_rewrite() -> R {
        let later = "### R-001 A\n- What: b\n- Check: c\n- Origin: owner's view\n";
        let yes = events(&[("v1", Some(Verdict::Yes))])?;
        assert_eq!(unanswered(&yes, "p", TEXT, vec![1]), Vec::<u16>::new());
        assert_eq!(unanswered(&yes, "p", later, vec![1]), vec![1]);
        let now = doc::parse(TEXT).iter().find_map(view::target).ok_or("target")?;
        let same = events(&[(now.as_str(), Some(Verdict::No))])?;
        assert_eq!(unanswered(&same, "p", TEXT, vec![1]), vec![1]);
        let old = events(&[("R-001@old", Some(Verdict::No))])?;
        assert_eq!(unanswered(&old, "p", later, vec![1]), Vec::<u16>::new());
        Ok(())
    }

    #[test]
    fn a_no_without_a_reason_or_before_the_baseline_keeps_the_number_waiting() -> R {
        let later = "### R-001 A\n- What: b\n- Check: c\n- Origin: owner's view\n";
        let dir = TestDir::new("retellshown", "reasons")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let say = |core: &mut Core, target: &str, reason: Option<&str>| -> R {
            let subject = Subject {
                project: "p".to_string(),
                target: target.to_string(),
            };
            let reason = reason.map(str::to_string);
            let word = OwnerWord::new(
                WordKind::View,
                "view".into(),
                subject,
                1,
                Some(Verdict::No),
                reason,
                None,
            )
            .map_err(|e| format!("{e:?}"))?;
            core.record(word_event(&word))?;
            Ok(())
        };
        for reason in [Some("NO"), Some(" "), None] {
            say(&mut core, "R-001@old", reason)?;
            assert_eq!(unanswered(core.events_after(0), "p", later, vec![1]), vec![1]);
        }
        say(&mut core, "R-001@old", Some("too wide"))?;
        assert_eq!(unanswered(core.events_after(0), "p", later, vec![1]), Vec::<u16>::new());
        let based = Event {
            kind: "baseline_made".into(),
            ..shown_event("p", "v1", TEXT, Path::new("absent"))
        };
        core.record(based)?;
        assert_eq!(unanswered(core.events_after(0), "p", later, vec![1]), vec![1]);
        Ok(())
    }
}
