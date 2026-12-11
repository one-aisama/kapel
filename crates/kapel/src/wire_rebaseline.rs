//! A new baseline of changed requirements: form check, fresh review, then the baseline_made event (R-028, R-046).

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::basereviewrounds::rebaseline_failed_rounds;
use crate::projectfiles::load_project_or;
use crate::retellshown;
use crate::reviewevents::review_events;
use crate::wire_basereview::{
    ask_reviewer, rebaseline_ask, recovered_target, recovered_view_word, requirements_ask, review_record_on,
};
use crate::wire_steps::{StepEnv, form_report, rebaseline_accepted, set_baseline_tag};
use kapel_core::core::Core;
use kapel_gate::mark::Fingerprint;
use kapel_gate::review::{ReviewerFacts, Verdict};
use kapel_journal::{Event, Recorded, Who};
use kapel_project::baselinelog;
use kapel_reqs::baseline::History;
use kapel_reqs::doc::{self, Heading};
use kapel_reqs::view;
use kapel_sessions::NewEvent;
use kapel_wire::inbox::{record_item, waiting_from_events};
use kapel_wire::planrebuild::from_journal;
use kapel_wire::reqtopics::uncovered_topics;
use kapel_wire::viewchange::view_record;
use kapel_wire::word::words_from_events;
use kapel_word::{InboxItem, WordKind};
use sha2::{Digest, Sha256};

/// Raises a Yes/No question on each waiting View record, unless one was raised on its target, open or answered.
pub(crate) fn raise_waiting(core: &mut Core, project: &str, requirements: &str, waiting: &[u16]) -> Result<(), String> {
    for block in doc::parse(requirements) {
        let Heading::Requirement { number, name } = &block.heading else {
            continue;
        };
        let Some(target) = view::target(&block).filter(|_| waiting.contains(number)) else {
            continue;
        };
        let events = core.events_after(0);
        let raised = events.iter().map(Recorded::event).any(|event| {
            let subject = event.data.as_ref().and_then(|d| d.get("subject")?.as_str());
            event.kind == "inbox_item_added" && event.project == project && subject == Some(target.as_str())
        });
        if raised {
            continue;
        }
        let id = format!("step/{project}/{}", events.last().map_or(0, |r| r.event().seq) + 1);
        let what = block.what.as_deref().unwrap_or_default();
        let check = block.check.as_deref().unwrap_or_default();
        let title = format!("R-{number:03} {name}: is this how you see it?\n{what}\n{check}");
        let options = vec!["Yes".into(), "No".into()];
        let item =
            InboxItem::question(&id, project, &title, &target, options, 0, None).map_err(|e| format!("{e:?}"))?;
        record_item(core, &item).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

/// Raises the Yes/No question on the recovered view `target`, unless one is open on it.
fn raise_recovered(core: &mut Core, project: &str, target: &str) -> Result<(), String> {
    let events = core.events_after(0);
    let open = waiting_from_events(events);
    let raised = events.iter().map(Recorded::event).any(|event| {
        let data = |key: &str| event.data.as_ref()?.get(key)?.as_str();
        event.kind == "inbox_item_added"
            && data("subject") == Some(target)
            && open
                .iter()
                .any(|w| w.project == project && data("id") == Some(w.id.as_str()))
    });
    if raised {
        return Ok(());
    }
    let id = format!("step/{project}/{}", events.last().map_or(0, |r| r.event().seq) + 1);
    let title = "Recovered requirements: is this how you see it?";
    let options = vec!["Yes".into(), "No".into()];
    let item = InboxItem::question(&id, project, title, target, options, 0, None).map_err(|e| format!("{e:?}"))?;
    record_item(core, &item).map_err(|e| format!("{e:?}"))
}

/// The View records without the owner's yes: the numbers with no View word on their current text,
/// and for each of the others its name with the owner's reason.
pub(crate) fn view_waiting(events: &[Recorded], project: &str, requirements: &str) -> (Vec<u16>, Vec<String>) {
    let words = words_from_events(events);
    let waiting = view::waiting(requirements, project, &words);
    let waiting = retellshown::unanswered(events, project, requirements, waiting);
    let (mut unasked, mut refused) = (Vec::new(), Vec::new());
    for block in doc::parse(requirements) {
        let Heading::Requirement { number, .. } = block.heading else {
            continue;
        };
        let Some(target) = view::target(&block).filter(|_| waiting.contains(&number)) else {
            continue;
        };
        let said = words.iter().rev().find(|word| {
            word.kind == WordKind::View && word.subject.project == project && word.subject.target == target
        });
        match said {
            Some(word) => {
                let reason = word.reason.as_deref().unwrap_or(&word.text);
                refused.push(format!("R-{number:03}: the owner said no: {reason}"));
            }
            None => unasked.push(number),
        }
    }
    (unasked, refused)
}

/// The output of `git` run in `repo`, when it succeeds.
fn git_text(repo: &Path, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .ok()?;
    output.status.success().then(|| String::from_utf8(output.stdout).ok())?
}

/// The requirements text the latest baseline passed: the file at its tag, or else at the newest revision with its sha.
fn last_reviewed(repo: &Path, file: &str, entry: &baselinelog::Entry) -> Option<String> {
    let show = |rev: &str| git_text(repo, &["show", &format!("{rev}:{file}")]);
    show(&format!("requirements-v{}", entry.number)).or_else(|| text_of_sha(repo, file, &entry.sha))
}

/// The newest revision of `file` whose text has the sha.
fn text_of_sha(repo: &Path, file: &str, sha: &str) -> Option<String> {
    let revs = git_text(repo, &["log", "--format=%H", "--", file])?;
    revs.lines().find_map(|rev| {
        git_text(repo, &["show", &format!("{rev}:{file}")]).filter(|text| format!("{:x}", Sha256::digest(text)) == sha)
    })
}

/// The refusals of the project since its latest baseline, oldest first: the review text and the refused text
/// (kept in the event, or else read from the repository by the refused sha).
fn refusals(events: &[Recorded], project: &str, repo: &Path, file: &str) -> Vec<(String, Option<String>)> {
    let mut found: Vec<(String, Option<String>)> = Vec::new();
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let Some(data) = event.data.as_ref() else { continue };
        if event.kind == "baseline_made" {
            found.clear();
        } else if event.kind == "rebaseline_refused" {
            let text = |key: &str| data.get(key).and_then(|v| v.as_str()).map(str::to_string);
            let old = text("requirements").or_else(|| text_of_sha(repo, file, &text("requirements_sha256")?));
            found.push((text("review").unwrap_or_default(), old));
        }
    }
    found
}

/// A made baseline: the baseline_made event and the events of the review session that passed it.
pub struct Made {
    pub event: Event,
    pub review: Vec<NewEvent>,
}

/// Why no baseline was made.
pub enum Stop {
    /// View records without the owner's yes on their current text.
    Waiting(Vec<u16>),
    Refused(String),
}

/// The owner's words and retelling of each view of the project whose retelling has the owner's latest yes.
fn confirmed_views(events: &[Recorded], project: &str) -> Vec<(String, String)> {
    let words = words_from_events(events);
    let mut seen = Vec::new();
    let recorded = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.project == project && e.kind == "view_recorded");
    for id in recorded.filter_map(|e| e.data.as_ref()?["id"].as_str()) {
        let Some(record) = view_record(events, project, id) else {
            continue;
        };
        let target = record.target();
        let latest = words
            .iter()
            .rev()
            .find(|w| w.kind == WordKind::View && w.subject.project == project && w.subject.target == target);
        if latest.is_some_and(|w| w.verdict == Some(kapel_word::Verdict::Yes)) {
            seen.push((record.text().to_string(), record.retelling().to_string()));
        }
    }
    seen
}

/// Checks the changed requirements, reviews them and builds the baseline_made event; the core is not touched.
pub fn make_rebaseline(
    project_dir: &Path,
    events: &[Recorded],
    who: Who,
    what: &str,
    why: &str,
    env: &StepEnv,
) -> Result<Made, Stop> {
    let files = load_project_or(project_dir, |name| from_journal(events, name)).map_err(Stop::Refused)?;
    let project = files.file.name.as_str();
    let refused = |error: String| Stop::Refused(format!("re-baseline refused: {error}"));
    let report = form_report(events, project, &files.repo, &files.requirements).map_err(refused)?;
    if report.exit_code() != 0 {
        return Err(refused(format!("the form check is red\n{report}")));
    }
    recovered_view_word(events, project, &files.repo).map_err(refused)?;
    let uncovered =
        uncovered_topics(events, project, &files.requirements).map_err(|error| refused(error.to_string()))?;
    if let Some(topic) = uncovered.first() {
        return Err(refused(format!(
            "no requirement names the topic {topic} and no line says it is not relevant"
        )));
    }
    let sha = format!("{:x}", Sha256::digest(&files.requirements));
    let entries = baselinelog::entries(project, events);
    if entries.last().is_some_and(|entry| entry.sha == sha) {
        return Err(refused("the requirements are unchanged".into()));
    }
    let waiting = view::waiting(&files.requirements, project, &words_from_events(events));
    let waiting = retellshown::unanswered(events, project, &files.requirements, waiting);
    if !waiting.is_empty() {
        return Err(Stop::Waiting(waiting));
    }
    let role = &files.file.roles.reviewer;
    let reviewer_session = crate::sessionnumbers::next_name("review", events);
    let (passed, review, review_events) = if rebaseline_accepted(events, project, &sha) {
        let failed = rebaseline_failed_rounds(events, project);
        (
            true,
            format!("accepted by the owner after {failed} refused rounds"),
            Vec::new(),
        )
    } else {
        let reviewer = (role.model.as_str(), role.effort);
        let record = review_record_on(&files.repo, &reviewer_session, project, reviewer, events).map_err(refused)?;
        let ask = match entries
            .last()
            .and_then(|entry| last_reviewed(&files.repo, &files.file.requirements, entry))
        {
            Some(old) => {
                let refused = refusals(events, project, &files.repo, &files.file.requirements);
                rebaseline_ask(&old, &files.requirements, &confirmed_views(events, project), &refused)
            }
            None => requirements_ask(&files.requirements),
        };
        let (passed, review) = ask_reviewer(&env.claude, &record, events, &ask, env.review_timeout).map_err(refused)?;
        let review_events = review_events(project, &record, passed, &review);
        (passed, review, review_events)
    };
    let kept: Vec<_> = entries
        .iter()
        .map(|entry| (Fingerprint::of(&entry.sha, "1"), entry.what.clone(), entry.why.clone()))
        .collect();
    let facts = ReviewerFacts {
        reviewer_session,
        executor_session: who.session.clone().unwrap_or_default(),
        reviewer_started_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX)),
        commit_at: events.iter().map(Recorded::at_ms).max().unwrap_or(0),
        history_items: 0,
    };
    let commit = Fingerprint::of(&sha, "1");
    let verdict =
        Verdict::record(&facts, commit.clone(), passed, &review).map_err(|error| refused(format!("{error:?}")))?;
    History::from_entries(&kept)
        .make(&files.requirements, &verdict, &commit, what, why)
        .map_err(|error| refused(format!("{error:?}: {review}")))?;
    let event =
        baselinelog::event(project, who, events, &sha, what, why).map_err(|error| refused(format!("{error:?}")))?;
    Ok(Made {
        event,
        review: review_events,
    })
}

/// Makes the baseline and records its review session through the core; gives the baseline_made event for the caller to append.
/// A View record without the owner's yes on its current text refuses it and raises a question; a refusal changes nothing else.
pub fn record_rebaseline(
    project_dir: &Path,
    core: &mut Core,
    who: Who,
    what: &str,
    why: &str,
    env: &StepEnv,
) -> Result<Event, String> {
    let events = core.events_after(0).to_vec();
    match make_rebaseline(project_dir, &events, who, what, why, env) {
        Ok(made) => {
            for event in made.review {
                let seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
                core.append(event.into_event(seq)).map_err(|e| format!("{e:?}"))?;
            }
            let number = made.event.data.as_ref().and_then(|d| d["number"].as_u64());
            let files = load_project_or(project_dir, |name| from_journal(&events, name))?;
            if let Some(number) = number
                && let Err(error) = set_baseline_tag(&files.repo, number as usize)
            {
                eprintln!("baseline {number} not tagged: {error}");
            }
            Ok(made.event)
        }
        Err(Stop::Refused(text)) => {
            if text.contains("no word of the owner on the recovered view") {
                let files = load_project_or(project_dir, |name| from_journal(&events, name))?;
                if let Some(target) = recovered_target(&files.repo) {
                    raise_recovered(core, &files.file.name, &target)?;
                }
            }
            Err(text)
        }
        Err(Stop::Waiting(waiting)) => {
            let files = load_project_or(project_dir, |name| from_journal(&events, name))?;
            raise_waiting(core, &files.file.name, &files.requirements, &waiting)?;
            let names: Vec<_> = waiting.iter().map(|number| format!("R-{number:03}")).collect();
            Err(format!(
                "re-baseline refused: no yes of the owner on the view: {}",
                names.join(", ")
            ))
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use super::*;
    use crate::wire_register::register_event;
    use crate::wire_steps::tests::Dir;
    use kapel_journal::{Journal, read_all};
    use kapel_link::Reply;
    use kapel_pages::answer::answer;
    use kapel_pages::live::Live;
    use kapel_project::card::ProjectKind;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_wire::viewchange::{record_request, record_retelling};
    use kapel_wire::word::word_event;
    use kapel_word::{OwnerWord, Subject, Verdict};
    use std::time::Duration;

    struct NoLive;

    impl Live for NoLive {}

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    pub(crate) fn who() -> Who {
        Who {
            role: kapel_model::Role::Program,
            session: Some("author".into()),
            env: None,
            model: None,
        }
    }

    /// A stand-in claude answering every user message with `verdict`.
    pub(crate) fn stand_in(dir: &Path, verdict: &str) -> Result<StepEnv, Box<dyn std::error::Error>> {
        let path = dir.join("claude.sh");
        let init = r#"{"type":"system","subtype":"init","session_id":"s","model":"m","capabilities":[]}"#;
        let result = format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"VERDICT: {verdict}"}}"#
        );
        let body = format!(
            "#!/bin/sh\nwhile read -r line; do\ncase \"$line\" in *'\"type\":\"user\"'*) ;; *) continue ;; esac\nprintf '%s\\n' '{init}'\nprintf '%s\\n' '{result}'\ndone\n"
        );
        crate::testdir::write_exec(&path, &body)?;
        Ok(StepEnv {
            claude: path.to_string_lossy().into_owned(),
            limiter: Default::default(),
            review_timeout: Duration::from_secs(10),
        })
    }

    /// Journals the base version step of "demo" with the sha of the old requirements.
    pub(crate) fn based(dir: &Dir, sha: &str) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let path = dir.0.join("journal.jsonl");
        let data = serde_json::json!({ "step": Step::BaseVersion, "baseline": 1, "requirements_sha256": sha });
        std::fs::remove_file(&path)?;
        let mut journal = Journal::open(&path)?;
        let (_, registered) = register_event(&[], "demo", ProjectKind::New, who())?.ok_or("registered")?;
        journal.append(Event { seq: 1, ..registered })?;
        let steps = Step::all().into_iter().take_while(|step| *step != Step::BaseVersion);
        for (seq, step) in (2..).zip(steps) {
            journal.append(Event {
                seq,
                ..step_event("demo", step, who())
            })?;
        }
        journal.append(Event {
            seq: 6,
            data: Some(data),
            ..step_event("demo", Step::BaseVersion, who())
        })?;
        drop(journal);
        Ok(read_all(&path)?.events)
    }

    pub(crate) fn core_of(dir: &Dir) -> Result<Core, Box<dyn std::error::Error>> {
        Ok(Core::open(&dir.0.join("journal.jsonl"))?)
    }

    #[test]
    fn changed_requirements_with_a_pass_make_baseline_two_and_the_rest_is_refused() -> Outcome {
        let dir = Dir::new("rebaseline")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let pass = stand_in(&dir.0, "pass")?;
        let event = record_rebaseline(&dir.0, &mut core, who(), "more", "needed", &pass)?;
        let data = event.data.ok_or("data")?;
        assert_eq!(
            (data["number"].as_u64(), data["what"].as_str(), data["why"].as_str()),
            (Some(2), Some("more"), Some("needed"))
        );
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        let kinds: Vec<_> = core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect();
        assert!(kinds.contains(&"session_created") && kinds.contains(&"session_result"));
        let kept = Dir::new("rebaseline-same")?;
        let sha = format!(
            "{:x}",
            Sha256::digest(std::fs::read_to_string(kept.0.join("requirements.md"))?)
        );
        based(&kept, &sha)?;
        let mut same = core_of(&kept)?;
        assert!(record_rebaseline(&kept.0, &mut same, who(), "x", "y", &pass).is_err_and(|e| e.contains("unchanged")));
        assert!(record_rebaseline(&dir.0, &mut core, who(), " ", "y", &pass).is_err());
        let failed = stand_in(&dir.0, "fail")?;
        assert!(
            record_rebaseline(&dir.0, &mut core, who(), "x", "y", &failed)
                .is_err_and(|e| e.contains("ReviewNotAccepted"))
        );
        Ok(())
    }

    /// Journals the view request `text` of `project` with its retelling and, in order, the owner's words on it.
    fn told(core: &mut Core, project: &str, text: &str, said: &[Verdict]) -> Outcome {
        let id = record_request(core, project, text).map_err(|e| format!("{e:?}"))?;
        record_retelling(core, project, &id, &format!("retold {text}"), &[1]).map_err(|e| format!("{e:?}"))?;
        let record = view_record(core.events_after(0), project, &id).ok_or("record")?;
        for verdict in said {
            let subject = Subject {
                project: project.into(),
                target: record.target(),
            };
            let word = OwnerWord::new(WordKind::View, "w".into(), subject, 1, Some(*verdict), None, None);
            let event = word_event(&word.map_err(|e| format!("{e:?}"))?);
            let seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
            core.append(Event { seq, ..event }).map_err(|e| format!("{e:?}"))?;
        }
        Ok(())
    }

    #[test]
    fn only_the_views_of_the_project_whose_latest_word_is_yes_are_confirmed() -> Outcome {
        let dir = Dir::new("rebaseline-confirmed")?;
        let mut core = Core::open(&dir.0.join("confirmed.jsonl"))?;
        told(&mut core, "demo", "kept", &[Verdict::Yes])?;
        told(&mut core, "demo", "withdrawn", &[Verdict::Yes, Verdict::No])?;
        told(&mut core, "demo", "unanswered", &[])?;
        told(&mut core, "other", "foreign", &[Verdict::Yes])?;
        let views = confirmed_views(core.events_after(0), "demo");
        assert_eq!(views, [("kept".to_string(), "retold kept".to_string())]);
        Ok(())
    }

    #[test]
    fn the_reviewer_of_a_changed_text_gets_the_diff_to_the_last_reviewed_text() -> Outcome {
        let dir = Dir::new("rebaseline-diff")?;
        let git = |args: &[&str]| -> Outcome {
            let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
            let done = std::process::Command::new("git")
                .args(who)
                .args(args)
                .current_dir(&dir.0)
                .output()?;
            done.status
                .success()
                .then_some(())
                .ok_or_else(|| format!("git {args:?}").into())
        };
        let old = "### R-001 Add\n- What: a task is added\n- Check: test: add one\n- Source: notes\n";
        let path = dir.0.join("requirements.md");
        let new = std::fs::read_to_string(&path)?;
        std::fs::write(&path, old)?;
        git(&["init", "-q"])?;
        git(&["add", "requirements.md"])?;
        git(&["commit", "-q", "-m", "old"])?;
        std::fs::write(&path, &new)?;
        git(&["commit", "-q", "-a", "-m", "new"])?;
        based(&dir, &format!("{:x}", Sha256::digest(old)))?;
        let mut core = core_of(&dir)?;
        let real = stand_in(&dir.0, "pass")?;
        let spy = dir.0.join("spy.sh");
        let log = dir.0.join("ask.log");
        let body = format!("#!/bin/sh\ntee {} | {}\n", log.display(), real.claude);
        crate::testdir::write_exec(&spy, &body)?;
        let env = StepEnv {
            claude: spy.to_string_lossy().into_owned(),
            ..real
        };
        record_rebaseline(&dir.0, &mut core, who(), "more", "needed", &env)?;
        let asked = std::fs::read_to_string(&log)?;
        assert!(
            asked.contains("Diff to the new text") && asked.contains("a task is added"),
            "{asked}"
        );
        assert!(!asked.contains("Judge the requirements as written"), "{asked}");
        Ok(())
    }

    /// Journals an Existing "demo" with `recovered` as its file and, when given, the owner's word on it.
    fn existing(
        dir: &Dir,
        recovered: &str,
        said: Option<Verdict>,
    ) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        std::fs::write(dir.0.join(".kapel/recovered.toml"), recovered)?;
        let path = dir.0.join("existing.jsonl");
        let mut journal = Journal::open(&path)?;
        let (_, event) = register_event(&[], "demo", ProjectKind::Existing, who())?.ok_or("registered")?;
        journal.append(Event { seq: 1, ..event })?;
        if let Some(verdict) = said {
            let target = format!("recovered@{:x}", Sha256::digest(recovered));
            let subject = Subject {
                project: "demo".into(),
                target,
            };
            let word = OwnerWord::new(WordKind::View, "ok".into(), subject, 1, Some(verdict), None, None);
            journal.append(Event {
                seq: 2,
                ..word_event(&word.map_err(|e| format!("{e:?}"))?)
            })?;
        }
        drop(journal);
        Ok(read_all(&path)?.events)
    }

    #[test]
    fn an_existing_project_needs_a_sound_recovered_file_and_the_owners_word() -> Outcome {
        let dir = Dir::new("recovered")?;
        let sound = "[[req]]\nid = \"A\"\ntext = \"t\"\nmark = \"assumed\"\ncode = [\"a.rs:1\"]\n";
        let bare = sound.replace("[\"a.rs:1\"]", "[]");
        let cases = [
            (sound, None, "no word of the owner"),
            (sound, Some(Verdict::No), "no word of the owner"),
            (bare.as_str(), Some(Verdict::Yes), "A: no code link"),
        ];
        for (file, said, text) in cases {
            let events = existing(&dir, file, said)?;
            let error = make_rebaseline(&dir.0, &events, who(), "w", "y", &stand_in(&dir.0, "pass")?).err();
            assert!(matches!(&error, Some(Stop::Refused(e)) if e.contains(text)), "{text}");
        }
        let events = existing(&dir, sound, Some(Verdict::Yes))?;
        assert!(recovered_view_word(&events, "demo", &dir.0).is_ok());
        Ok(())
    }

    #[test]
    fn a_refused_recovered_view_raises_one_question_and_the_yes_word_passes_it() -> Outcome {
        let dir = Dir::new("rebaseline-recovered")?;
        let sound = "[[req]]\nid = \"A\"\ntext = \"t\"\nmark = \"assumed\"\ncode = [\"a.rs:1\"]\n";
        existing(&dir, sound, None)?;
        let mut core = Core::open(&dir.0.join("existing.jsonl"))?;
        let pass = stand_in(&dir.0, "pass")?;
        for _ in 0..2 {
            let refusal = record_rebaseline(&dir.0, &mut core, who(), "w", "y", &pass);
            assert!(
                refusal.as_ref().is_err_and(|e| e.contains("no word of the owner")),
                "{refusal:?}"
            );
        }
        let items = waiting_from_events(core.events_after(0));
        assert_eq!(items.len(), 1);
        let item = items.first().ok_or("item")?;
        assert_eq!(item.title, "Recovered requirements: is this how you see it?");
        let target = format!("recovered@{:x}", Sha256::digest(sound));
        assert_eq!(recovered_target(&dir.0), Some(target));
        let reply = Reply::Yes { text: "yes".into() };
        answer(&mut core, &mut NoLive, &format!("inbox/{}", item.id), &reply, 1).map_err(|e| format!("{e:?}"))?;
        assert!(recovered_view_word(core.events_after(0), "demo", &dir.0).is_ok());
        Ok(())
    }

    #[test]
    fn a_view_requirement_blocks_with_one_item_until_the_owner_says_yes() -> Outcome {
        let dir = Dir::new("rebaseline-view")?;
        let text =
            "### R-001 Add\n- What: a task is added\n- Check: test: add one\n- Source: notes\n- Origin: owner's view\n";
        std::fs::write(dir.0.join("requirements.md"), text)?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let pass = stand_in(&dir.0, "pass")?;
        for _ in 0..2 {
            let refusal = record_rebaseline(&dir.0, &mut core, who(), "more", "needed", &pass);
            assert!(refusal.is_err_and(|e| e.contains("R-001")));
        }
        let items = waiting_from_events(core.events_after(0));
        assert_eq!(items.len(), 1);
        let item = items.first().ok_or("item")?;
        let want = "R-001 Add: is this how you see it?\na task is added\ntest: add one";
        assert_eq!(item.title, want);
        let id = item.id.clone();
        let reply = Reply::Yes { text: "yes".into() };
        answer(&mut core, &mut NoLive, &format!("inbox/{id}"), &reply, 1).map_err(|e| format!("{e:?}"))?;
        assert!(record_rebaseline(&dir.0, &mut core, who(), "more", "needed", &pass).is_ok());
        Ok(())
    }

    #[test]
    fn an_answered_view_question_is_not_raised_again_for_the_same_text() -> Outcome {
        let dir = Dir::new("rebaseline-answered")?;
        let text =
            |what: &str| format!("### R-001 Add\n- What: {what}\n- Check: test: add one\n- Origin: owner's view\n");
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        raise_waiting(&mut core, "demo", &text("a task is added"), &[1])?;
        let id = waiting_from_events(core.events_after(0))
            .first()
            .ok_or("item")?
            .id
            .clone();
        let reply = Reply::Yes { text: "yes".into() };
        answer(&mut core, &mut NoLive, &format!("inbox/{id}"), &reply, 1).map_err(|e| format!("{e:?}"))?;
        raise_waiting(&mut core, "demo", &text("a task is added"), &[1])?;
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        raise_waiting(&mut core, "demo", &text("two tasks are added"), &[1])?;
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }

    #[test]
    fn a_review_session_already_in_the_journal_does_not_stop_two_reviews() -> Outcome {
        use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef, created_event};
        let dir = Dir::new("rebaseline-names")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let new = NewSession {
            device: "local".into(),
            folder: "f".into(),
            role: kapel_model::Role::Reviewer,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "local".into(),
            package_version: "1".into(),
        };
        let created = created_event(&SessionRecord::new(new, system, "review".into())?, "demo");
        core.append(created.into_event(core.next_seq()?))?;
        let mut by_review = who();
        by_review.session = Some("review".into());
        let pass = stand_in(&dir.0, "pass")?;
        let first = record_rebaseline(&dir.0, &mut core, by_review.clone(), "more", "needed", &pass)?;
        core.append(Event {
            seq: core.next_seq()?,
            ..first
        })?;
        let path = dir.0.join("requirements.md");
        std::fs::write(&path, format!("{}\n", std::fs::read_to_string(&path)?))?;
        record_rebaseline(&dir.0, &mut core, by_review, "again", "needed", &pass)?;
        Ok(())
    }
    #[test]
    fn an_accepted_text_after_the_limit_makes_a_baseline_with_no_review() -> Outcome {
        let dir = Dir::new("rebaseline-accepted")?;
        based(&dir, "old")?;
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@localhost",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(&dir.0)
                .output()
        };
        git(&["init", "-q"])?;
        git(&["add", "requirements.md"])?;
        git(&["commit", "-q", "-m", "text"])?;
        let mut core = core_of(&dir)?;
        let sha = format!(
            "{:x}",
            Sha256::digest(std::fs::read_to_string(dir.0.join("requirements.md"))?)
        );
        let refused = Event {
            kind: "rebaseline_refused".into(),
            data: Some(serde_json::json!({ "review": "vague" })),
            ..step_event("demo", Step::BaseVersion, who())
        };
        for _ in 0..4 {
            core.record(refused.clone()).map_err(|e| format!("{e:?}"))?;
        }
        let subject = Subject {
            project: "demo".into(),
            target: format!("rebaseline/{sha}"),
        };
        let yes = OwnerWord::new(
            WordKind::Version,
            "ok".into(),
            subject,
            1,
            Some(Verdict::Yes),
            None,
            None,
        );
        core.record(word_event(&yes.map_err(|e| format!("{e:?}"))?))
            .map_err(|e| format!("{e:?}"))?;
        let failing = stand_in(&dir.0, "fail")?;
        let event = record_rebaseline(&dir.0, &mut core, who(), "more", "needed", &failing)?;
        assert_eq!(event.data.ok_or("data")?["number"].as_u64(), Some(2));
        assert!(core.events_after(0).iter().all(|r| r.event().kind != "session_created"));
        assert!(git(&["rev-parse", "requirements-v2"])?.status.success());
        Ok(())
    }
}
