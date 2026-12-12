//! The step keeper: records the template steps of creation sessions and sends the next one (R-109, R-124, R-010).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use kapel_core::core::Core;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_project::baselinelog::current;
use kapel_project::steplog::progress;
use kapel_project::template::Step;
use kapel_runs::local::{LIMITER_BUSY, Limiter};
use kapel_sessions::{NewEvent, Registry};
use sha2::{Digest, Sha256};

use crate::basereviewrounds::STRUCTURE_FAILED;
use crate::corehold;
use crate::existingcommit::LeftOut;
use crate::findingsjournal::NOT_STARTED;
use crate::gatejob::SYSTEM_CHECK;
use crate::gatenotice;
use crate::host::Host;
use crate::knownredstart::record_step_event;
use crate::latewrites;
use crate::recover::program_event;
use crate::remoteclone::{RemoteRepo, core_git};
use crate::rulesortstart::sort_after_step;
use crate::seedfolder::AS_KAPEL;
use crate::skeletonknown::event_of;
use crate::skeletonrun;
use crate::stepattempt::Attempt;
use crate::stepmail::{Creation, Judged, owner_words};
use crate::steprun::{Mirror, Running};
use crate::structureheld;
use crate::structurerun::{notice, rerun_reviewed};
use crate::structurestale::stale;
use crate::viewrebase::{ViewRebase, open_refusal, tell_owner_refused, withdraw_replaced_refusals};
use crate::wire_projectcli::raise_item;
use crate::wire_steps::{REVIEW_FAILED, StepEnv, structure_target, waits_for_word};
use crate::wire_toolmiss::record_missing_tools;

/// How long a failed reviewer run waits before the keeper tries it again.
const RETRY_PAUSE: Duration = Duration::from_secs(60);

/// What the thread of a structure update gives: the reviewed event or the refusal, and the review session events.
type Reviewed = (String, Result<Option<Event>, String>, Vec<NewEvent>);

const ALL_DONE: &str = "All template steps are done; building starts.";

/// Keeps the template steps of one new project going with its creation sessions.
pub struct StepKeeper {
    folder: PathBuf,
    env: Arc<StepEnv>,
    sessions: HashMap<String, Creation>,
    running: Option<Running>,
    remote: Option<Arc<RemoteRepo>>,
    rebase: ViewRebase,
    announced: u32,
    /// The sets of left-out paths already sent to a session.
    left_told: HashSet<LeftOut>,
    taken_up: bool,
    /// A creation session's turn has ended and its requirements edit is not yet committed.
    turn_over: bool,
    /// The ids of the confirmed views already told to the creation sessions.
    views_told: HashSet<String>,
    /// The seqs of the refused re-baseline reviews already told to the creation sessions.
    refused_told: HashSet<u64>,
    /// The owner's refusals of a structure, with their reasons, already told to the creation sessions.
    no_told: HashSet<String>,
    /// The creation session found at the start that no process runs: it is continued once for its mail.
    lost: Option<String>,
    pub(crate) pause: Duration,
    /// The review of a structure update that runs on its own thread.
    structure: Option<JoinHandle<Reviewed>>,
    /// The hash of the structure file text and whether the owner said yes to it at the last review start.
    asked: Option<(String, bool)>,
    /// No new review of the structure file starts before this time, after a reviewer run that gave no verdict.
    structure_at: Option<std::time::Instant>,
}

impl StepKeeper {
    /// A keeper of the project in `folder`; a project review has 10 minutes.
    pub fn new(folder: PathBuf, claude: String, limiter: Limiter) -> StepKeeper {
        StepKeeper {
            folder,
            env: Arc::new(StepEnv {
                claude,
                limiter,
                review_timeout: Duration::from_secs(600),
            }),
            sessions: HashMap::new(),
            running: None,
            remote: None,
            rebase: ViewRebase::default(),
            announced: 0,
            left_told: HashSet::new(),
            taken_up: false,
            views_told: HashSet::new(),
            refused_told: HashSet::new(),
            no_told: HashSet::new(),
            lost: None,
            pause: RETRY_PAUSE,
            structure: None,
            asked: None,
            structure_at: None,
            turn_over: false,
        }
    }

    /// A keeper of a project on an ssh device: each attempt first pulls the creation session folder from it.
    pub fn new_remote(folder: PathBuf, claude: String, limiter: Limiter, remote: Arc<RemoteRepo>) -> StepKeeper {
        StepKeeper {
            remote: Some(remote),
            ..StepKeeper::new(folder, claude, limiter)
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn running(&self) -> bool {
        self.running.is_some()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn mail(&self, number: &str) -> Vec<String> {
        self.sessions.get(number).map_or_else(Vec::new, |s| s.outbox.clone())
    }

    /// Marks the session due for an attempt: its turn has ended.
    pub fn turn_ended(&mut self, session_number: &str) {
        self.sessions.entry(session_number.into()).or_default().due = true;
        self.rebase.turn_ended();
        self.turn_over = true;
    }

    /// True after an `advance` when no session, run or review is left to look at.
    pub fn idle(&self) -> bool {
        self.taken_up
            && self.sessions.is_empty()
            && self.running.is_none()
            && self.structure.is_none()
            && self.lost.is_none()
            && !self.turn_over
            && !self.rebase.pulling()
    }

    /// Whether nothing is due by itself: only the journal or a changed file can give the keeper work.
    pub(crate) fn resting(&self) -> bool {
        let waits = |s: &Creation| !s.due && s.retry_at.is_none() && s.outbox.is_empty();
        let review_tried = self
            .structure_at
            .is_none_or(|at| at <= std::time::Instant::now() && self.asked.is_some());
        self.taken_up
            && self.running.is_none()
            && self.structure.is_none()
            && !self.turn_over
            && !self.rebase.pulling()
            && review_tried
            && self.sessions.values().all(waits)
    }

    /// The host closed the idle session: its next message continues it.
    pub(crate) fn closed(&mut self, number: &str) {
        if self.sessions.contains_key(number) {
            self.lost = Some(number.into());
        }
    }

    /// Takes a returned attempt, starts a due one and sends what the idle sessions wait for; never blocks.
    pub fn advance(&mut self, core: &mut Core, project: &str, host: &Host) -> Result<(), String> {
        if !std::mem::replace(&mut self.taken_up, true) {
            self.take_up(core.events_after(0), project);
            self.lost.take_if(|number| host.runs(number));
        }
        self.carry_out_core_answer(core, project, host);
        self.tell_view(core.events_after(0), project, host);
        self.tell_refused(core, project, host);
        self.tell_no(core.events_after(0), project, host);
        crate::depage::answered(core, project, &mut self.sessions);
        let told = self.answer_late_writes(core, project, host);
        if self.turn_over && !self.rebase.pulling() {
            self.turn_over = false;
            self.settle_writes(core, project, told);
        }
        if let Some(run) = self.running.take_if(|run| run.is_finished()) {
            self.returned(core, project, run)?;
        }
        if self.running.is_none() && !self.rebase.pulling() {
            let words = owner_words(project, core.events_after(0));
            let now = std::time::Instant::now();
            let ready = |s: &Creation| s.due || words > s.words || s.retry_at.is_some_and(|at| at <= now);
            let due = self.sessions.iter().find(|(_, s)| ready(s));
            if let Some(number) = due.map(|(number, _)| number.clone()) {
                // Changed requirements at the limit get their own item, as the reviewed text's item no longer counts.
                let next = progress(project, core.events_after(0)).next();
                if let Some(step @ (Step::BaseVersion | Step::Structure)) = next {
                    raise_item(core, &self.folder, step)?;
                }
                self.start(core.events_after(0), project, number);
            }
        }
        let attempting = self.running.is_some();
        for (number, session) in &mut self.sessions {
            session.deliver(number, host, attempting);
        }
        let number = self.sessions.keys().max().cloned().unwrap_or_default();
        let mirror = self.mirror(core.events_after(0), &number);
        let busy = self.running.is_some();
        self.rebase
            .advance(core, project, &self.folder, &self.env, mirror, busy);
        // A failed review is told to a session: a returned run waits until one is known.
        let known = self.structure.as_ref().is_some_and(|run| run.is_finished())
            && self.take_latest(core.events_after(0), project, host);
        if let Some(run) = self.structure.take_if(|run| known && run.is_finished()) {
            self.structure_returned(core, project, run)?;
        }
        self.keep_structure(core, project, host)
    }

    fn carry_out_core_answer(&mut self, core: &mut Core, project: &str, host: &Host) {
        let events = core.events_after(0);
        let mirror = latest_creation(events, project).and_then(|number| self.mirror(events, number));
        if corehold::carry_out(core, &self.folder, project, &mirror)
            && self.take_latest(core.events_after(0), project, host)
        {
            for session in self.sessions.values_mut() {
                (session.due, session.refused) = (true, None);
            }
        }
    }

    /// Commits the structure file the creation session wrote once the template is finished; nothing when it is unchanged.
    fn commit_structure_edit(&self, events: &[Recorded], project: &str) -> Result<(), String> {
        let Some(number) =
            current(project, events).filter(|_| self.remote.is_none() && progress(project, events).next().is_none())
        else {
            return Ok(());
        };
        let (repo, _) = crate::projectfiles::read_local(&self.folder)?;
        let path = ".kapel/template/structure.toml";
        if core_git(&repo, &["status", "--porcelain", "--", path])?.is_empty() {
            return Ok(());
        }
        core_git(&repo, &["add", "--", path])?;
        let message = format!("structure: baseline {number}, waiting for review");
        let commit = [&AS_KAPEL[..], &["commit", "-q", "-m", &message, "--", path]].concat();
        core_git(&repo, &commit).map(drop)
    }

    /// The lost session and the messages it holds; given only once, so a refused continuation is not tried again.
    pub(crate) fn lost_mail(&mut self) -> Option<(String, String)> {
        if self.running.is_some() {
            return None;
        }
        let held = |number: &String| self.sessions.get(number).is_some_and(|s| !s.outbox.is_empty());
        let number = self.lost.take_if(|number| held(number))?;
        let message = self.sessions.get(&number)?.outbox.join("\n");
        Some((number, message))
    }

    /// Follows the session `new` that continues `old` and has taken its messages.
    pub(crate) fn followed(&mut self, old: &str, new: String) {
        if let Some(mut session) = self.sessions.remove(old) {
            session.outbox.clear();
            self.sessions.insert(new, session);
        }
    }

    /// After a core restart marks the latest creation session of an unfinished project due.
    fn take_up(&mut self, events: &[Recorded], project: &str) {
        // A creation edit left uncommitted before the restart is committed on the first advance.
        self.turn_over = true;
        let finished = progress(project, events).next().is_none();
        if finished && crate::viewpending::pending(events, project).is_none() {
            return;
        }
        if let Some(number) = latest_creation(events, project) {
            self.turn_ended(number);
            self.lost = Some(number.into());
        }
    }

    /// Tells every creation session once what a confirmed view changes; with no session it takes up the latest one.
    fn tell_view(&mut self, events: &[Recorded], project: &str, host: &Host) {
        let file = crate::projectfiles::read_local(&self.folder)
            .map_or("docs/requirements.md".into(), |(_, f)| f.requirements);
        let Some((id, text)) = crate::viewtell::message(events, project, &file) else {
            return;
        };
        if self.views_told.contains(&id) {
            return;
        }
        if !self.take_latest(events, project, host) {
            return;
        }
        for session in self.sessions.values_mut() {
            session.outbox.push(text.clone());
        }
        self.views_told.insert(id);
    }

    fn tell_refused(&mut self, core: &mut Core, project: &str, host: &Host) {
        withdraw_replaced_refusals(core, project);
        let refusal = open_refusal(&self.folder, core.events_after(0), project);
        let Some((seq, text, judged)) = refusal.filter(|(seq, ..)| !self.refused_told.contains(seq)) else {
            return;
        };
        if self.take_latest(core.events_after(0), project, host) {
            for session in self.sessions.values_mut() {
                (session.last, session.judged) = (Some(text.clone()), Some(judged.clone()));
                session.again(project, core.events_after(0));
            }
        } else {
            tell_owner_refused(core, project);
        }
        self.refused_told.insert(seq);
    }

    fn answer_late_writes(&mut self, core: &mut Core, project: &str, host: &Host) -> bool {
        let Some((text, judged)) = latewrites::answered(core, &self.folder, project) else {
            return false;
        };
        if self.take_latest(core.events_after(0), project, host) {
            for session in self.sessions.values_mut() {
                (session.last, session.judged) = (Some(text.clone()), Some(judged.clone()));
                session.again(project, core.events_after(0));
            }
        }
        true
    }

    fn settle_writes(&mut self, core: &mut Core, project: &str, told: bool) {
        // A failed commit leaves the files edited; the next turn end tries again.
        self.commit_structure_edit(core.events_after(0), project).ok();
        if told || self.remote.is_some() {
            return;
        }
        if let Err(error) = latewrites::settle(core, &self.folder, project) {
            eprintln!("kapel: the late writes of a session are not committed: {error}");
        }
        let events = core.events_after(0);
        if progress(project, events).next().is_some() {
            return;
        }
        let Some((_, text, _)) = open_refusal(&self.folder, events, project) else {
            return;
        };
        for session in self.sessions.values_mut() {
            let queued = session.outbox.iter().any(|message| message.starts_with(&text));
            if !queued && session.last.as_ref() == Some(&text) {
                session.again(project, events);
            }
        }
    }

    /// Tells the creation sessions once the owner's no with a reason on the open structure question, with the last
    /// findings, as the input of the next round; not when the file already differs from the reviewed text.
    fn tell_no(&mut self, events: &[Recorded], project: &str, host: &Host) {
        let Some(&digest) = structureheld::failed_digests(events, project).first() else {
            return;
        };
        let target = structure_target(digest);
        let Some(reason) = structureheld::refusal(events, project, &target).and_then(|word| word.reason) else {
            return;
        };
        let file = crate::projectfiles::read_local(&self.folder).and_then(|(repo, _)| {
            std::fs::read(repo.join(".kapel/template/structure.toml")).map_err(|e| e.to_string())
        });
        let key = format!("{target}\n{reason}");
        let same = file.is_ok_and(|text| format!("{:x}", Sha256::digest(text)) == digest);
        let accepted = structureheld::accepted(events, project);
        if !same || accepted || self.no_told.contains(&key) || !self.take_latest(events, project, host) {
            return;
        }
        let last = events
            .iter()
            .map(Recorded::event)
            .rfind(|e| e.project == project && e.kind == STRUCTURE_FAILED);
        let review = last
            .and_then(|e| e.data.as_ref()?["review"].as_str())
            .unwrap_or_default();
        let text = format!(
            "{review}\nThe owner said no: {reason}\nRewrite .kapel/template/structure.toml; the program reviews it again."
        );
        let judged = self.structure_text();
        for session in self.sessions.values_mut() {
            session.tell_judged(text.clone(), judged.clone());
        }
        self.no_told.insert(key);
    }

    fn structure_text(&self) -> Judged {
        Judged::now([self.folder.join(".kapel/template/structure.toml")])
    }

    /// With no session known takes up the latest creation session; tells whether a session is known now.
    fn take_latest(&mut self, events: &[Recorded], project: &str, host: &Host) -> bool {
        if self.sessions.is_empty() {
            let Some(number) = latest_creation(events, project) else {
                return false;
            };
            self.turn_ended(number);
            self.lost = Some(number.to_string()).filter(|number| !host.runs(number));
        }
        true
    }

    /// Tells the creation sessions once per stale baseline and records the structure update when its file is tied to it.
    fn keep_structure(&mut self, core: &mut Core, project: &str, host: &Host) -> Result<(), String> {
        let Some(stale) = stale(project, core.events_after(0)) else {
            return Ok(());
        };
        // At the round limit the owner's inbox item is open: only his word moves the file on.
        let waiting = waits_for_word(&self.folder, core.events_after(0), Step::Structure).is_some();
        // With no session the notice waits: announced stays, so a later turn tells it; so does an open question.
        if !waiting && self.announced < stale.baseline && self.take_latest(core.events_after(0), project, host) {
            self.announced = stale.baseline;
            for session in self.sessions.values_mut() {
                session.outbox.push(notice(&stale));
            }
        }
        if self.structure.is_some() || self.structure_at.is_some_and(|at| at > std::time::Instant::now()) || waiting {
            return Ok(());
        }
        // A missing or unreadable structure file only means the session has not written it yet.
        let Ok((repo, _)) = crate::projectfiles::read_local(&self.folder) else {
            return Ok(());
        };
        let Ok(text) = std::fs::read(repo.join(".kapel/template/structure.toml")) else {
            return Ok(());
        };
        let hash = format!("{:x}", Sha256::digest(text));
        let key = (hash.clone(), structureheld::accepted(core.events_after(0), project));
        if self.asked.replace(key.clone()) == Some(key) {
            return Ok(());
        }
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        let (folder, env, events) = (
            self.folder.clone(),
            Arc::clone(&self.env),
            core.events_after(0).to_vec(),
        );
        self.structure = Some(std::thread::spawn(move || {
            let mut journal = Vec::new();
            (hash, rerun_reviewed(&folder, &events, who, &env, &mut journal), journal)
        }));
        Ok(())
    }

    /// Records what the review thread of a structure update gave; a failed review is one round and is told.
    fn structure_returned(&mut self, core: &mut Core, project: &str, run: JoinHandle<Reviewed>) -> Result<(), String> {
        let (hash, result, journal) = run
            .join()
            .map_err(|_| "the structure review thread failed".to_string())?;
        for event in journal {
            let seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
            core.append(event_of(event, seq)).map_err(|e| format!("{e:?}"))?;
        }
        match result {
            Ok(Some(event)) => core.record(event).map(drop).map_err(|error| format!("{error:?}"))?,
            Err(text) if text.starts_with(REVIEW_FAILED) => {
                Self::record_failed_review(&self.folder, core, project, Step::Structure, &text, Some(&hash))?;
                raise_item(core, &self.folder, Step::Structure)?;
                // The question at the round limit is the owner's: the sessions get no findings meanwhile.
                if waits_for_word(&self.folder, core.events_after(0), Step::Structure).is_none() {
                    let judged = self.structure_text();
                    for session in self.sessions.values_mut() {
                        session.tell_judged(text.clone(), judged.clone());
                    }
                }
            }
            Err(_) => {
                // The reviewer gave no verdict: the same text is tried again after a pause.
                self.asked = None;
                self.structure_at = Some(std::time::Instant::now() + self.pause);
            }
            Ok(None) => {}
        }
        Ok(())
    }

    /// The device and folder of the session `number` when the project is on that ssh device.
    fn mirror(&self, events: &[Recorded], number: &str) -> Mirror {
        let remote = self.remote.as_ref()?;
        let entry = Registry::from_events(events).get(number).cloned()?;
        (entry.record.device == remote.device.id.as_str()).then(|| (Arc::clone(remote), entry.record.folder))
    }

    /// Starts an attempt of the session `number` on the next step, if one is left.
    fn start(&mut self, events: &[Recorded], project: &str, number: String) {
        let words = owner_words(project, events);
        let session = self.sessions.entry(number.clone()).or_default();
        (session.due, session.words, session.retry_at) = (false, words, None);
        let Some(step) = progress(project, events).next() else {
            return;
        };
        // At the round limit no new reviewer run starts: the owner's word on the inbox item decides.
        if matches!(step, Step::BaseVersion | Step::Structure) && waits_for_word(&self.folder, events, step).is_some() {
            return;
        }
        let (folder, env, refused) = (self.folder.clone(), Arc::clone(&self.env), session.refused.clone());
        let mirror = self.mirror(events, &number);
        let run = Running::start(folder, env, events.to_vec(), number, step, words, refused, mirror);
        self.running = Some(run);
    }

    /// Journals a failed review of the Base version or the Structure step as one round.
    fn record_failed_review(
        folder: &std::path::Path,
        core: &mut Core,
        project: &str,
        step: Step,
        review: &str,
        reviewed: Option<&str>,
    ) -> Result<(), String> {
        let (repo, file) = crate::projectfiles::read_local(folder)?;
        let (name, kind, key) = if step == Step::Structure {
            let name = ".kapel/template/structure.toml".into();
            (name, STRUCTURE_FAILED, "structure_sha256")
        } else {
            (file.requirements, "base_review_failed", "requirements_sha256")
        };
        let read = || std::fs::read(repo.join(&name)).map(|text| format!("{:x}", Sha256::digest(text)));
        let sha = reviewed.map_or_else(|| read().map_err(|error| error.to_string()), |sha| Ok(sha.to_owned()))?;
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        let data = serde_json::json!({ key: sha, "review": review });
        let event = Event {
            seq: 0,
            kind: kind.into(),
            project: project.into(),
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
        };
        core.record(event).map(drop).map_err(|error| format!("{error:?}"))
    }

    /// Tells the session once per set of paths what was not committed, and the owner which new files to remove (R-111).
    fn tell_left_out(&mut self, core: &mut Core, project: &str, number: &str, left: LeftOut) {
        let names: Vec<&str> = left.iter().map(|(path, _)| path.as_str()).collect();
        let created: Vec<&str> = left
            .iter()
            .filter(|(_, new)| *new)
            .map(|(path, _)| path.as_str())
            .collect();
        if !created.is_empty() {
            let created = created.join(", ");
            let id = format!("left-out/{project}/{:x}", Sha256::digest(&created));
            let title = format!(
                "An existing project's creation made new files; please remove them (the session has no shell): {created}"
            );
            gatenotice::raise(core, project, &id, &title, "creation");
        }
        let text = format!(
            "an existing project's creation changes no code; not committed: {}; write modified files back as they were",
            names.join(", ")
        );
        if self.left_told.insert(left) {
            let session = self.sessions.entry(number.into()).or_default();
            session.outbox.push(text);
        }
    }

    /// Applies what a finished attempt gave.
    fn returned(&mut self, core: &mut Core, project: &str, run: Running) -> Result<(), String> {
        let (number, step, words) = (run.number.clone(), run.step, run.words);
        let (tip, outcome) = run.join()?;
        let outcome = match outcome {
            Some(Attempt::LeftOut(left, inner)) => {
                self.tell_left_out(core, project, &number, left);
                Some(*inner)
            }
            other => other,
        };
        let outcome = match outcome {
            Some(Attempt::Missing(tools, inner)) => {
                record_missing_tools(core, project, &tools);
                Some(*inner)
            }
            other => other,
        };
        let mut age = None;
        let outcome = match outcome {
            Some(Attempt::Reviewed(journal, inner)) => {
                age = crate::depage::read(&journal);
                for event in journal {
                    let seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
                    core.append(event_of(event, seq)).map_err(|e| format!("{e:?}"))?;
                }
                Some(*inner)
            }
            other => other,
        };
        if step == Step::Principles && matches!(outcome, None | Some(Attempt::Done(_) | Attempt::Refused(_))) {
            corehold::handed_in(core, &self.folder, project);
        }
        let session = self.sessions.entry(number.clone()).or_default();
        if matches!(outcome, Some(Attempt::Refused(_) | Attempt::ReviewFailed(_))) {
            session.judged = Judged::of_step(&self.folder, step, &tip);
        }
        match outcome {
            Some(Attempt::Done(event)) if progress(project, core.events_after(0)).next() == Some(step) => {
                record_step_event(core, event)?;
                (session.last, session.judged) = (None, None);
                sort_after_step(core, &self.folder, project, step);
                if progress(project, core.events_after(0)).next().is_none() {
                    session.outbox.push(ALL_DONE.into());
                } else {
                    if progress(project, core.events_after(0)).next() == Some(Step::BaseVersion) {
                        raise_item(core, &self.folder, Step::BaseVersion)?;
                    }
                    self.start(core.events_after(0), project, number);
                }
            }
            Some(Attempt::Done(_) | Attempt::Reviewed(..) | Attempt::Missing(..) | Attempt::LeftOut(..)) => {}
            // Nothing changed since the refusal and the turn has ended: the session is told it again.
            None => session.again(project, core.events_after(0)),
            Some(Attempt::NotWritten) => session.not_written(project, core.events_after(0), step),
            Some(Attempt::WaitsWord) => {
                raise_item(core, &self.folder, step)?;
                session.waits(step);
            }
            Some(Attempt::Retry(text)) if text.lines().any(|line| line.ends_with(skeletonrun::LIMITER_BUSY)) => {
                if step == Step::Skeleton {
                    tell_busy_skeleton(core, project);
                }
                session.busy(self.pause);
            }
            Some(Attempt::Retry(text)) => session.retry(text, project, core.events_after(0), self.pause),
            Some(Attempt::ReviewFailed(text)) => {
                Self::record_failed_review(&self.folder, core, project, step, &text, None)?;
                raise_item(core, &self.folder, step)?;
                if step == Step::Structure && waits_for_word(&self.folder, core.events_after(0), step).is_some() {
                    (session.last, session.refused) = (None, None);
                    session.waits(step);
                } else {
                    session.refused(step, tip, words, text, project, core.events_after(0));
                }
            }
            Some(Attempt::Refused(text)) if step == Step::BaseVersion => {
                raise_item(core, &self.folder, step)?;
                session.refused(step, tip, words, text, project, core.events_after(0));
            }
            Some(Attempt::Refused(text)) => match age {
                Some(age) if age.only => {
                    record_skeleton_end(core, project, Some(1), &text);
                    crate::depage::raise(core, project, &age);
                    session.held(step, tip, words);
                }
                age => {
                    if step == Step::Skeleton {
                        tell_skeleton(core, project, &text);
                    }
                    if let Some(age) = age {
                        crate::depage::raise(core, project, &age);
                    }
                    session.refused(step, tip, words, text, project, core.events_after(0));
                }
            },
        }
        Ok(())
    }
}

/// Tells the owner once that a gate of the Skeleton step was not green; the end of `text` holds the failing output.
/// A refusal without check results is no gate end and tells nothing; it only ends a busy wait.
pub(crate) fn tell_skeleton(core: &mut Core, project: &str, text: &str) {
    // The notes with the outputs start on the second line, so only the first one names the problems of the parts;
    // a system check of the skeleton is named by the line that starts its note.
    let head = text.lines().next().unwrap_or_default();
    let check = |word: &str| {
        let mut notes = text.lines().filter(|line| line.starts_with(SYSTEM_CHECK));
        notes.any(|line| line.contains(word))
    };
    let exit = if head.contains("Red(") || check(": red") {
        Some(1)
    } else if head.contains("NoOutcome(") || check(": no result") {
        None
    } else {
        if gatenotice::busy_since(core, project, "skeleton", "Skeleton").is_some() {
            record_skeleton_end(core, project, None, text);
        }
        return;
    };
    if let Some(output) = record_skeleton_end(core, project, exit, text) {
        gatenotice::tell(core, project, "skeleton", "Skeleton", exit, &output);
    }
}

/// Records that the run limiter was busy for the Skeleton step; the owner is told only after a long wait.
pub(crate) fn tell_busy_skeleton(core: &mut Core, project: &str) {
    let text = format!("{NOT_STARTED}{LIMITER_BUSY}");
    if let Some(output) = record_skeleton_end(core, project, None, &text) {
        gatenotice::tell(core, project, "skeleton", "Skeleton", None, &output);
    }
}

/// Journals the end of a Skeleton attempt and gives the output as the journal holds it.
fn record_skeleton_end(core: &mut Core, project: &str, exit: Option<i32>, text: &str) -> Option<String> {
    // The journal replaces the secrets in the whole text, so the notice cuts a text that holds none (R-102).
    let mut event = program_event(project, "gate_step_output", None);
    event.data = Some(serde_json::json!({"step": "Skeleton", "exit": exit, "output": text}));
    match core.record(event) {
        Ok(recorded) => {
            let data = recorded.event().data.clone().unwrap_or_default();
            data["output"].as_str().map(str::to_owned)
        }
        Err(error) => {
            eprintln!("kapel: an event is not recorded: {error}");
            None
        }
    }
}

/// The number of the latest creation session of the project.
pub(crate) fn latest_creation<'a>(events: &'a [Recorded], project: &str) -> Option<&'a str> {
    let created = events.iter().rev().map(|r| r.event());
    let latest = created
        .filter(|e| e.kind == "session_created" && e.project == project)
        .filter_map(|e| e.data.as_ref()?.get("number")?.as_str());
    latest.into_iter().find(|number| number.starts_with("creation-"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire_steps::tests::Dir;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};

    /// Ends a turn of the session, advances until no attempt runs and gives the next step.
    fn turn(keeper: &mut StepKeeper, core: &mut Core, host: &Host) -> Result<Option<Step>, String> {
        keeper.turn_ended("creation-1");
        keeper.advance(core, "demo", host)?;
        while keeper.running.is_some() {
            std::thread::sleep(Duration::from_millis(10));
            keeper.advance(core, "demo", host)?;
        }
        Ok(progress("demo", core.events_after(0)).next())
    }

    #[test]
    fn written_steps_are_recorded_up_to_the_one_that_waits_for_the_word() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("keeper")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        let file = dir.0.join(".kapel/template/description.toml");
        let text = std::fs::read_to_string(&file)?;
        std::fs::remove_file(&file)?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Description));
        std::fs::write(&file, text)?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::ViewConfirmation));
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::ViewConfirmation));
        let events = core.events_after(0).iter();
        let items = events.filter(|r| r.event().kind == "inbox_item_added");
        assert_eq!(items.count(), 1);
        Ok(())
    }

    #[test]
    fn a_no_on_the_retelling_is_told_to_the_session_and_raises_no_second_item() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = Dir::new("keeper-no")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        // The journal is outside the commits, so that the main tip stays the same.
        std::fs::write(dir.0.join(".gitignore"), "*.jsonl\n")?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        let items = |core: &Core| {
            core.events_after(0)
                .iter()
                .filter(|r| r.event().kind == "inbox_item_added")
                .count()
        };
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::ViewConfirmation));
        assert_eq!(items(&core), 1);
        let (target, _) =
            waits_for_word(&dir.0, core.events_after(0), Step::ViewConfirmation).ok_or("no item waits")?;
        let subject = Subject {
            project: "demo".into(),
            target,
        };
        let reason = Some("too vague".into());
        let no = OwnerWord::new(WordKind::View, "no".into(), subject, 2, Some(Verdict::No), reason, None)
            .map_err(|e| format!("{e:?}"))?;
        kapel_wire::word::record_word(&mut core, &no)?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::ViewConfirmation));
        assert_eq!(items(&core), 1);
        assert!(keeper.sessions["creation-1"].refused.is_some());
        Ok(())
    }

    #[test]
    fn left_out_paths_are_told_to_the_session_and_the_owner_once() -> Result<(), Box<dyn std::error::Error>> {
        use kapel_project::card::ProjectKind;
        let dir = Dir::new("keeper-left-out")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        std::fs::write(dir.0.join("source.rs"), "old")?;
        crate::stepattempt::commit_folder(&dir.0, &[])?;
        let mut core = Core::open(&dir.0.join(".git/keeper.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let registered = crate::wire_register::register_event(&[], "demo", ProjectKind::Existing, who)?;
        core.record(registered.ok_or("registered")?.1)?;
        let created =
            serde_json::json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        // The journal of the test folder is not a change of the session.
        std::fs::write(dir.0.join(".git/info/exclude"), "journal.jsonl\n")?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        let told = |keeper: &StepKeeper| {
            let outbox = &keeper.sessions["creation-1"].outbox;
            let of_left = outbox.iter().filter(|text| text.contains("not committed"));
            of_left.cloned().collect::<Vec<_>>()
        };
        let file = dir.0.join(".kapel/template/description.toml");
        std::fs::write(&file, "not = [valid")?;
        turn(&mut keeper, &mut core, &host)?;
        assert!(told(&keeper).is_empty());
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        std::fs::write(dir.0.join("source.rs"), "new")?;
        std::fs::write(dir.0.join("added.rs"), "new")?;
        // Each changed description makes a new attempt with the same left-out paths.
        for text in ["still = [bad", "again = [bad"] {
            std::fs::write(&file, text)?;
            assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Description));
        }
        let message = "an existing project's creation changes no code; not committed: source.rs, added.rs; \
                       write modified files back as they were";
        assert_eq!(told(&keeper), [message]);
        let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        let title = &waiting[0].title;
        assert!(title.contains("remove") && title.contains("added.rs"), "{title}");
        assert!(!title.contains("source.rs"), "{title}");
        Ok(())
    }

    #[test]
    fn a_new_keeper_takes_up_the_creation_after_a_restart() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("keeper-restart")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        for (kind, data) in [
            ("session_created", serde_json::json!({"number": "creation-1"})),
            ("session_result", serde_json::json!({})),
        ] {
            let who = serde_json::json!({"role": "program", "session": "creation-1"});
            let event = serde_json::json!({"seq": 0, "kind": kind, "project": "demo", "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
        }
        let file = dir.0.join(".kapel/template/principles.toml");
        let text = std::fs::read_to_string(&file)?;
        std::fs::remove_file(&file)?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Principles));
        std::fs::write(&file, text)?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while progress("demo", core.events_after(0)).next() == Some(Step::Principles) && std::time::Instant::now() < end
        {
            keeper.advance(&mut core, "demo", &host)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_ne!(progress("demo", core.events_after(0)).next(), Some(Step::Principles));
        Ok(())
    }

    #[test]
    fn a_turn_without_a_change_is_told_the_refusal_again_at_most_three_times() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = Dir::new("keeper-again")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        std::fs::write(dir.0.join(".kapel/template/description.toml"), "not = [valid")?;
        // The journal is outside the commits, so that the main tip stays the same.
        std::fs::write(dir.0.join(".gitignore"), "*.jsonl\n")?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        for queued in [1, 2, 3, 3] {
            assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Description));
            let outbox = &keeper.sessions["creation-1"].outbox;
            assert_eq!(outbox.len(), queued);
            assert!(outbox.iter().all(|text| text == &outbox[0]));
        }
        Ok(())
    }

    #[test]
    fn an_owner_message_makes_the_keeper_try_a_refused_step_again() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("keeper-message")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        std::fs::write(dir.0.join(".kapel/template/description.toml"), "not = [valid")?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Description));
        assert!(keeper.sessions["creation-1"].refused.is_some());
        keeper.advance(&mut core, "demo", &host)?;
        assert!(keeper.running.is_none());
        let who = serde_json::json!({"role": "owner", "session": "creation-1"});
        let event = serde_json::json!({"seq": 0, "kind": "owner_message", "project": "demo", "who": who});
        core.record(serde_json::from_value(event)?)?;
        keeper.advance(&mut core, "demo", &host)?;
        assert!(keeper.running.is_some());
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn a_remote_keeper_pulls_the_device_folder_before_each_attempt() -> Result<(), Box<dyn std::error::Error>> {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef};
        let (dir, fixture) = (Dir::new("keeper-remote")?, Fixture::new("keeper-pull", LOCAL_SH));
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        let (device, file) = (fixture.0.join("device"), ".kapel/template/description.toml");
        let new = NewSession {
            device: "dev-a".into(),
            folder: device.display().to_string(),
            role: kapel_model::Role::Center,
            model: "model-a".into(),
            effort: Effort::High,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "demo".into(),
            package_version: "3".into(),
        };
        let record = SessionRecord::new(new, system, "creation-1".into())?;
        let event = serde_json::json!({"seq": 0, "kind": "session_created", "project": "demo", "who": {"role": "program"}, "data": record});
        core.record(serde_json::from_value(event)?)?;
        let text = std::fs::read_to_string(dir.0.join(file))?;
        let host = Host::new()?;
        let remote = Arc::new(fixture.remote());
        let mut keeper = StepKeeper::new_remote(dir.0.clone(), "claude".into(), Limiter::default(), remote);
        // The device folder does not exist yet: the pull fails and the attempt does not run on the local file.
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Description));
        assert!(
            keeper.sessions["creation-1"]
                .outbox
                .iter()
                .any(|text| text.contains("dev-a"))
        );
        std::fs::remove_file(dir.0.join(file))?;
        std::fs::create_dir_all(device.join(".kapel/template"))?;
        std::fs::write(device.join(file), text)?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::ViewConfirmation));
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn advance_makes_baseline_two_after_a_view_impact_with_changed_requirements()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::wire_rebaseline::tests::{based, core_of, stand_in, who};
        use kapel_journal::Event;
        use kapel_project::baselinelog::entries;
        use kapel_project::steplog::step_event;
        use kapel_wire::viewchange::{record_request, record_retelling};
        let dir = Dir::new("keeper-rebase")?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let claude = stand_in(&dir.0, "pass")?.claude;
        let mut keeper = StepKeeper::new(dir.0.clone(), claude, Limiter::default());
        let id = record_request(&mut core, "demo", "text").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "demo", &id, "told", &[1]).map_err(|e| format!("{e:?}"))?;
        let data = Some(serde_json::json!({ "id": id }));
        core.record(Event {
            kind: "view_impact".into(),
            data,
            ..step_event("demo", Step::BaseVersion, who())
        })?;
        let host = Host::new()?;
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while entries("demo", core.events_after(0)).len() < 2 && std::time::Instant::now() < end {
            keeper.advance(&mut core, "demo", &host)?;
            std::thread::sleep(Duration::from_millis(20));
        }
        let last = entries("demo", core.events_after(0)).pop().map(|e| e.number);
        assert_eq!(last, Some(2));
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_remote_keeper_rebaselines_after_pulling_the_view_change_and_retries_a_failed_pull()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use crate::wire_rebaseline::tests::{based, core_of, stand_in, who};
        use kapel_journal::Event;
        use kapel_project::baselinelog::entries;
        use kapel_project::steplog::step_event;
        use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef};
        use kapel_wire::viewchange::{record_request, record_retelling};
        let (dir, fixture) = (
            Dir::new("keeper-remote-rebase")?,
            Fixture::new("keeper-rebase-pull", LOCAL_SH),
        );
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let device = fixture.0.join("device");
        let new = NewSession {
            device: "dev-a".into(),
            folder: device.display().to_string(),
            role: kapel_model::Role::Center,
            model: "model-a".into(),
            effort: Effort::High,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "demo".into(),
            package_version: "3".into(),
        };
        let record = SessionRecord::new(new, system, "creation-1".into())?;
        let event = serde_json::json!({"seq": 0, "kind": "session_created", "project": "demo", "who": {"role": "program"}, "data": record});
        core.record(serde_json::from_value(event)?)?;
        let id = record_request(&mut core, "demo", "text").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "demo", &id, "told", &[1]).map_err(|e| format!("{e:?}"))?;
        let data = Some(serde_json::json!({ "id": id }));
        core.record(Event {
            kind: "view_impact".into(),
            data,
            ..step_event("demo", Step::BaseVersion, who())
        })?;
        let claude = stand_in(&dir.0, "pass")?.claude;
        let mut keeper = StepKeeper::new_remote(dir.0.clone(), claude, Limiter::default(), Arc::new(fixture.remote()));
        keeper.sessions.entry("creation-1".into()).or_default();
        let host = Host::new()?;
        // The device folder is missing: the step attempt ends and the keeper's own pull fails.
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while !(keeper.running.is_none() && !keeper.rebase.pulling() && keeper.rebase.blocked) {
            assert!(
                std::time::Instant::now() < end,
                "the keeper's pull did not fail in time"
            );
            keeper.advance(&mut core, "demo", &host)?;
            std::thread::sleep(Duration::from_millis(20));
        }
        for _ in 0..3 {
            keeper.advance(&mut core, "demo", &host)?;
            assert!(!keeper.rebase.pulling());
        }
        assert_eq!(entries("demo", core.events_after(0)).len(), 1);
        std::fs::create_dir_all(&device)?;
        let text = std::fs::read_to_string(dir.0.join("requirements.md"))?;
        std::fs::write(device.join("requirements.md"), format!("{text}\n"))?;
        keeper.rebase.turn_ended();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while entries("demo", core.events_after(0)).len() < 2 && std::time::Instant::now() < end {
            keeper.advance(&mut core, "demo", &host)?;
            std::thread::sleep(Duration::from_millis(20));
        }
        let last = entries("demo", core.events_after(0)).pop();
        assert_eq!(last.as_ref().map(|e| e.number), Some(2));
        let sha = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(format!("{text}\n")));
        assert_eq!(last.map(|e| e.sha), Some(sha));
        let head = crate::remoteclone::core_git(&dir.0, &["show", "HEAD:requirements.md"])?;
        assert_eq!(String::from_utf8(head)?, format!("{text}\n"));
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_base_version_waits_for_the_owners_yes_on_each_view_requirement() -> Result<(), Box<dyn std::error::Error>> {
        use crate::wire_rebaseline::tests::{based, stand_in};
        use kapel_link::Reply;
        use kapel_pages::{answer::answer, live::Live};
        use kapel_wire::inbox::waiting_from_events;
        struct NoLive;
        impl Live for NoLive {}
        let dir = Dir::new("keeper-view-base")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let view =
            "### R-001 Add\n- What: a task is added\n- Check: test: add one\n- Source: notes\n- Origin: owner's view\n";
        let derived =
            "### R-002 Keep\n- What: a task is kept\n- Check: test: keep one\n- Source: notes\n- Origin: derived\n";
        std::fs::write(dir.0.join("requirements.md"), format!("{view}{derived}"))?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        // The journal up to the requirements: the view confirmation passes in the first turn.
        for recorded in based(&dir, "old")?.iter().take(4) {
            core.record(recorded.event().clone())?;
        }
        let retelling = std::fs::read_to_string(dir.0.join(".kapel/template/retelling.toml"))?;
        let retelling: kapel_project::retelling::Retelling = toml::from_str(&retelling)?;
        for (kind, target) in [
            ("view", retelling.target()),
            ("stack", kapel_project::stack::StackRecord::target().to_string()),
        ] {
            let word = serde_json::json!({"kind": kind, "text": "yes", "at_ms": 1, "verdict": "yes",
                "subject": {"project": "demo", "target": target}});
            core.record(kapel_wire::word::word_event(&serde_json::from_value(word)?))?;
        }
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), stand_in(&dir.0, "pass")?.claude, Limiter::default());
        let reviews = |core: &Core| {
            core.events_after(0)
                .iter()
                .filter(|r| r.event().kind == "session_created")
                .count()
        };
        let reply = |keeper: &mut StepKeeper, core: &mut Core, reply: Reply| {
            let items = waiting_from_events(core.events_after(0));
            assert_eq!(items.len(), 1);
            let id = format!("inbox/{}", items[0].id);
            answer(core, &mut NoLive, &id, &reply, 1).map_err(|e| format!("{e:?}"))?;
            turn(keeper, core, &host)
        };
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::BaseVersion));
        let items = waiting_from_events(core.events_after(0));
        assert_eq!(items.len(), 1);
        assert!(format!("{items:?}").contains("R-001") && !format!("{items:?}").contains("R-002"));
        assert_eq!(reviews(&core), 0);
        let no = Reply::No {
            reason: "too wide".into(),
        };
        assert_eq!(reply(&mut keeper, &mut core, no)?, Some(Step::BaseVersion));
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        assert!(
            keeper.sessions["creation-1"]
                .outbox
                .iter()
                .any(|t| t.contains("R-001") && t.contains("too wide"))
        );
        std::fs::write(
            dir.0.join("requirements.md"),
            format!("{}{derived}", view.replace("is added", "is noted")),
        )?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        assert_eq!(reviews(&core), 2);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_failed_reviewer_run_is_tried_again_after_the_pause() -> Result<(), Box<dyn std::error::Error>> {
        use crate::wire_rebaseline::tests::{based, stand_in};
        let dir = Dir::new("keeper-retry")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut events = based(&dir, "old")?;
        events.pop();
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        for recorded in events {
            core.record(recorded.event().clone())?;
        }
        let (silent, pass) = (dir.0.join("a"), dir.0.join("b"));
        std::fs::create_dir_all(&silent)?;
        std::fs::create_dir_all(&pass)?;
        let (silent, pass) = (stand_in(&silent, "maybe")?.claude, stand_in(&pass, "pass")?.claude);
        let flag = dir.0.join("first-run");
        let script = format!(
            "#!/bin/sh\nif [ -e {0} ]; then exec {pass}; fi\n: > {0}\nexec {silent}\n",
            flag.display()
        );
        let claude = dir.0.join("claude-twice.sh");
        crate::testdir::write_exec(&claude, &script)?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), claude.to_string_lossy().into_owned(), Limiter::default());
        keeper.pause = Duration::from_millis(300);
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::BaseVersion));
        assert!(keeper.sessions["creation-1"].refused.is_none());
        assert!(keeper.sessions["creation-1"].retry_at.is_some());
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while progress("demo", core.events_after(0)).next() == Some(Step::BaseVersion)
            && std::time::Instant::now() < end
        {
            keeper.advance(&mut core, "demo", &host)?;
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(progress("demo", core.events_after(0)).next(), Some(Step::Stack));
        let told = keeper.sessions["creation-1"].told.len();
        assert_eq!(told, 1);
        // Two attempts, two review sessions: the second got a new number.
        let registry = Registry::from_events(core.events_after(0));
        let reviews = registry.list();
        assert_eq!(reviews.len(), 2);
        assert!(reviews.iter().all(|entry| entry.record.role == Role::Reviewer));
        let states: Vec<_> = reviews.iter().map(|entry| entry.state).collect();
        assert!(
            states.contains(&Some(kapel_sessions::SessionState::Error))
                && states.contains(&Some(kapel_sessions::SessionState::Finished))
        );
        let created = |e: &&Recorded| e.event().kind == "session_created" && e.event().project == "demo";
        assert_eq!(core.events_after(0).iter().filter(created).count(), 2);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn each_failed_review_on_changed_requirements_is_journaled_as_a_round() -> Result<(), Box<dyn std::error::Error>> {
        use crate::basereviewrounds::failed_rounds;
        use crate::wire_rebaseline::tests::{based, stand_in};
        let dir = Dir::new("keeper-rounds")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut events = based(&dir, "old")?;
        events.pop();
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        for recorded in events {
            core.record(recorded.event().clone())?;
        }
        let claude = stand_in(&dir.0, "fail")?.claude;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), claude, Limiter::default());
        let file = dir.0.join("requirements.md");
        for round in 1..=2 {
            assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::BaseVersion));
            assert_eq!(failed_rounds(core.events_after(0), "demo"), round);
            let text = std::fs::read_to_string(&file)?;
            std::fs::write(&file, format!("{text}\n"))?;
        }
        let kinds = core
            .events_after(0)
            .iter()
            .filter(|e| e.event().kind == "base_review_failed");
        assert_eq!(kinds.count(), 2);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn structure_failures_up_to_the_limit_raise_one_item_and_a_yes_passes() -> Result<(), Box<dyn std::error::Error>> {
        use crate::basereviewrounds::structure_failed_rounds;
        use crate::wire_rebaseline::tests::{based, stand_in};
        use kapel_metrics::settings::Settings;
        use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
        let dir = Dir::new("keeper-structure-limit")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let sha = format!("{:x}", Sha256::digest(std::fs::read(dir.0.join("requirements.md"))?));
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        for recorded in based(&dir, &sha)? {
            core.record(recorded.event().clone())?;
        }
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        core.record(kapel_project::steplog::step_event("demo", Step::Stack, who))?;
        let mut settings = Settings::default();
        let rounds = "base_review_rounds";
        kapel_wire::settingslog::change_setting(&mut core, &mut settings, "demo", rounds, 2, "owner", "t", 1)?;
        let claude = stand_in(&dir.0, "fail")?.claude;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), claude, Limiter::default());
        let items = |core: &Core| {
            let events = core.events_after(0).iter();
            events.filter(|r| r.event().kind == "inbox_item_added").count()
        };
        let file = dir.0.join(".kapel/template/structure.toml");
        for (round, raised) in [(1, 0), (2, 1), (2, 1)] {
            assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Structure));
            let failed = structure_failed_rounds(core.events_after(0), "demo");
            assert_eq!((failed, items(&core)), (round, raised));
            if raised == 0 {
                let text = std::fs::read_to_string(&file)?;
                std::fs::write(&file, format!("{text}\n"))?;
            }
        }
        let (target, _) = waits_for_word(&dir.0, core.events_after(0), Step::Structure).ok_or("no item waits")?;
        let rewrite = || std::fs::read_to_string(&file).and_then(|text| std::fs::write(&file, format!("{text}\n")));
        rewrite()?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Structure));
        assert_eq!(
            (structure_failed_rounds(core.events_after(0), "demo"), items(&core)),
            (2, 1)
        );
        assert_eq!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).len(), 1);
        let held = waits_for_word(&dir.0, core.events_after(0), Step::Structure);
        assert_eq!(held.map(|(held, _)| held).as_ref(), Some(&target));
        let subject = Subject {
            project: "demo".into(),
            target,
        };
        let yes = OwnerWord::new(WordKind::View, "yes".into(), subject, 2, Some(Verdict::Yes), None, None)
            .map_err(|e| format!("{e:?}"))?;
        kapel_wire::word::record_word(&mut core, &yes)?;
        rewrite()?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
        assert_eq!(structure_failed_rounds(core.events_after(0), "demo"), 0);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn at_the_round_limit_one_item_waits_and_no_third_review_runs() -> Result<(), Box<dyn std::error::Error>> {
        use crate::basereviewrounds::failed_rounds;
        use crate::wire_rebaseline::tests::{based, stand_in};
        use kapel_metrics::settings::Settings;
        use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
        let dir = Dir::new("keeper-limit")?;
        crate::remoteclone::core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let mut events = based(&dir, "old")?;
        events.pop();
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        for recorded in events {
            core.record(recorded.event().clone())?;
        }
        let mut settings = Settings::default();
        kapel_wire::settingslog::change_setting(
            &mut core,
            &mut settings,
            "demo",
            "base_review_rounds",
            2,
            "owner",
            "t",
            1,
        )?;
        let claude = stand_in(&dir.0, "fail")?.claude;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), claude, Limiter::default());
        let items = |core: &Core| {
            core.events_after(0)
                .iter()
                .filter(|r| r.event().kind == "inbox_item_added")
                .count()
        };
        for round in 1..=3 {
            assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::BaseVersion));
            assert_eq!(
                (failed_rounds(core.events_after(0), "demo"), items(&core)),
                (round.min(2), usize::from(round > 1))
            );
        }
        let (target, _) = waits_for_word(&dir.0, core.events_after(0), Step::BaseVersion).ok_or("no item waits")?;
        let subject = Subject {
            project: "demo".into(),
            target,
        };
        let no = OwnerWord::new(
            WordKind::View,
            "no".into(),
            subject,
            2,
            Some(Verdict::No),
            Some("no".into()),
            None,
        )
        .map_err(|e| format!("{e:?}"))?;
        kapel_wire::word::record_word(&mut core, &no)?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::BaseVersion));
        assert_eq!(failed_rounds(core.events_after(0), "demo"), 2);
        let before = waits_for_word(&dir.0, core.events_after(0), Step::BaseVersion).map(|w| w.0);
        std::fs::write(dir.0.join("requirements.md"), "changed after the limit")?;
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::BaseVersion));
        let after = waits_for_word(&dir.0, core.events_after(0), Step::BaseVersion).map(|w| w.0);
        assert_ne!(before, after);
        assert_eq!((failed_rounds(core.events_after(0), "demo"), items(&core)), (2, 2));
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_stale_structure_is_announced_once_and_updated_when_its_file_is_tied() -> Result<(), Box<dyn std::error::Error>>
    {
        structure_update("pass")
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_structure_update_that_fails_its_review_is_a_round_told_once_and_not_reviewed_again()
    -> Result<(), Box<dyn std::error::Error>> {
        structure_update("fail")
    }

    #[cfg(target_os = "linux")]
    fn structure_keeper(
        name: &str,
        verdict: &str,
    ) -> Result<(crate::testdir::TestDir, Core, StepKeeper), Box<dyn std::error::Error>> {
        use crate::structurestale::tests::{baseline, setup};
        use crate::viewpending::view_why;
        use crate::wire_rebaseline::tests::stand_in;
        let (dir, mut core) = setup(name)?;
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.to_path_buf(), "claude".into(), Limiter::default());
        keeper.env = Arc::new(stand_in(&dir, verdict)?);
        keeper.turn_ended("creation-1");
        baseline(&mut core, 2, &view_why("view-1"))?;
        for _ in 0..2 {
            keeper.advance(&mut core, "p", &host)?;
        }
        let outbox = &keeper.sessions["creation-1"].outbox;
        assert_eq!(outbox.iter().filter(|text| text.contains("R-001")).count(), 1);
        std::fs::create_dir_all(dir.join(".kapel/template"))?;
        let project = "name = \"p\"\nplan = \"plan.toml\"\nrequirements = \"r.md\"\nmain_branch = \"main\"\nunits_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\nroles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let diagram = "text = \"d\"\nbaseline = 2";
        let structure = format!("[system_in_environment]\n{diagram}\n[major_parts]\n{diagram}");
        for (name, text) in [
            (".kapel/project.toml", project),
            ("plan.toml", "wave = 1"),
            ("r.md", ""),
            (".kapel/template/structure.toml", &structure),
        ] {
            std::fs::write(dir.join(name), text)?;
        }
        Ok((dir, core, keeper))
    }

    /// Advances the keeper until `done` holds or a minute has passed, then a few turns more.
    #[cfg(target_os = "linux")]
    fn drive(
        keeper: &mut StepKeeper,
        core: &mut Core,
        done: impl Fn(&StepKeeper, &Core) -> bool,
    ) -> Result<(), String> {
        let host = Host::new().map_err(|e| format!("{e:?}"))?;
        let end = std::time::Instant::now() + Duration::from_secs(60);
        while !done(keeper, core) && std::time::Instant::now() < end {
            keeper.advance(core, "p", &host)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        keeper.advance(core, "p", &host)
    }

    #[cfg(target_os = "linux")]
    fn count(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    #[cfg(target_os = "linux")]
    fn structure_update(verdict: &str) -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut keeper) = structure_keeper(&format!("keeper-structure-{verdict}"), verdict)?;
        drive(&mut keeper, &mut core, |k, _| {
            k.structure.is_none() && k.asked.is_some()
        })?;
        assert_eq!(count(&core, "structure_updated"), usize::from(verdict == "pass"));
        let outbox = &keeper.sessions["creation-1"].outbox;
        assert_eq!(outbox.len(), 1 + usize::from(verdict == "fail"));
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_turn_end_commits_the_structure_file_of_a_finished_template() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core, mut keeper) = structure_keeper("keeper-structure-commit", "pass")?;
        let git = |args: &[&str]| core_git(&dir, &[&AS_KAPEL[..], args].concat());
        git(&["init", "-q", "-b", "main"])?;
        keeper.turn_ended("creation-1");
        keeper.advance(&mut core, "p", &Host::new()?)?;
        let last = git(&["log", "-1", "--format=%s"])?;
        assert_eq!(
            String::from_utf8_lossy(&last).trim(),
            "structure: baseline 2, waiting for review"
        );
        assert!(git(&["status", "--porcelain", "--", ".kapel/template"])?.is_empty());
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_fresh_keeper_commits_a_dirty_structure_file_on_its_first_advance() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core, old) = structure_keeper("keeper-structure-fresh", "pass")?;
        let mut keeper = StepKeeper::new(dir.to_path_buf(), "claude".into(), Limiter::default());
        keeper.env = old.env.clone();
        let git = |args: &[&str]| core_git(&dir, &[&AS_KAPEL[..], args].concat());
        git(&["init", "-q", "-b", "main"])?;
        keeper.advance(&mut core, "p", &Host::new()?)?;
        let last = git(&["log", "-1", "--format=%s"])?;
        assert_eq!(
            String::from_utf8_lossy(&last).trim(),
            "structure: baseline 2, waiting for review"
        );
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_reviewer_that_gives_no_verdict_is_asked_again_about_the_same_text() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut keeper) = structure_keeper("keeper-structure-none", "maybe")?;
        keeper.pause = Duration::ZERO;
        drive(&mut keeper, &mut core, |_, c| count(c, "session_created") >= 2)?;
        assert!(count(&core, "session_created") >= 2);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn at_the_limit_one_item_waits_and_only_the_owners_yes_records_the_structure()
    -> Result<(), Box<dyn std::error::Error>> {
        use kapel_word::{OwnerWord, Subject, WordKind};
        let (dir, mut core, mut keeper) = structure_keeper("keeper-structure-limit", "fail")?;
        let file = dir.join(".kapel/template/structure.toml");
        let failed = |n| move |k: &StepKeeper, c: &Core| k.structure.is_none() && count(c, STRUCTURE_FAILED) == n;
        for round in 1..=4 {
            drive(&mut keeper, &mut core, failed(round))?;
            if round < 4 {
                let text = std::fs::read_to_string(&file)?;
                std::fs::write(&file, format!("{text}\n# {round}"))?;
            }
        }
        let (target, _) = waits_for_word(&dir, core.events_after(0), Step::Structure).ok_or("no item waits")?;
        let items = |c: &Core| {
            let added = c
                .events_after(0)
                .iter()
                .filter(|r| r.event().kind == "inbox_item_added");
            added
                .filter(|r| r.event().data.as_ref().is_some_and(|d| d["subject"] == target.as_str()))
                .count()
        };
        assert_eq!(items(&core), 1);
        let word = |text: &str, seq, verdict| {
            let subject = Subject {
                project: "p".into(),
                target: target.clone(),
            };
            OwnerWord::new(WordKind::View, text.into(), subject, seq, Some(verdict), None, None)
        };
        kapel_wire::word::record_word(&mut core, &word("no", 2, Verdict::No).map_err(|e| format!("{e:?}"))?)?;
        drive(&mut keeper, &mut core, |_, _| true)?;
        assert_eq!(count(&core, "structure_updated"), 0);
        assert_eq!(items(&core), 1);
        kapel_wire::word::record_word(&mut core, &word("yes", 3, Verdict::Yes).map_err(|e| format!("{e:?}"))?)?;
        drive(&mut keeper, &mut core, |_, c| count(c, "structure_updated") == 1)?;
        assert_eq!(count(&core, "structure_updated"), 1);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn at_the_structure_limit(
        name: &str,
    ) -> Result<(crate::testdir::TestDir, Core, StepKeeper, String, usize), String> {
        let (dir, mut core, mut keeper) = structure_keeper(name, "fail").map_err(|e| e.to_string())?;
        let file = dir.join(".kapel/template/structure.toml");
        let mut told = 0;
        for round in 1..=4 {
            drive(&mut keeper, &mut core, |k, c| {
                k.structure.is_none() && count(c, STRUCTURE_FAILED) == round
            })?;
            if round == 3 {
                told = keeper.sessions["creation-1"].outbox.len();
            }
            if round < 4 {
                let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                std::fs::write(&file, format!("{text}\n# {round}")).map_err(|e| e.to_string())?;
            }
        }
        let (target, _) = waits_for_word(&dir, core.events_after(0), Step::Structure).ok_or("no item waits")?;
        Ok((dir, core, keeper, target, told))
    }

    #[cfg(target_os = "linux")]
    fn owner_says(core: &mut Core, target: &str, text: &str, verdict: kapel_word::Verdict) -> Result<(), String> {
        let subject = kapel_word::Subject {
            project: "p".into(),
            target: target.into(),
        };
        let kind = kapel_word::WordKind::View;
        let reason = (verdict == kapel_word::Verdict::No).then(|| text.to_string());
        let word = kapel_word::OwnerWord::new(kind, text.into(), subject, 2, Some(verdict), reason, None)
            .map_err(|e| format!("{e:?}"))?;
        kapel_wire::word::record_word(core, &word)
            .map(drop)
            .map_err(|e| e.to_string())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn at_the_limit_the_session_gets_no_findings_and_a_no_with_a_reason_is_told_once() -> Result<(), String> {
        let (dir, mut core, mut keeper, target, told) = at_the_structure_limit("keeper-held-no")?;
        let outbox = |k: &StepKeeper| k.sessions["creation-1"].outbox.clone();
        assert!(told > 0 && outbox(&keeper).iter().all(|text| !text.contains(REVIEW_FAILED)));
        owner_says(&mut core, &target, "too coarse", kapel_word::Verdict::No)?;
        for _ in 0..2 {
            drive(&mut keeper, &mut core, |_, _| true)?;
        }
        let said = |k: &StepKeeper| outbox(k).iter().filter(|text| text.contains("too coarse")).count();
        assert_eq!((said(&keeper), count(&core, STRUCTURE_FAILED)), (1, 4));
        let file = dir.join(".kapel/template/structure.toml");
        let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        std::fs::write(&file, format!("{text}\n# rewritten")).map_err(|e| e.to_string())?;
        drive(&mut keeper, &mut core, |k, c| {
            k.structure.is_none() && count(c, STRUCTURE_FAILED) == 5
        })?;
        assert_eq!((said(&keeper), count(&core, STRUCTURE_FAILED)), (0, 5));
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_yes_then_a_rewritten_structure_committed_starts_no_new_review() -> Result<(), String> {
        let (dir, mut core, mut keeper, target, _) = at_the_structure_limit("keeper-held-yes")?;
        let items = |c: &Core| count(c, "inbox_item_added");
        let before = items(&core);
        owner_says(&mut core, &target, "yes", kapel_word::Verdict::Yes)?;
        let file = dir.join(".kapel/template/structure.toml");
        let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        std::fs::write(&file, format!("{text}\n# rewritten")).map_err(|e| e.to_string())?;
        let git = |args: &[&str]| core_git(&dir, &[&AS_KAPEL[..], args].concat());
        git(&["init", "-q", "-b", "main"])?;
        git(&["add", ".kapel/template/structure.toml"])?;
        git(&["commit", "-q", "-m", "rewrite structure"])?;
        keeper.turn_ended("creation-1");
        drive(&mut keeper, &mut core, |_, c| count(c, "structure_updated") == 1)?;
        assert_eq!(count(&core, "structure_updated"), 1);
        assert_eq!((count(&core, STRUCTURE_FAILED), items(&core)), (4, before));
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_red_skeleton_is_told_to_the_owner_once() -> Result<(), Box<dyn std::error::Error>> {
        use crate::wire_skeleton::tests::commit_skeleton;
        use kapel_project::steplog::step_event;
        let dir = Dir::new("keeper-skeleton")?;
        // The word is not in the command text, so only the output can hold it.
        commit_skeleton(&dir.0, ["printf '%s%s\\n' bro ken; exit 1", "true", "true"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        for step in Step::all().into_iter().take_while(|step| *step != Step::Skeleton) {
            core.record(step_event("demo", step, who.clone()))?;
        }
        let host = Host::new()?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        for _ in 0..2 {
            assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
            let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
            assert_eq!(waiting.len(), 1);
            assert!(waiting[0].id.starts_with("gate/demo/skeleton/Skeleton/"));
            let title = &waiting[0].title;
            assert!(title.starts_with("Gate red: skeleton, step Skeleton\n"), "{title}");
            assert!(title.contains("broken"), "{title}");
        }
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_busy_skeleton_attempt_is_journaled_and_not_told_at_once() -> Result<(), Box<dyn std::error::Error>> {
        use crate::wire_skeleton::tests::commit_skeleton;
        use kapel_project::steplog::step_event;
        let dir = Dir::new("keeper-skeleton-busy")?;
        commit_skeleton(&dir.0, ["true", "true", "true"])?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        let who = program_event("demo", "x", None).who;
        for step in Step::all().into_iter().take_while(|step| *step != Step::Skeleton) {
            core.record(step_event("demo", step, who.clone()))?;
        }
        let limiter = Limiter {
            prefix: ["sh", "-c", "exit 78"].map(str::to_owned).to_vec(),
            ..Limiter::default()
        };
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), limiter);
        assert_eq!(turn(&mut keeper, &mut core, &Host::new()?)?, Some(Step::Skeleton));
        assert!(gatenotice::busy_since(&core, "demo", "skeleton", "Skeleton").is_some());
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }

    #[test]
    fn a_secret_at_the_cut_of_the_skeleton_notice_leaves_no_piece() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("keeper-notice-secret")?;
        let pairs = vec![("api_key".to_owned(), "s3cr3t-value".to_owned())];
        let mut core = Core::open_with_secrets(&dir.0.join("keeper.jsonl"), pairs)?;
        // The limit of the notice falls inside the secret.
        let text = format!("refused: [Red(Build)]\ns3cr3t-value{}", "y".repeat(595));
        tell_skeleton(&mut core, "demo", &text);
        let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert!(!waiting[0].title.contains("value"), "{}", waiting[0].title);
        Ok(())
    }

    #[test]
    fn only_a_refusal_with_check_results_raises_the_gate_notice() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("keeper-notice-kind")?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        for text in [
            "the skeleton step needs the sandbox: not on Windows",
            "cannot pull the folder from dev-a",
            "step Skeleton refused: skeleton checks not green: signs:python; []",
        ] {
            tell_skeleton(&mut core, "demo", text);
        }
        assert!(kapel_wire::inbox::waiting_from_events(core.events_after(0)).is_empty());
        let text = format!("refused: skeleton checks not green: a; []\n{SYSTEM_CHECK}a: no result; late");
        tell_skeleton(&mut core, "demo", &text);
        let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert!(
            waiting[0].title.starts_with("Gate has no result: "),
            "{}",
            waiting[0].title
        );
        Ok(())
    }

    #[test]
    fn a_pending_view_is_told_once_to_each_session_and_to_none_when_there_is_none()
    -> Result<(), Box<dyn std::error::Error>> {
        let (dir, core) = crate::viewtell::tests::told_view("keeper", true, false)?;
        let mut keeper = StepKeeper::new(dir.join("none"), "claude".into(), Limiter::default());
        let host = Host::new()?;
        keeper.tell_view(core.events_after(0), "p", &host);
        assert!(keeper.views_told.is_empty());
        keeper.turn_ended("creation-1");
        keeper.turn_ended("creation-2");
        for _ in 0..2 {
            keeper.tell_view(core.events_after(0), "p", &host);
        }
        assert!(keeper.sessions.values().all(|s| s.outbox.len() == 1));
        assert!(
            keeper
                .sessions
                .values()
                .all(|s| s.outbox[0].contains("docs/requirements.md"))
        );
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_turn_end_with_an_edited_requirements_file_commits_it_once_for_the_pending_view()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::wire_rebaseline::tests::{based, core_of, stand_in, who};
        use kapel_project::steplog::step_event;
        use kapel_wire::viewchange::{record_request, record_retelling};
        let dir = Dir::new("keeper-view-commit")?;
        core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let git = |args: &[&str]| core_git(&dir.0, &[&AS_KAPEL[..], args].concat());
        git(&["add", "-A", "--", "requirements.md", ".kapel"])?;
        git(&["commit", "-q", "-m", "first"])?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        let id = record_request(&mut core, "demo", "text").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "demo", &id, "told", &[1]).map_err(|e| format!("{e:?}"))?;
        let data = Some(serde_json::json!({ "id": id }));
        core.record(Event {
            kind: "view_impact".into(),
            data,
            ..step_event("demo", Step::BaseVersion, who())
        })?;
        let mut keeper = StepKeeper::new(dir.0.clone(), stand_in(&dir.0, "fail")?.claude, Limiter::default());
        let host = Host::new()?;
        let commits = || -> Result<String, String> {
            Ok(String::from_utf8_lossy(&git(&["rev-list", "--count", "HEAD", "--", "requirements.md"])?).into())
        };
        let status = || -> Result<Vec<u8>, String> {
            git(&[
                "status",
                "--porcelain",
                "--untracked-files=no",
                "--",
                ".",
                ":!journal.jsonl",
            ])
        };
        keeper.turn_ended("creation-1");
        keeper.advance(&mut core, "demo", &host)?;
        while keeper.running.is_some() {
            std::thread::sleep(Duration::from_millis(10));
            keeper.advance(&mut core, "demo", &host)?;
        }
        let before: usize = commits()?.trim().parse()?;
        let text = std::fs::read_to_string(dir.0.join("requirements.md"))?;
        std::fs::write(dir.0.join("requirements.md"), format!("{text}\nmore\n"))?;
        for _ in 0..2 {
            keeper.turn_ended("creation-1");
            keeper.advance(&mut core, "demo", &host)?;
            assert_eq!(
                (commits()?.trim().parse::<usize>()?, status()?.is_empty()),
                (before + 1, true)
            );
        }
        let subject = git(&["log", "--format=%s", "--", "requirements.md"])?;
        let expected = format!("requirements: the owner's view {id}, waiting for review\nfirst\n");
        assert_eq!(String::from_utf8(subject)?, expected);
        Ok(())
    }

    /// Records the creation session `number` of the project, with its template finished when `finish` is set.
    fn add_session(
        core: &mut Core,
        project: &str,
        number: &str,
        finish: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        let base = kapel_project::steplog::step_event(project, Step::BaseVersion, who);
        for step in Step::all()
            .into_iter()
            .skip_while(|step| *step != Step::Stack)
            .filter(|_| finish)
        {
            let who = base.who.clone();
            core.record(kapel_project::steplog::step_event(project, step, who))?;
        }
        let data = Some(serde_json::json!({"number": number}));
        core.record(Event {
            kind: "session_created".into(),
            data,
            ..base
        })?;
        Ok(())
    }

    #[test]
    fn a_keeper_without_a_session_is_idle_and_one_with_a_session_is_not() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core) = crate::viewtell::tests::told_view("keeper-idle", false, false)?;
        let mut keeper = StepKeeper::new(dir.join("none"), "claude".into(), Limiter::default());
        assert!(!keeper.idle());
        keeper.advance(&mut core, "p", &Host::new()?)?;
        assert!(keeper.idle());
        keeper.turn_ended("creation-1");
        assert!(!keeper.idle());
        Ok(())
    }

    #[test]
    fn a_finished_template_with_a_pending_view_takes_up_the_latest_creation_session()
    -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core) = crate::viewtell::tests::told_view("keeper-takeup", true, false)?;
        add_session(&mut core, "p", "creation-1", true)?;
        add_session(&mut core, "p", "creation-2", false)?;
        let mut keeper = StepKeeper::new(dir.join("none"), "claude".into(), Limiter::default());
        keeper.advance(&mut core, "p", &Host::new()?)?;
        assert_eq!(keeper.lost.as_deref(), Some("creation-2"));
        let outbox = &keeper.sessions["creation-2"].outbox;
        assert!(outbox.iter().any(|text| text.contains("Blue it is")));
        Ok(())
    }

    #[test]
    fn a_view_confirmed_while_the_core_runs_takes_up_the_latest_creation_session()
    -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core) = crate::viewtell::tests::told_view("keeper-late", false, false)?;
        add_session(&mut core, "p", "creation-1", true)?;
        let mut keeper = StepKeeper::new(dir.join("none"), "claude".into(), Limiter::default());
        let host = Host::new()?;
        keeper.advance(&mut core, "p", &host)?;
        assert!(keeper.lost.is_none() && keeper.sessions.is_empty());
        let event = Event {
            kind: "view_impact".into(),
            data: Some(serde_json::json!({"id": "view-1"})),
            ..kapel_project::steplog::step_event("p", Step::BaseVersion, core.events_after(0)[0].event().who.clone())
        };
        core.record(event)?;
        keeper.advance(&mut core, "p", &host)?;
        assert_eq!(keeper.lost.as_deref(), Some("creation-1"));
        let outbox = &keeper.sessions["creation-1"].outbox;
        assert!(outbox.iter().any(|text| text.contains("Blue it is")));
        Ok(())
    }

    #[test]
    fn only_the_newest_refusal_is_told_while_the_requirements_keep_its_text() -> Result<(), Box<dyn std::error::Error>>
    {
        let (dir, mut core) = crate::viewtell::tests::told_view("keeper-refused", false, true)?;
        add_session(&mut core, "p", "creation-1", true)?;
        std::fs::create_dir_all(dir.join(".kapel"))?;
        let project = "name = \"p\"\nplan = \"plan.toml\"\nrequirements = \"r.md\"\nmain_branch = \"main\"\nunits_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\nroles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        for (name, text) in [
            (".kapel/project.toml", project),
            ("plan.toml", "wave = 1"),
            ("r.md", "text"),
        ] {
            std::fs::write(dir.join(name), text)?;
        }
        let sha = format!("{:x}", Sha256::digest("text"));
        let who = core.events_after(0)[0].event().who.clone();
        for review in ["first flaw", "second flaw", "newest flaw"] {
            let event = Event {
                kind: "rebaseline_refused".into(),
                data: Some(serde_json::json!({"requirements_sha256": sha, "review": review})),
                ..kapel_project::steplog::step_event("p", Step::BaseVersion, who.clone())
            };
            core.record(event)?;
        }
        let host = Host::new()?;
        let mut fresh = StepKeeper::new(dir.to_path_buf(), "claude".into(), Limiter::default());
        for _ in 0..2 {
            fresh.tell_refused(&mut core, "p", &host);
        }
        let outbox = &fresh.sessions["creation-1"].outbox;
        assert_eq!(outbox.len(), 1);
        assert!(outbox[0].contains("newest flaw") && outbox[0].contains("reviews them again"));
        std::fs::write(dir.join("r.md"), "changed")?;
        let mut changed = StepKeeper::new(dir.to_path_buf(), "claude".into(), Limiter::default());
        changed.tell_refused(&mut core, "p", &host);
        assert!(changed.sessions.values().all(|session| session.outbox.is_empty()));
        std::fs::write(dir.join("r.md"), "text")?;
        let made = Event {
            kind: "baseline_made".into(),
            data: Some(serde_json::json!({"number": 3, "requirements_sha256": sha})),
            ..kapel_project::steplog::step_event("p", Step::BaseVersion, who)
        };
        core.record(made)?;
        let mut answered = StepKeeper::new(dir.to_path_buf(), "claude".into(), Limiter::default());
        answered.tell_refused(&mut core, "p", &host);
        assert!(answered.sessions.values().all(|session| session.outbox.is_empty()));
        Ok(())
    }

    #[test]
    fn a_finished_template_without_a_pending_view_takes_up_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core) = crate::viewtell::tests::told_view("keeper-takeup-none", false, false)?;
        add_session(&mut core, "p", "creation-1", true)?;
        let mut keeper = StepKeeper::new(dir.join("none"), "claude".into(), Limiter::default());
        keeper.take_up(core.events_after(0), "p");
        assert!(keeper.lost.is_none() && keeper.sessions.is_empty());
        Ok(())
    }

    #[test]
    fn an_unfinished_project_takes_up_its_latest_creation_session() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("keeper-takeup-open")?;
        let mut core = Core::open(&dir.0.join("keeper.jsonl"))?;
        let mut seeded = kapel_journal::read_all(&dir.0.join("journal.jsonl"))?.events;
        core.record(seeded.remove(0).event().clone())?;
        add_session(&mut core, "demo", "creation-1", false)?;
        let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
        keeper.take_up(core.events_after(0), "demo");
        assert_eq!(keeper.lost.as_deref(), Some("creation-1"));
        assert!(keeper.sessions["creation-1"].due);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_stale_structure_without_a_session_waits_for_the_creation_session() -> Result<(), Box<dyn std::error::Error>> {
        use crate::structurestale::tests::{baseline, setup};
        let (dir, mut core) = setup("keeper-stale-waits")?;
        add_session(&mut core, "p", "creation-1", false)?;
        let mut keeper = StepKeeper::new(dir.join("none"), "claude".into(), Limiter::default());
        let host = Host::new()?;
        keeper.advance(&mut core, "p", &host)?;
        assert!(keeper.sessions.is_empty());
        baseline(&mut core, 2, &crate::viewpending::view_why("view-1"))?;
        keeper.advance(&mut core, "p", &host)?;
        let outbox = &keeper.sessions["creation-1"].outbox;
        assert!(outbox.iter().any(|text| text.contains("R-001")));
        Ok(())
    }
}
