//! The desk that re-baselines the requirements after a confirmed view change or a committed edit, in a thread of its own (R-046, R-028).

use crate::projectfiles::load_project_or;
use crate::remotepull::pull_tree;
use crate::stepattempt::commit_folder;
use crate::steprun::Mirror;
use crate::viewpending::{pending, view_why};
use crate::wire_rebaseline::{Made, Stop, make_rebaseline, raise_waiting};
use crate::wire_steps::StepEnv;
use kapel_core::core::Core;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::baselinelog::entries;
use kapel_wire::planrebuild::from_journal;
use kapel_wire::word::words_from_events;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

/// What a review was started for: the view id (empty for a committed edit), the sha of the requirements and the number of owner words.
type Key = (String, String, usize);

/// The re-baseline review of one project, at most one at a time.
#[derive(Default)]
pub struct ViewRebase {
    running: Option<JoinHandle<Result<Made, Stop>>>,
    tried: Option<Key>,
    /// The view whose creation folder was pulled from the device and committed.
    pulled: Option<String>,
    /// A pull failed: no new try until a turn end.
    pub(crate) blocked: bool,
    /// The pull and commit of the creation folder, in a thread of its own.
    pulling: Option<(String, JoinHandle<Result<(), String>>)>,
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
            match handle.join() {
                Ok(Ok(made)) => {
                    if let Err(error) = record_made(core, made) {
                        eprintln!("re-baseline not recorded: {error}");
                    }
                }
                Ok(Err(Stop::Waiting(waiting))) => {
                    let events = core.events_after(0).to_vec();
                    let raised = load_project_or(folder, |name| from_journal(&events, name))
                        .and_then(|files| raise_waiting(core, project, &files.requirements, &waiting));
                    if let Err(error) = raised {
                        eprintln!("re-baseline waits, its questions failed: {error}");
                    }
                }
                Ok(Err(Stop::Refused(text))) => eprintln!("{text}"),
                Err(_) => eprintln!("re-baseline review stopped unexpectedly"),
            }
        }
        if self.running.is_some() {
            return;
        }
        let events = core.events_after(0).to_vec();
        let view = pending(&events, project);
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
                return;
            }
            let (id, folder, events) = (view.id.clone(), folder.to_path_buf(), events.clone());
            let handle = thread::spawn(move || {
                pull_tree(&remote, &from, &folder).and_then(|()| commit_folder(&folder, &events).map(drop))
            });
            self.pulling = Some((id, handle));
            return;
        }
        let Ok(files) = load_project_or(folder, |name| from_journal(&events, name)) else {
            return;
        };
        let sha = format!("{:x}", Sha256::digest(&files.requirements));
        if entries(project, &events).last().is_none_or(|entry| entry.sha == sha) {
            return;
        }
        let id = view.as_ref().map(|view| view.id.clone()).unwrap_or_default();
        let key = (id, sha, words_from_events(&events).len());
        if self.tried.as_ref() == Some(&key) {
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
        let (folder, env) = (folder.to_path_buf(), Arc::clone(env));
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

fn record_made(core: &mut Core, made: Made) -> Result<(), String> {
    for event in made.review {
        let seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
        core.append(event.into_event(seq)).map_err(|e| format!("{e:?}"))?;
    }
    core.record(made.event).map(drop).map_err(|e| format!("{e:?}"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_rebaseline::tests::{based, core_of, stand_in};
    use crate::wire_steps::tests::Dir;
    use kapel_journal::Event;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_wire::viewchange::{record_request, record_retelling};
    use serde_json::json;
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
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let env = Arc::new(stand_in(&dir.0, "pass")?);
        let mut desk = ViewRebase::default();
        impact(&mut core)?;
        settle(&mut desk, &mut core, &dir, &env);
        let last = entries("demo", core.events_after(0)).pop().map(|e| (e.number, e.why));
        assert_eq!(last, Some((2, "view change view-1".to_string())));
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
}
