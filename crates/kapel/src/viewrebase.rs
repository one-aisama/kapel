//! The desk that re-baselines the requirements after a confirmed view change or a committed edit, in a thread of its own (R-046, R-028).

use crate::gatenotice;
use crate::projectfiles::load_project_or;
use crate::remotepull::pull_tree;
use crate::stepattempt::commit_folder;
use crate::stepmail::{Judged, owner_words};
use crate::stepnotes::NO_REPORT;
use crate::steprun::Mirror;
use crate::viewconfirmed::{NO_WORD, raise_recovered, recovered_target};
use crate::viewpending::{pending, view_why};
use crate::wire_rebaseline::{Made, Stop, make_rebaseline, raise_waiting};
use crate::wire_steps::{StepEnv, rebaseline_item, set_baseline_tag};
use kapel_core::core::Core;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_project::baselinelog::entries;
use kapel_project::steplog::step_event;
use kapel_project::template::Step;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_wire::planrebuild::from_journal;
use kapel_word::InboxItem;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

/// What a review was started for: the view id (empty for a committed edit), the sha of the requirements, the owner words of the project at the start (compared only after a review that waited for the owner) and the recovered file.
type Key = (String, String, usize, Option<String>);

/// The re-baseline review of one project, at most one at a time.
#[derive(Default)]
pub struct ViewRebase {
    running: Option<JoinHandle<Result<Made, Stop>>>,
    tried: Option<Key>,
    /// The last finished review ended waiting for the owner's word.
    waited: bool,
    /// The view whose creation folder was pulled from the device and committed.
    pulled: Option<String>,
    /// A pull failed: no new try until a turn end.
    pub(crate) blocked: bool,
    /// The pull and commit of the creation folder, in a thread of its own.
    pulling: Option<(String, JoinHandle<Result<(), String>>)>,
    /// The last text printed by `trace`.
    last_trace: String,
}

impl ViewRebase {
    /// A turn end of the creation session allows a new pull.
    pub fn turn_ended(&mut self) {
        (self.pulled, self.blocked) = (None, false);
    }

    /// Whether the creation folder is being pulled.
    pub fn pulling(&self) -> bool {
        self.pulling.is_some()
    }

    /// Prints a reason a pending view waits once to the core log; a repeated text is silent.
    fn trace(&mut self, text: String) {
        if self.last_trace != text {
            eprintln!("{text}");
            self.last_trace = text;
        }
    }

    /// The view id and requirements sha of the review last started.
    fn tried_review(&self) -> (String, String) {
        let tried = self.tried.as_ref();
        tried.map(|key| (key.0.clone(), key.1.clone())).unwrap_or_default()
    }

    /// Joins a finished review and records its outcome, or starts one for the pending view or a committed edit; never waits for a review.
    pub fn advance(
        &mut self,
        core: &mut Core,
        project: &str,
        folder: &Path,
        env: &Arc<StepEnv>,
        mirror: Mirror,
        busy: bool,
    ) {
        if let Some(handle) = self.running.take_if(|handle| handle.is_finished()) {
            self.waited = false;
            match handle.join() {
                Ok(Ok(made)) => {
                    if let Err(error) = record_made(core, made, folder) {
                        eprintln!("re-baseline not recorded: {error}");
                    }
                }
                Ok(Err(Stop::Waiting(waiting))) => {
                    self.waited = true;
                    let events = core.events_after(0).to_vec();
                    let files = load_project_or(folder, |name| from_journal(&events, name));
                    let raised = files.and_then(|files| {
                        raise_waiting(core, project, &files.requirements, &waiting)?;
                        let sha = format!("{:x}", Sha256::digest(&files.requirements));
                        let data = json!({ "requirements_sha256": sha, "waiting": waiting });
                        let known = core
                            .events_after(0)
                            .iter()
                            .any(|r| r.event().kind == "rebaseline_waiting" && r.event().data.as_ref() == Some(&data));
                        if known {
                            return Ok(());
                        }
                        let numbers: Vec<_> = waiting.iter().map(|n| format!("R-{n:03}")).collect();
                        self.trace(format!(
                            "re-baseline waits for the owner's word on {}",
                            numbers.join(", ")
                        ));
                        let who = Who {
                            role: Role::Program,
                            session: None,
                            env: None,
                            model: None,
                        };
                        let event = Event {
                            kind: "rebaseline_waiting".into(),
                            data: Some(data),
                            ..step_event(project, Step::BaseVersion, who)
                        };
                        core.record(event).map(drop).map_err(|error| format!("{error:?}"))
                    });
                    if let Err(error) = raised {
                        eprintln!("re-baseline waits, its questions failed: {error}");
                    }
                }
                Ok(Err(Stop::Refused(text))) if text.contains(NO_WORD) => {
                    self.waited = true;
                    self.trace(text.clone());
                    let (view, sha) = self.tried_review();
                    let told = core.events_after(0).iter().any(|r| {
                        let data = r.event().data.as_ref();
                        data.is_some_and(|data| data["review"].as_str() == Some(&text))
                    });
                    let done = raise_recovered(core, folder).and_then(|open| match open || told {
                        true => Ok(()),
                        false => record_refused(core, project, &view, &sha, &text),
                    });
                    if let Err(error) = done {
                        eprintln!("re-baseline waits, the recovered view question failed: {error}");
                    }
                }
                Ok(Err(Stop::Refused(text))) => {
                    eprintln!("{text}");
                    let (view, sha) = self.tried_review();
                    if let Err(error) = record_refused(core, project, &view, &sha, &text) {
                        eprintln!("re-baseline refusal not recorded: {error}");
                    } else if let Err(error) = raise_limit(core, project, &sha) {
                        eprintln!("re-baseline limit item not raised: {error}");
                    }
                }
                Err(_) => eprintln!("re-baseline review stopped unexpectedly"),
            }
        }
        let events = core.events_after(0);
        let view = pending(events, project);
        if self.running.is_some() {
            if let Some(view) = &view {
                self.trace(format!("re-baseline of {} waits: its review is still running", view.id));
            }
            return;
        }
        // On an ssh device the changed requirements are in the session folder there.
        if let (Some(view), Some((remote, from))) = (&view, mirror)
            && self.pulled.as_ref() != Some(&view.id)
        {
            if let Some((id, handle)) = self.pulling.take_if(|(_, handle)| handle.is_finished()) {
                match handle.join() {
                    Ok(Ok(())) => self.pulled = Some(id),
                    Ok(Err(error)) => {
                        eprintln!("re-baseline: pull from the device failed: {error}");
                        self.blocked = true;
                    }
                    Err(_) => self.blocked = true,
                }
                return;
            }
            // The step attempt's own pull works on the same folder: never both at once.
            if self.blocked || busy || self.pulling.is_some() {
                if self.blocked {
                    let text = format!("re-baseline of {} waits: the pull from the device failed", view.id);
                    self.trace(text);
                }
                return;
            }
            let (id, folder, events) = (view.id.clone(), folder.to_path_buf(), events.to_vec());
            let handle = thread::spawn(move || {
                pull_tree(&remote, &from, &folder).and_then(|()| commit_folder(&folder, &events).map(drop))
            });
            self.pulling = Some((id, handle));
            return;
        }
        let Ok(files) = load_project_or(folder, |name| from_journal(events, name)) else {
            if let Some(view) = &view {
                self.trace(format!(
                    "re-baseline of {} waits: the project files do not load",
                    view.id
                ));
            }
            return;
        };
        let sha = format!("{:x}", Sha256::digest(&files.requirements));
        let last = entries(project, events).pop();
        if last.as_ref().is_none_or(|entry| entry.sha == sha) {
            if let Some(view) = &view {
                let number = last.map_or(0, |entry| entry.number);
                let why = format!("the requirements file is unchanged since baseline {number}");
                self.trace(format!("re-baseline of {} waits: {why}", view.id));
            }
            return;
        }
        let id = view.as_ref().map(|view| view.id.clone()).unwrap_or_default();
        let words = owner_words(project, events);
        let key = (id, sha, words, recovered_target(&files.repo));
        // The word count tells keys apart only while the last review waited for the owner.
        let same = |tried: &Key| {
            (&tried.0, &tried.1, &tried.3) == (&key.0, &key.1, &key.3) && (!self.waited || tried.2 == key.2)
        };
        let refused = !self.waited && refused_since_baseline(events, project, &key.1, &key.0);
        if refused || self.tried.as_ref().is_some_and(same) {
            if !key.0.is_empty() {
                self.trace(format!("re-baseline of {} waits: this review was already tried", key.0));
            }
            return;
        }
        let (what, why) = match view {
            Some(view) => (view.retelling, view_why(&view.id)),
            None => match committed_subject(&files.repo, &files.file.requirements) {
                Some(subject) => ("requirements changed".to_string(), subject),
                None => return,
            },
        };
        self.tried = Some(key);
        let (folder, env, events) = (folder.to_path_buf(), Arc::clone(env), events.to_vec());
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        self.running = Some(thread::spawn(move || {
            make_rebaseline(&folder, &events, who, &what, &why, &env)
        }));
    }
}

/// The subject of the last commit that touched `file`; none while git shows an uncommitted change of it.
fn committed_subject(repo: &Path, file: &str) -> Option<String> {
    let git = |args: &[&str]| {
        let mut git = Command::new("git");
        git.arg("--no-optional-locks")
            .arg("-C")
            .arg(repo)
            .args(args)
            .args(["--", file]);
        let out = git.output().ok().filter(|out| out.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    if !git(&["status", "--porcelain"])?.is_empty() {
        return None;
    }
    git(&["log", "-1", "--format=%s"]).filter(|subject| !subject.is_empty())
}

/// Whether a review of this text and view was refused after the project's latest baseline entry (a refusal without a view matches any view).
fn refused_since_baseline(events: &[kapel_journal::Recorded], project: &str, sha: &str, view: &str) -> bool {
    let of_project = |r: &&kapel_journal::Recorded| r.event().project == project;
    let based = |r: &&kapel_journal::Recorded| {
        let event = r.event();
        let first = event.kind == "project_step_done"
            && event.data.as_ref().is_some_and(|data| {
                data["step"] == json!(Step::BaseVersion) && data.get("baseline").is_some_and(|number| number.is_u64())
            });
        event.kind == "baseline_made" || first
    };
    let mine: Vec<_> = events.iter().filter(of_project).collect();
    let after = mine.iter().rposition(based).map_or(0, |at| at + 1);
    mine.iter().skip(after).any(|r| {
        let data = r.event().data.as_ref();
        r.event().kind == "rebaseline_refused"
            && data
                .and_then(|d| d["review"].as_str())
                .is_none_or(|text| !text.contains(NO_WORD))
            && data.and_then(|d| d["requirements_sha256"].as_str()) == Some(sha)
            && data.and_then(|d| d["view"].as_str()).is_none_or(|v| v == view)
    })
}

fn latest_refusal<'a>(events: &'a [Recorded], project: &str) -> Option<&'a Event> {
    let of_project = |kind: &str, e: &&Recorded| e.event().kind == kind && e.event().project == project;
    let answered = (events.iter().rev())
        .find(|e| of_project("baseline_made", e))
        .map_or(0, |e| e.event().seq);
    let refused = |e: &&Recorded| of_project("rebaseline_refused", e) && e.event().seq > answered;
    events.iter().rfind(refused).map(Recorded::event)
}

pub(crate) fn open_refusal(folder: &Path, events: &[Recorded], project: &str) -> Option<(u64, String, Judged)> {
    let refusal = latest_refusal(events, project)?;
    let data = refusal.data.as_ref()?;
    let (repo, file) = crate::projectfiles::read_local(folder).ok()?;
    let path = repo.join(file.requirements);
    let sha = format!("{:x}", Sha256::digest(std::fs::read(&path).ok()?));
    if data["requirements_sha256"].as_str() != Some(&sha) {
        return None;
    }
    let review = data["review"].as_str().unwrap_or_default();
    let text = format!("{review}\nFix these requirements; the program reviews them again.\n{NO_REPORT}");
    Some((refusal.seq, text, Judged::now([path])))
}

fn refusal_items(project: &str) -> String {
    format!("rebaseline-refused/{project}/")
}

pub(crate) fn tell_owner_refused(core: &mut Core, project: &str) {
    let Some(refusal) = latest_refusal(core.events_after(0), project) else {
        return;
    };
    let review = refusal.data.as_ref().and_then(|data| data["review"].as_str());
    let title = format!(
        "The re-baseline review was refused and no creation session can fix the requirements. \
         Change and commit the requirements file; the program reviews it again.\n{}",
        review.unwrap_or_default()
    );
    let id = format!("{}{}", refusal_items(project), refusal.seq);
    gatenotice::raise(core, project, &id, &title, "requirements");
}

pub(crate) fn withdraw_replaced_refusals(core: &mut Core, project: &str) {
    let events = core.events_after(0);
    let head = refusal_items(project);
    let open = latest_refusal(events, project).map(|refusal| format!("{head}{}", refusal.seq));
    let mut replaced = waiting_from_events(events);
    replaced.retain(|item| item.id.starts_with(&head) && Some(&item.id) != open.as_ref());
    for item in replaced {
        let reason = "a newer re-baseline review replaced it";
        if let Err(error) = record_withdrawal(core, project, &item.id, reason) {
            eprintln!("kapel: an item is not withdrawn: {error}");
        }
    }
}

/// Raises the question for the owner once the refusals of the text with this sha reach the rounds limit.
fn raise_limit(core: &mut Core, project: &str, sha: &str) -> Result<(), String> {
    withdraw_old(core, project, sha)?;
    let events = core.events_after(0);
    let Some((target, title)) = rebaseline_item(events, project, sha).filter(|_| !sha.is_empty()) else {
        return Ok(());
    };
    let raised = events.iter().map(Recorded::event).any(|event| {
        let subject = event.data.as_ref().and_then(|d| d.get("subject")?.as_str());
        event.kind == "inbox_item_added" && event.project == project && subject == Some(target.as_str())
    });
    if raised {
        return Ok(());
    }
    let id = format!("step/{project}/{}", events.last().map_or(0, |r| r.event().seq) + 1);
    let options = vec!["Yes".into(), "No".into()];
    let item = InboxItem::question(&id, project, &title, &target, options, 0, None).map_err(|e| format!("{e:?}"))?;
    record_item(core, &item).map_err(|e| format!("{e:?}"))
}

/// Withdraws the open re-baseline items that ask about another text than `current`.
fn withdraw_old(core: &mut Core, project: &str, current: &str) -> Result<(), String> {
    let events = core.events_after(0);
    let waiting = waiting_from_events(events);
    let stale: Vec<String> = events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.kind == "inbox_item_added" && event.project == project)
        .filter_map(|event| {
            let data = |key: &str| event.data.as_ref()?.get(key)?.as_str();
            let (id, subject) = (data("id")?, data("subject")?);
            let open = waiting.iter().any(|w| w.id == id);
            (open && subject.starts_with("rebaseline/") && subject != format!("rebaseline/{current}"))
                .then(|| id.to_string())
        })
        .collect();
    for id in stale {
        record_withdrawal(core, project, &id, "the text changed").map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

/// Journals a refused review with the sha of the text that was reviewed and its view id, which opens a center case.
fn record_refused(core: &mut Core, project: &str, view: &str, sha: &str, review: &str) -> Result<(), String> {
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    let event = Event {
        kind: "rebaseline_refused".into(),
        data: Some(json!({ "requirements_sha256": sha, "view": view, "review": review })),
        ..step_event(project, Step::BaseVersion, who)
    };
    core.record(event).map(drop).map_err(|error| format!("{error:?}"))
}

/// Records the review and the baseline, then tags the project repository HEAD `requirements-v<N>` (R-028); a failed tag stays on the core log.
fn record_made(core: &mut Core, made: Made, repo: &Path) -> Result<(), String> {
    let project = made.event.project.clone();
    let sha = made
        .event
        .data
        .as_ref()
        .map_or(String::new(), |d| d["requirements_sha256"].to_string());
    for event in made.review {
        let seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
        core.append(event.into_event(seq)).map_err(|e| format!("{e:?}"))?;
    }
    core.record(made.event).map_err(|e| format!("{e:?}"))?;
    if let Some(entry) = entries(&project, core.events_after(0)).pop()
        && let Err(error) = set_baseline_tag(repo, entry.number as usize)
    {
        eprintln!("baseline {} not tagged: {error}", entry.number);
    }
    withdraw_old(core, &project, sha.trim_matches('"'))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_rebaseline::tests::{based, core_of, stand_in};
    use crate::wire_steps::tests::Dir;
    use kapel_wire::centercase::{CaseKind, open_cases};
    use kapel_wire::viewchange::{record_request, record_retelling};
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// Calls advance until the journal has no review left in flight or two seconds passed.
    fn settle(desk: &mut ViewRebase, core: &mut Core, dir: &Dir, env: &Arc<StepEnv>) {
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            desk.advance(core, "demo", &dir.0, env, None, false);
            if desk.running.is_none() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn impact(core: &mut Core) -> Outcome {
        let id = record_request(core, "demo", "text").map_err(|e| format!("{e:?}"))?;
        record_retelling(core, "demo", &id, "told", &[1]).map_err(|e| format!("{e:?}"))?;
        let event = Event {
            kind: "view_impact".into(),
            data: Some(json!({ "id": id })),
            ..step_event("demo", Step::BaseVersion, crate::wire_rebaseline::tests::who())
        };
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn a_view_impact_with_changed_requirements_makes_baseline_two() -> Outcome {
        let dir = Dir::new("viewrebase")?;
        for args in [&["init", "-q"][..], &["add", "."], &["commit", "-q", "-m", "text"]] {
            let mut git = Command::new("git");
            git.arg("-C")
                .arg(&dir.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"]);
            assert!(git.args(["-c", "commit.gpgsign=false"]).args(args).status()?.success());
        }
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        let mut desk = ViewRebase::default();
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &env);
        let last = entries("demo", core.events_after(0)).pop().map(|e| (e.number, e.why));
        assert_eq!(last, Some((2, "view change view-1".to_string())));
        let tags = Command::new("git")
            .arg("-C")
            .arg(&dir.0)
            .args(["tag", "--list"])
            .output()?;
        assert_eq!(String::from_utf8_lossy(&tags.stdout).trim(), "requirements-v2");
        Ok(())
    }

    #[test]
    fn an_unchanged_requirements_file_gives_no_baseline() -> Outcome {
        let dir = Dir::new("viewrebase-same")?;
        let sha = format!(
            "{:x}",
            Sha256::digest(std::fs::read_to_string(dir.0.join("requirements.md"))?)
        );
        based(&dir, &sha)?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        impact(&mut core)?;
        settle(&mut ViewRebase::default(), &mut core, &dir, &env);
        assert_eq!(entries("demo", core.events_after(0)).len(), 1);
        Ok(())
    }

    #[test]
    fn a_committed_edit_makes_baseline_two_and_an_uncommitted_one_none() -> Outcome {
        let dir = Dir::new("viewrebase-commit")?;
        let git = |args: &[&str]| -> Outcome {
            let mut git = Command::new("git");
            git.arg("-C")
                .arg(&dir.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"]);
            let status = git.args(["-c", "commit.gpgsign=false"]).args(args).status()?;
            assert!(status.success(), "git {args:?}");
            Ok(())
        };
        git(&["init", "-q"])?;
        git(&["add", "requirements.md"])?;
        git(&["commit", "-q", "-m", "first text"])?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        let mut desk = ViewRebase::default();
        let path = dir.0.join("requirements.md");
        std::fs::write(&path, format!("{}\n", std::fs::read_to_string(&path)?))?;
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!(entries("demo", core.events_after(0)).len(), 1);
        git(&["commit", "-q", "-a", "-m", "sharper wording"])?;
        settle(&mut desk, &mut core, &dir, &env);
        let last = entries("demo", core.events_after(0))
            .pop()
            .map(|e| (e.number, e.what, e.why));
        let expected = (2, "requirements changed".to_string(), "sharper wording".to_string());
        assert_eq!(last, Some(expected));
        Ok(())
    }

    #[test]
    fn a_refused_review_is_journaled_once_and_opens_a_case() -> Outcome {
        let dir = Dir::new("viewrebase-refused")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "fail")?);
        let mut desk = ViewRebase::default();
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &env);
        settle(&mut desk, &mut core, &dir, &env);
        let refused: Vec<_> = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "rebaseline_refused")
            .collect();
        assert_eq!(refused.len(), 1);
        let plan = kapel_plan::parse_plan("wave=1").map_err(|e| format!("{e:?}"))?;
        let cases = open_cases(core.events_after(0), "demo", &plan);
        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].kind, CaseKind::RebaselineRefused);
        let data = refused[0].event().data.as_ref().ok_or("data")?;
        assert!(
            data["review"]
                .as_str()
                .is_some_and(|text| text.contains("re-baseline refused"))
        );
        Ok(())
    }

    #[test]
    fn at_the_rounds_limit_the_owner_gets_one_item_for_the_text() -> Outcome {
        let dir = Dir::new("viewrebase-limit")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "fail")?);
        let mut desk = ViewRebase::default();
        for _ in 0..3 {
            record_refused(&mut core, "demo", "", "other", "earlier refusal")?;
        }
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &env);
        let sha = format!("{:x}", Sha256::digest(std::fs::read(dir.0.join("requirements.md"))?));
        raise_limit(&mut core, "demo", &sha)?;
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(
            waiting.iter().filter(|w| w.title.contains("refused 4 rounds")).count(),
            1
        );
        Ok(())
    }

    #[test]
    fn a_changed_text_withdraws_the_open_limit_item_of_the_old_text() -> Outcome {
        let dir = Dir::new("viewrebase-stale")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "fail")?);
        let mut desk = ViewRebase::default();
        for _ in 0..3 {
            record_refused(&mut core, "demo", "", "other", "earlier refusal")?;
        }
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &env);
        let limit = |core: &Core| {
            waiting_from_events(core.events_after(0))
                .iter()
                .any(|w| w.title.contains("refused 4 rounds"))
        };
        assert!(limit(&core));
        let path = dir.0.join("requirements.md");
        std::fs::write(&path, format!("{}\nmore\n", std::fs::read_to_string(&path)?))?;
        settle(&mut desk, &mut core, &dir, &env);
        settle(&mut desk, &mut core, &dir, &env);
        assert!(!limit(&core));
        Ok(())
    }

    fn owner_word(core: &mut Core, project: &str, target: &str) -> Outcome {
        let subject = kapel_word::Subject {
            project: project.into(),
            target: target.into(),
        };
        let word = kapel_word::OwnerWord::new(
            kapel_word::WordKind::View,
            "ok".into(),
            subject,
            1,
            Some(kapel_word::Verdict::Yes),
            None,
            None,
        );
        core.record(kapel_wire::word::word_event(&word.map_err(|e| format!("{e:?}"))?))?;
        Ok(())
    }

    fn refusals(core: &Core) -> usize {
        let refused = |r: &&kapel_journal::Recorded| r.event().kind == "rebaseline_refused";
        core.events_after(0).iter().filter(refused).count()
    }

    #[test]
    fn after_a_refusal_a_word_of_another_project_starts_no_review_but_a_changed_file_does() -> Outcome {
        let dir = Dir::new("viewrebase-other")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "fail")?);
        let mut desk = ViewRebase::default();
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &env);
        owner_word(&mut core, "other", "v1")?;
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!(refusals(&core), 1);
        let path = dir.0.join("requirements.md");
        std::fs::write(&path, format!("{}\n", std::fs::read_to_string(&path)?))?;
        settle(&mut desk, &mut core, &dir, &env);
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!(refusals(&core), 2);
        Ok(())
    }

    #[test]
    fn a_release_after_a_refusal_does_not_hide_it_from_a_new_desk() -> Outcome {
        let dir = Dir::new("viewrebase-release")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "fail")?);
        impact(&mut core)?;
        settle(&mut ViewRebase::default(), &mut core, &dir, &env);
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        core.record(Event {
            kind: "version_released".into(),
            data: Some(json!({ "baseline": 1 })),
            ..step_event("demo", Step::BaseVersion, who)
        })?;
        settle(&mut ViewRebase::default(), &mut core, &dir, &env);
        assert_eq!(refusals(&core), 1);
        Ok(())
    }

    #[test]
    fn after_a_waiting_stop_a_word_of_the_project_starts_a_new_review() -> Outcome {
        let dir = Dir::new("viewrebase-waiting")?;
        let text =
            "### R-001 Add\n- What: a task is added\n- Check: test: add one\n- Source: notes\n- Origin: owner's view\n";
        std::fs::write(dir.0.join("requirements.md"), text)?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        let mut desk = ViewRebase::default();
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &env);
        assert!(desk.waited);
        let words = |desk: &ViewRebase| desk.tried.as_ref().map(|key| key.2);
        assert_eq!(words(&desk), Some(0));
        owner_word(&mut core, "other", "v1")?;
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!(words(&desk), Some(0));
        owner_word(&mut core, "demo", "v1")?;
        settle(&mut desk, &mut core, &dir, &env);
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!(words(&desk), Some(1));
        Ok(())
    }

    #[test]
    fn a_word_then_a_refusal_after_a_waiting_stop_runs_no_further_review() -> Outcome {
        let dir = Dir::new("viewrebase-wait-refuse")?;
        let text =
            "### R-001 Add\n- What: a task is added\n- Check: test: add one\n- Source: notes\n- Origin: owner's view\n";
        std::fs::write(dir.0.join("requirements.md"), text)?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let pass = Arc::new(stand_in(&dir.0, "pass")?);
        let mut desk = ViewRebase::default();
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &pass);
        assert!(desk.waited);
        let print = Sha256::digest("Add\na task is added\ntest: add one");
        owner_word(&mut core, "demo", &format!("R-001@{print:x}"))?;
        let fail = Arc::new(stand_in(&dir.0, "fail")?);
        settle(&mut desk, &mut core, &dir, &fail);
        settle(&mut desk, &mut core, &dir, &fail);
        assert_eq!(refusals(&core), 1);
        settle(&mut desk, &mut core, &dir, &fail);
        assert_eq!(refusals(&core), 1);
        Ok(())
    }

    #[test]
    fn a_refusal_is_not_reviewed_again_after_a_restart_until_the_file_is_committed() -> Outcome {
        let dir = Dir::new("viewrebase-restart")?;
        let git = |args: &[&str]| -> Outcome {
            let mut git = Command::new("git");
            git.arg("-C")
                .arg(&dir.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"]);
            let status = git.args(["-c", "commit.gpgsign=false"]).args(args).status()?;
            assert!(status.success(), "git {args:?}");
            Ok(())
        };
        git(&["init", "-q"])?;
        git(&["add", "requirements.md"])?;
        git(&["commit", "-q", "-m", "first text"])?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "fail")?);
        impact(&mut core)?;
        settle(&mut ViewRebase::default(), &mut core, &dir, &env);
        assert_eq!(refusals(&core), 1);
        let mut desk = ViewRebase::default();
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!((refusals(&core), desk.running.is_none()), (1, true));
        let path = dir.0.join("requirements.md");
        std::fs::write(&path, format!("{}\n", std::fs::read_to_string(&path)?))?;
        git(&["commit", "-q", "-a", "-m", "sharper wording"])?;
        settle(&mut desk, &mut core, &dir, &env);
        settle(&mut desk, &mut core, &dir, &env);
        assert_eq!(refusals(&core), 2);
        Ok(())
    }

    fn traced(dir: &Dir, env: &Arc<StepEnv>, core: &mut Core, desk: &mut ViewRebase) -> String {
        settle(desk, core, dir, env);
        let first = desk.last_trace.clone();
        desk.advance(core, "demo", &dir.0, env, None, false);
        assert_eq!(desk.last_trace, first);
        first
    }

    #[test]
    fn an_unchanged_file_leaves_a_trace_once() -> Outcome {
        let dir = Dir::new("viewrebase-trace-same")?;
        let sha = format!(
            "{:x}",
            Sha256::digest(std::fs::read_to_string(dir.0.join("requirements.md"))?)
        );
        based(&dir, &sha)?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        impact(&mut core)?;
        let text = traced(&dir, &env, &mut core, &mut ViewRebase::default());
        assert_eq!(
            text,
            "re-baseline of view-1 waits: the requirements file is unchanged since baseline 1"
        );
        Ok(())
    }

    #[test]
    fn a_project_folder_that_does_not_load_leaves_a_trace() -> Outcome {
        let dir = Dir::new("viewrebase-trace-load")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        impact(&mut core)?;
        std::fs::remove_file(dir.0.join("requirements.md"))?;
        let text = traced(&dir, &env, &mut core, &mut ViewRebase::default());
        assert_eq!(text, "re-baseline of view-1 waits: the project files do not load");
        Ok(())
    }

    #[test]
    fn the_tried_key_after_a_refused_review_leaves_a_trace() -> Outcome {
        let dir = Dir::new("viewrebase-trace-tried")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "fail")?);
        impact(&mut core)?;
        let mut desk = ViewRebase::default();
        settle(&mut desk, &mut core, &dir, &env);
        let text = traced(&dir, &env, &mut core, &mut desk);
        assert_eq!(text, "re-baseline of view-1 waits: this review was already tried");
        Ok(())
    }

    fn waiting_events(core: &Core) -> Vec<serde_json::Value> {
        let kept = |r: &&kapel_journal::Recorded| r.event().kind == "rebaseline_waiting";
        core.events_after(0)
            .iter()
            .filter(kept)
            .filter_map(|r| r.event().data.clone())
            .collect()
    }

    #[test]
    fn a_waiting_stop_is_journaled_once_per_requirements_and_numbers() -> Outcome {
        let dir = Dir::new("viewrebase-waiting-event")?;
        let text = "### R-001 Add\n- What: a task is added\n- Check: test: add one\n- Source: notes\n- Origin: owner's view\n\n### R-002 Drop\n- What: a task is dropped\n- Check: test: drop one\n- Source: notes\n- Origin: owner's view\n";
        std::fs::write(dir.0.join("requirements.md"), text)?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        let mut desk = ViewRebase::default();
        impact(&mut core)?;
        let asked = |core: &Core| {
            let kept = |r: &&kapel_journal::Recorded| r.event().kind == "inbox_item_added";
            core.events_after(0).iter().filter(kept).count()
        };
        let before = asked(&core);
        settle(&mut desk, &mut core, &dir, &env);
        settle(&mut desk, &mut core, &dir, &env);
        let sha = format!("{:x}", Sha256::digest(text));
        let first = json!({ "requirements_sha256": sha, "waiting": [1, 2] });
        assert_eq!(waiting_events(&core), vec![first.clone()]);
        assert_eq!(asked(&core) - before, 2);
        let print = Sha256::digest("Add\na task is added\ntest: add one");
        owner_word(&mut core, "demo", &format!("R-001@{print:x}"))?;
        settle(&mut desk, &mut core, &dir, &env);
        settle(&mut desk, &mut core, &dir, &env);
        let second = json!({ "requirements_sha256": sha, "waiting": [2] });
        assert_eq!(waiting_events(&core), vec![first, second]);
        Ok(())
    }
}
