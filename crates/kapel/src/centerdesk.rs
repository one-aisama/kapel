//! The center desk: one center session at a time answers waiting units and ended waves (R-014, R-091, R-039, R-043).

use crate::centerlaunch::{CenterParts, launch_center, launch_prompted};
use crate::quiet::Quiet;
use crate::sessionnumbers::next_name;
use crate::viewdesk::{self, ViewCall};
use kapel_core::core::Core;
use kapel_core::failures::core_started;
use kapel_gate::counter::{CounterAction, StuckReason};
use kapel_journal::{Event, Recorded};
use kapel_plan::{PlanFile, UsageReading};
use kapel_sessions::{SessionRecord, SessionState, created_event};
use kapel_wire::buildloop::Signal;
use kapel_wire::centerapply::{ApplyError, give_up};
use kapel_wire::centerask::withdraw_unplanned_questions;
use kapel_wire::centerbreaker::tripped;
use kapel_wire::centercase::{Case, open_cases};
use kapel_wire::centerfacts::case_prompt;
use kapel_wire::centerhandover::{HandoverError, another_open, start_next_center};
use kapel_wire::centerheld::record_exhausted_items;
use kapel_wire::centerreply::{Reply, handle_answer};
use kapel_wire::centerreports::{mark_read, reports_text};
use kapel_wire::centerstale::withdraw_stale_items;
use kapel_wire::centerturn::{CenterRef, CenterTurn, center_turn};
use kapel_wire::connlimit::limited_connections;
use kapel_wire::freshrun::build_of;
use kapel_wire::handovertext::handover_text;
use kapel_wire::inbox::{record_item, waiting_from_events, withdrawn_event};
use kapel_wire::reportcase::{self, Report};
use kapel_wire::reviewcounter::review_counter;
use kapel_wire::session::{record_created, registry_of};
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::subcentercase::case_owner;
use kapel_wire::subcenterreport::unread_reports;
use kapel_wire::systemcounters::count_system_counters;
use kapel_wire::unitcounter::counter_settings;
use kapel_wire::viewchange::ViewRequest;
use kapel_wire::waveanswer;
use kapel_wire::wavereview::{self, Review};
use kapel_wire::withdraw_notes_items;
use kapel_word::{InboxItem, InboxKind};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Why a launched center session was not recorded.
enum Launch {
    /// Another central session of the project is still open: the case waits.
    Busy,
    Failed(String),
}

impl From<Launch> for String {
    fn from(launch: Launch) -> String {
        match launch {
            Launch::Busy => HandoverError::AnotherOpen(String::new()).to_string(),
            Launch::Failed(reason) => reason,
        }
    }
}

/// How long a quiet journal may go unlooked at: the turn and the limits depend on the clock.
const QUIET_CAP: Duration = Duration::from_secs(5);

/// What a center session is called about.
enum Subject {
    Unit(Case),
    Wave(Review),
    Report(Report),
}

/// Starts a center session for a waiting unit or an ended wave and takes its answer; never more than one at a time.
pub struct CenterDesk {
    parts: CenterParts,
    stop_percent: u32,
    /// The one open call: the session number, its subject and whether it was nudged once.
    open: Option<(String, Subject, bool)>,
    /// The open call about a changed view; never open beside a case call.
    view: Option<ViewCall>,
    /// The last journal seq and plan unit count at which the exhausted-items pass found nothing to record.
    checked: Option<(u64, usize)>,
    /// The open cases and pending reviews with the journal seq and plan unit count they were folded at.
    folded: Option<((u64, usize), Folded)>,
    /// How many times the journal was folded into cases and reviews.
    #[cfg(test)]
    folds: usize,
    /// The clock of the desk in milliseconds; tests set it, otherwise the system time is read.
    #[cfg(test)]
    clock: Option<u64>,
    /// How many full passes of `advance` ran.
    #[cfg(test)]
    passes: usize,
    /// When the journal has not moved since a pass that started and closed nothing, the pass is skipped (R-010).
    quiet: Quiet,
    /// Whether the stale owner items of the project were withdrawn in this core run.
    swept: bool,
}

/// What one fold of the journal found: the open cases, the pending wave review and the pending report.
struct Folded {
    cases: Vec<Case>,
    review: Option<Review>,
    report: Option<Report>,
}

impl CenterDesk {
    pub fn new(parts: CenterParts, stop_percent: u32) -> Self {
        Self {
            parts,
            stop_percent,
            open: None,
            view: None,
            checked: None,
            folded: None,
            #[cfg(test)]
            folds: 0,
            #[cfg(test)]
            clock: None,
            #[cfg(test)]
            passes: 0,
            quiet: Quiet::default(),
            swept: false,
        }
    }

    fn now_ms(&self) -> u64 {
        #[cfg(test)]
        if let Some(at) = self.clock {
            return at;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        u64::try_from(now.as_millis()).unwrap_or(u64::MAX)
    }

    /// Replaces the plan the desk reads its cases from.
    pub fn replan(&mut self, plan: &PlanFile) {
        self.parts.plan = plan.clone();
    }

    /// What the desk launches center sessions with.
    pub(crate) fn parts(&self) -> &CenterParts {
        &self.parts
    }

    /// The project and the plan the desk reads its cases from.
    pub(crate) fn scope(&self) -> (&str, &PlanFile) {
        (&self.parts.project.name, &self.parts.plan)
    }

    /// The task text of the case of a unit, as a center session gets it.
    pub(crate) fn case_text(&self, events: &[Recorded], case: &Case) -> String {
        let parts = &self.parts;
        let mut folder = parts.units.join(&case.unit);
        if !folder.is_dir() {
            folder = parts.repo.clone();
        }
        let parents = crate::unitdirs::parent_texts(
            &parts.plan,
            &parts.requirements,
            &crate::unitdirs::rule_texts(&parts.repo, &parts.project),
            &kapel_wire::viewchange::journal_parents(events, &parts.project.name),
            &case.unit,
        );
        let folder = folder.to_string_lossy();
        case_prompt(events, &parts.project.name, &parts.plan, case, &parents, &folder)
    }

    /// Calls the center for the first open case that is not a sub-center's, else for a pending wave review, else for
    /// the oldest pending view, unless it is busy or absent, or it is not its turn: with listed connections one of them
    /// has to be free, without them the usage has to be low enough. A busy center whose connection is limited is
    /// ended: its case or review goes to a successor, or stays open until a connection is free.
    pub fn advance(&mut self, core: &mut Core, reading: UsageReading) {
        // The plan unit count and the usage percent decide what a pass finds, so a change of either makes it due.
        let extra = (self.parts.plan.units.len() as u64) << 32 | u64::from(reading.percent);
        // The turn and the limits read the clock, so a quiet journal is looked at again after 5 s.
        if self.open.is_none() && self.view.is_none() && !self.quiet.due(core, extra, QUIET_CAP) {
            return;
        }
        let state = |desk: &Self, core: &Core| {
            let last = core.events_after(0).last().map(|r| r.event().seq);
            let numbers = (
                desk.open.as_ref().map(|o| o.0.clone()),
                desk.view.as_ref().map(|v| v.number.clone()),
            );
            (last, numbers)
        };
        let before = state(self, core);
        self.pass(core, reading);
        if state(self, core) == before {
            self.quiet.done(core, extra);
        }
    }

    fn pass(&mut self, core: &mut Core, reading: UsageReading) {
        #[cfg(test)]
        {
            self.passes += 1;
        }
        let project = self.parts.project.name.clone();
        if self.parts.project.roles.center.is_none() {
            return;
        }
        if !std::mem::replace(&mut self.swept, true) {
            if let Err(e) = withdraw_unplanned_questions(core, &project, &self.parts.plan) {
                eprintln!("kapel: cannot withdraw the unplanned questions of {project}: {e:?}");
            }
            if let Err(e) = withdraw_notes_items(core, &project) {
                eprintln!("kapel: cannot withdraw the notes items of {project}: {e:?}");
            }
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        // A reached threshold is recorded before the events are read, so it is a case of this look (R-090).
        let now_ms = u64::try_from(now.as_millis()).unwrap_or(u64::MAX);
        if let Err(e) = count_system_counters(core, &project, now_ms) {
            eprintln!("kapel: cannot count the system counters of {project}: {e}");
        }
        // The pass is skipped while the plan and the events it reads are as they were when it found nothing.
        let last = core.folded_events().last().map_or(0, |r| r.event().seq);
        let seen = (last, self.parts.plan.units.len());
        if self.checked != Some(seen) {
            let withdrawn = match withdraw_stale_items(core, &project, &self.parts.plan) {
                Ok(count) => count,
                Err(e) => {
                    eprintln!("kapel: cannot withdraw the stale items of {project}: {e:?}");
                    0
                }
            };
            if withdrawn > 0 {
                self.checked = None;
            }
            match record_exhausted_items(core, &project, &self.parts.plan) {
                Ok(0) if withdrawn == 0 => self.checked = Some(seen),
                Ok(_) => self.checked = None,
                Err(e) => eprintln!("kapel: cannot tell the owner of the held cases of {project}: {e:?}"),
            }
        }
        let events = core.events_after(0);
        // The case folds read no bulk event, so bulk events alone do not fold the cases again (R-125).
        let folded = core.folded_events();
        let now_secs = now.as_secs();
        let turn = center_turn(events, &project, now_secs);
        if let Some(ViewCall { number, .. }) = &self.view {
            if limited_session(core, events, number, now_secs).is_some() {
                self.parts.host.close(number);
                record_end(core, &project, number, LIMIT);
                self.view = None;
            }
            return;
        }
        if let Some((number, ..)) = &self.open {
            let Some(old) = limited_session(core, events, number, now_secs) else {
                return;
            };
            let next = match turn {
                CenterTurn::Start { connection, .. } => Some(connection),
                CenterTurn::Wait { .. } => None,
                CenterTurn::NoConnection | CenterTurn::Keep(_) => return,
            };
            let events = events.to_vec();
            if let Some((number, subject, _)) = self.open.take() {
                self.parts.host.close(&number);
                record_end(core, &project, &number, LIMIT);
                if let Some(connection) = next {
                    self.call(core, &events, subject, Some((connection, Some(old))));
                }
            }
            return;
        }
        let next = match turn {
            CenterTurn::NoConnection if reading.percent < self.stop_percent => None,
            CenterTurn::Start { connection, after } => Some((connection, after)),
            CenterTurn::NoConnection | CenterTurn::Wait { .. } | CenterTurn::Keep(_) => return,
        };
        // A view that waited longer than its setting is retold before the cases; they stay open (R-016, R-091).
        if let Some(request) = overdue_view(folded, &project, now_ms) {
            let events = events.to_vec();
            self.retell(core, &events, request, next);
            return;
        }
        let at = (folded.last().map_or(0, |r| r.event().seq), self.parts.plan.units.len());
        if self.folded.as_ref().is_none_or(|(kept, _)| *kept != at) {
            let cases = open_cases(folded, &project, &self.parts.plan);
            // A wave is reviewed only when no unit case is open, whoever owns it (R-043).
            let review = cases
                .is_empty()
                .then(|| wavereview::pending(folded, &project))
                .flatten();
            let report = cases
                .is_empty()
                .then(|| reportcase::pending(folded, &project))
                .flatten();
            self.folded = Some((at, Folded { cases, review, report }));
            #[cfg(test)]
            {
                self.folds += 1;
            }
        }
        let Some((_, kept)) = &self.folded else {
            return;
        };
        // A case of a live sub-center is the sub-center's until it escalates it (R-016).
        let case = kept
            .cases
            .iter()
            .find(|case| case_owner(core, &project, &self.parts.plan, case).is_none())
            .cloned();
        let (review, report) = (kept.review.clone(), kept.report.clone());
        if let Some(subject) = case
            .map(Subject::Unit)
            .or(review.map(Subject::Wave))
            .or(report.map(Subject::Report))
        {
            let events = events.to_vec();
            self.call(core, &events, subject, next);
        } else if let Some(request) = viewdesk::oldest(events, &project) {
            let events = events.to_vec();
            self.retell(core, &events, request, next);
        }
    }

    /// The hand-over text of the session that `next` follows, if it ran on another connection or broke off.
    fn hand_over(&self, events: &[Recorded], next: Option<&(String, Option<CenterRef>)>) -> Option<String> {
        let (connection, after) = next?;
        let after = after.as_ref()?;
        let moved = after.connection.is_some() && after.connection.as_ref() != Some(connection);
        let told = moved || broke_off(events, &after.number);
        told.then(|| handover_text(events, &self.parts.project.name, &after.number))?
    }

    /// Launches a center session for `subject`; `next` is its connection and the session it follows.
    fn call(
        &mut self,
        core: &mut Core,
        events: &[Recorded],
        subject: Subject,
        next: Option<(String, Option<CenterRef>)>,
    ) {
        let project = self.parts.project.name.clone();
        if paused(core, events, &project, self.now_ms()) {
            return;
        }
        // Another open central session blocks a next one: the case stays open for a later turn.
        let previous = next
            .as_ref()
            .and_then(|(_, after)| after.as_ref().map(|a| a.number.as_str()));
        if next.is_some() && another_open(events, &project, previous).is_some() {
            return;
        }
        let connection = next.as_ref().map(|(connection, _)| connection.clone());
        let mut text = self.hand_over(events, next.as_ref());
        let own = !matches!(subject, Subject::Report(_));
        let reports = own.then(|| reports_text(core, &project));
        if let Some(Some(more)) = reports {
            text = Some(format!("{}{more}", text.map(|t| t + "\n").unwrap_or_default()));
        }
        let launched = match &subject {
            Subject::Unit(case) => launch_center(&self.parts, events, case, connection, text.as_deref()),
            Subject::Wave(review) => {
                let mut prompt = wavereview::prompt(events, &project, &self.parts.plan, review);
                if let Some(extra) = &text {
                    prompt = format!("{prompt}\n{extra}");
                }
                let unit = format!("wave-{}", review.wave);
                launch_prompted(&self.parts, events, (review.seq, &unit), true, connection, |_| prompt)
            }
            Subject::Report(report) => {
                let prompt = reportcase::prompt(report);
                launch_prompted(&self.parts, events, (report.seq, ""), true, connection, |_| prompt)
            }
        };
        let started = launched
            .map_err(Launch::Failed)
            .and_then(|record| self.record_launched(core, record, next.as_ref()));
        let number = match started {
            Ok(number) => number,
            Err(Launch::Busy) => return,
            Err(Launch::Failed(reason)) => {
                self.record_give_up(core, "", &subject, &reason);
                return;
            }
        };
        if own {
            let seqs: Vec<u64> = unread_reports(core.events_after(0), &project)
                .iter()
                .map(|e| e.seq)
                .collect();
            if let Err(e) = mark_read(core, &project, &seqs) {
                eprintln!("kapel: cannot record the read of the reports: {e}");
            }
        }
        let (unit, cause, data) = match &subject {
            Subject::Unit(case) => {
                let data = json!({"case": case.kind.name(), "session": number});
                (Some(case.unit.clone()), case.seq, data)
            }
            Subject::Wave(review) => {
                let data = json!({"case": "wave", "wave": review.wave, "session": number});
                (None, review.seq, data)
            }
            Subject::Report(report) => (
                None,
                report.seq,
                json!({"case": "report", "report": report.seq, "session": number}),
            ),
        };
        let called = Event {
            kind: "center_called".into(),
            project,
            unit,
            cause: Some(cause),
            data: Some(data),
            ..core_started(false)
        };
        if let Err(e) = core.record(called) {
            eprintln!("kapel: cannot record the call of the center: {e}");
        }
        self.open = Some((number, subject, false));
    }

    /// Records a launched center session, as the next central one when `next` names a connection, and returns its
    /// number; a session that cannot be recorded is closed.
    fn record_launched(
        &self,
        core: &mut Core,
        record: SessionRecord,
        next: Option<&(String, Option<CenterRef>)>,
    ) -> Result<String, Launch> {
        let project = &self.parts.project.name;
        let recorded = if let Some((_, after)) = next {
            let previous = after.as_ref().map(|a| a.number.as_str());
            start_next_center(core, project, &record, previous).map_err(|e| match e {
                HandoverError::AnotherOpen(_) => Launch::Busy,
                other => Launch::Failed(other.to_string()),
            })
        } else {
            record_created(core, &record, project)
                .map(drop)
                .map_err(|e| Launch::Failed(e.to_string()))
        };
        if let Err(reason) = recorded {
            self.parts.host.close(&record.number);
            return Err(reason);
        }
        Ok(record.number)
    }

    /// Launches a center session that retells the view of `request`; a failed launch gives the request up.
    fn retell(
        &mut self,
        core: &mut Core,
        events: &[Recorded],
        request: ViewRequest,
        next: Option<(String, Option<CenterRef>)>,
    ) {
        if paused(core, events, &self.parts.project.name, self.now_ms()) {
            return;
        }
        // Another open central session blocks a next one: the request stays pending, nothing is launched.
        let previous = next
            .as_ref()
            .and_then(|(_, after)| after.as_ref().map(|a| a.number.as_str()));
        if next.is_some() && another_open(events, &self.parts.project.name, previous).is_some() {
            return;
        }
        let number = next_name(&format!("center-{}", request.id), events);
        let connection = next.as_ref().map(|(connection, _)| connection.clone());
        let text = self.hand_over(events, next.as_ref());
        let started = viewdesk::launch(&self.parts, events, number, &request, connection, text.as_deref())
            .map_err(Launch::Failed)
            .and_then(|record| self.record_launched(core, record, next.as_ref()));
        match started {
            Ok(number) => {
                let (id, nudged) = (request.id, false);
                self.view = Some(ViewCall { number, id, nudged });
            }
            // Only a race: the check above found no other open session.
            Err(Launch::Busy) => {}
            Err(Launch::Failed(reason)) => {
                viewdesk::give_up(core, &self.parts.project.name, &request.id, "", &reason);
            }
        }
    }

    /// Takes the end of a turn of the view call, if `number` is its session: sends the nudge, else closes it.
    fn view_ended(&mut self, core: &mut Core, number: &str, is_error: bool, text: &str) -> bool {
        let Some(call) = self.view.as_mut().filter(|call| call.number == number) else {
            return false;
        };
        if let Some(message) = viewdesk::settle(core, &self.parts.project.name, call, is_error, text) {
            self.parts.host.send(number, &message);
        } else {
            self.parts.host.close(number);
            self.view = None;
        }
        true
    }

    /// Takes the end of a center turn: applies the answer, nudges once or closes the call.
    pub fn turn_ended(&mut self, core: &mut Core, number: &str, is_error: bool, text: &str) -> Vec<Signal> {
        self.quiet.reset();
        if self.view_ended(core, number, is_error, text) {
            return Vec::new();
        }
        let Some(call) = self.open.as_mut().filter(|call| call.0 == number) else {
            return Vec::new();
        };
        let project = &self.parts.project.name;
        let plan = &self.parts.plan;
        let case = match &call.1 {
            Subject::Unit(case) => case,
            Subject::Report(report) => {
                reportcase::settle(core, (project, plan), number, report, (is_error, text));
                self.parts.host.close(number);
                self.open = None;
                return Vec::new();
            }
            Subject::Wave(review) => {
                let applied = match is_error {
                    true => Err(ApplyError::Failed(format!("the center's turn failed: {text}"))),
                    false => waveanswer::apply(core, project, plan, number, review, text),
                };
                match applied {
                    Err(ApplyError::Refused(reason)) if !call.2 => {
                        let message = format!("Your decision is not accepted: {reason}");
                        self.parts.host.send(number, &message);
                        call.2 = true;
                    }
                    applied => {
                        if let Err(ApplyError::Refused(reason) | ApplyError::Failed(reason)) = applied {
                            record_review_give_up(core, project, review, &reason);
                        }
                        self.parts.host.close(number);
                        self.open = None;
                    }
                }
                return Vec::new();
            }
        };
        let seen = core.events_after(0).len();
        let reply = handle_answer(core, project, plan, number, case, call.2, is_error, text);
        if let Reply::Retry(message) = reply {
            self.parts.host.send(number, &message);
            call.2 = true;
            return Vec::new();
        }
        self.parts.host.close(number);
        self.open = None;
        self.deliver(core, seen);
        match reply {
            Reply::Done(signals) => signals,
            _ => Vec::new(),
        }
    }

    /// A session ended without an answer: its end is recorded if the registry lacks it. The open call of a session
    /// that broke off is only forgotten, so a successor takes its work; else its subject or view request is given up.
    pub fn dropped(&mut self, core: &mut Core, number: &str, why: Option<String>) {
        self.quiet.reset();
        let why = why.unwrap_or("the center session ended".into());
        record_end(core, &self.parts.project.name, number, &why);
        if broke_off(core.events_after(0), number) {
            self.view.take_if(|call| call.number == number);
            self.open.take_if(|call| call.0 == number);
            return;
        }
        if self.view_ended(core, number, true, &why) {
            return;
        }
        let open = self.open.take_if(|call| call.0 == number);
        if let Some(call) = open {
            self.record_give_up(core, number, &call.1, &why);
        }
    }

    fn record_give_up(&self, core: &mut Core, number: &str, subject: &Subject, reason: &str) {
        let case = match subject {
            Subject::Unit(case) => case,
            Subject::Wave(review) => return record_review_give_up(core, &self.parts.project.name, review, reason),
            Subject::Report(report) => {
                return reportcase::record_read(core, &self.parts.project.name, number, report, Some(reason));
            }
        };
        let seen = core.events_after(0).len();
        if let Err(e) = give_up(core, &self.parts.project.name, number, case, reason) {
            eprintln!("kapel: cannot record the give-up of {}: {e}", case.unit);
        }
        self.deliver(core, seen);
    }

    /// Takes every answer to an executor's question recorded after the first `seen` events to its session (R-006).
    fn deliver(&self, core: &Core, seen: usize) {
        let events = core.events_after(0);
        let new = events.iter().skip(seen).map(Recorded::event);
        for event in new.filter(|e| e.kind == "executor_question_answered") {
            let text = |key| event.data.as_ref()?.get(key).and_then(Value::as_str);
            if let (Some(session), Some(answer)) = (text("session"), text("answer")) {
                let why = format!("The center answers: {answer}");
                // The answer's cause is the note of the question, which names its request.
                let mut all = events.iter().map(Recorded::event);
                let asked = all.find(|e| Some(e.seq) == event.cause);
                let request = asked.and_then(|e| e.data.as_ref()?["request"].as_str());
                crate::sessionnotes::deny_question(&self.parts.host, session, request.unwrap_or_default(), why);
            }
        }
    }
}

/// The reason of the end of a center session closed for its connection's limit.
const LIMIT: &str = "connection limit";

/// Records that the review of an ended wave is given up and tells the owner once per review.
fn record_review_give_up(core: &mut Core, project: &str, review: &Review, reason: &str) {
    let event = Event {
        kind: "wave_review_gave_up".into(),
        project: project.into(),
        cause: Some(review.seq),
        data: Some(json!({"wave": review.wave, "reason": reason})),
        ..core_started(false)
    };
    if let Err(e) = core.record(event) {
        eprintln!(
            "kapel: cannot record the give-up of the review of wave {}: {e}",
            review.wave
        );
    }
    let title = format!("The review of wave {} is given up: {reason}", review.wave);
    tell_owner(core, project, review, ("wave-review-gave-up", &title));
    count_review(core, project, review);
}

/// Counts the give-up in the review counter, records its failures and action and, when the loop is stuck, tells the
/// owner once for this review (R-048).
fn count_review(core: &mut Core, project: &str, review: &Review) {
    let events = core.events_after(0);
    let Ok(settings) = counter_settings(events, project) else {
        return;
    };
    let (counter, action) = review_counter(events, project, &settings);
    let name = match action {
        CounterAction::Continue => "continue",
        CounterAction::CutFiner => "cut_finer",
        CounterAction::Stuck { .. } => "stuck",
    };
    let data = json!({"failures": counter.failures, "action": name});
    let event = review_event(project, "review_counter", review, data);
    let CounterAction::Stuck { reason, .. } = action else {
        return record_or_say(core, event);
    };
    record_or_say(core, event);
    let seen = |e: &Recorded| e.event().kind == "review_stuck" && e.event().cause == Some(review.seq);
    if core.events_after(0).iter().any(seen) {
        return;
    }
    let reason = match reason {
        StuckReason::TwoCutsFailed => "two_cuts_failed",
        StuckReason::NoMovement => "no_movement",
    };
    record_or_say(
        core,
        review_event(project, "review_stuck", review, json!({"reason": reason})),
    );
    let title = format!("The review loop of wave {} is stuck: {reason}", review.wave);
    tell_owner(core, project, review, ("wave-review-stuck", &title));
}

/// A program event of the review loop of `project`, caused by the review and with no unit.
fn review_event(project: &str, kind: &str, review: &Review, data: Value) -> Event {
    Event {
        kind: kind.into(),
        project: project.into(),
        cause: Some(review.seq),
        data: Some(data),
        ..core_started(false)
    }
}

/// Records an event of the review loop; a failure is only said.
fn record_or_say(core: &mut Core, event: Event) {
    let kind = event.kind.clone();
    if let Err(e) = core.record(event) {
        eprintln!("kapel: cannot record {kind}: {e}");
    }
}

/// Tells the owner once per review, by an inbox item of the id `prefix` and the review's seq.
fn tell_owner(core: &mut Core, project: &str, review: &Review, (prefix, title): (&str, &str)) {
    let id = format!("{prefix}-{project}-{}", review.seq);
    if waiting_from_events(core.events_after(0))
        .iter()
        .any(|item| item.id == id)
    {
        return;
    }
    let item = InboxItem::new(&id, project, InboxKind::CenterQuestion, title, &review.wave.to_string());
    if let Err(e) = item
        .map_err(|e| format!("{e:?}"))
        .and_then(|item| record_item(core, &item).map_err(|e| format!("{e:?}")))
    {
        eprintln!("kapel: cannot tell the owner about wave {}: {e}", review.wave);
    }
}

/// Whether the breaker holds the project's center calls; a new pause is recorded with one owner item. The owner's
/// answer 'resume' or a later `center_decision` ends a pause; calls before that answer no longer count. Any other
/// answer keeps the pause and raises one fresh resume item. The answer is recorded with an empty project.
fn paused(core: &mut Core, events: &[Recorded], project: &str, now_ms: u64) -> bool {
    let mine = |r: &Recorded, kind: &str| r.event().project == project && r.event().kind == kind;
    let latest = events.iter().rposition(|r| mine(r, "center_paused"));
    let mut after_seq = 0;
    if let Some(at) = latest.filter(|at| !events[at + 1..].iter().any(|r| mine(r, "center_decision"))) {
        let id = format!("center-paused-{project}-{}", events[at].event().seq);
        let again = format!("{id}-again");
        let started = |r: &&Recorded| r.event().kind == "core_started";
        let before = events[..at].iter().rfind(started).map(|r| build_of(r.event()));
        let newer = events[at + 1..]
            .iter()
            .find(|r| started(r) && Some(build_of(r.event())) != before);
        if let Some(start) = newer {
            for open in waiting_from_events(events)
                .iter()
                .filter(|i| i.id == id || i.id == again)
            {
                if let Err(e) = core.record(withdrawn_event(project, &open.id, "the program changed")) {
                    eprintln!("kapel: cannot withdraw the pause item {}: {e}", open.id);
                }
            }
            after_seq = start.event().seq;
        } else {
            let answered = |r: &Recorded, resume: bool| {
                let e = r.event();
                e.kind == "inbox_item_answered"
                    && e.data.as_ref().is_some_and(|d| {
                        (d["item_id"] == id.as_str() || d["item_id"] == again.as_str()) && (d["choice"] == 0) == resume
                    })
            };
            let Some(resumed) = events[at + 1..].iter().find(|r| answered(r, true)) else {
                let raised = events[at + 1..].iter().any(|r| {
                    r.event().kind == "inbox_item_added"
                        && r.event().data.as_ref().is_some_and(|d| d["id"] == again.as_str())
                });
                if !raised && events[at + 1..].iter().any(|r| answered(r, false)) {
                    raise_resume_item(
                        core,
                        project,
                        &again,
                        &format!("Center calls of {project} are still paused"),
                        project,
                    );
                }
                return true;
            };
            after_seq = resumed.event().seq;
        }
    }
    let Some(cases) = tripped(events, project, now_ms, after_seq) else {
        return false;
    };
    let data = json!({"cases": cases});
    let pause = Event {
        kind: "center_paused".into(),
        project: project.into(),
        data: Some(data),
        ..core_started(false)
    };
    let seq = match core.record(pause) {
        Ok(recorded) => recorded.event().seq,
        Err(e) => {
            eprintln!("kapel: cannot record the pause of the center of {project}: {e}");
            return true;
        }
    };
    let title = format!(
        "Center calls of {project} are paused: too many calls on {}",
        cases.join(", ")
    );
    let subject = cases.first().map_or(project, String::as_str);
    raise_resume_item(
        core,
        project,
        &format!("center-paused-{project}-{seq}"),
        &title,
        subject,
    );
    true
}

/// Records an owner item that offers only to resume the project's center calls.
fn raise_resume_item(core: &mut Core, project: &str, id: &str, title: &str, subject: &str) {
    let item = InboxItem::new(id, project, InboxKind::CenterQuestion, title, subject);
    let options = vec!["resume the calls".to_string()];
    if let Err(e) = item
        .map(|item| InboxItem { options, ..item })
        .map_err(|e| format!("{e:?}"))
        .and_then(|item| record_item(core, &item).map_err(|e| format!("{e:?}")))
    {
        eprintln!("kapel: cannot tell the owner about the pause of {project}: {e}");
    }
}

/// The oldest pending view when its request is older than `view_wait_minutes` at `now_ms`.
fn overdue_view(events: &[Recorded], project: &str, now_ms: u64) -> Option<ViewRequest> {
    let request = viewdesk::oldest(events, project)?;
    let minutes = settings_from_events(events, project).ok()?.get("view_wait_minutes")?;
    let asked = events.iter().find(|r| {
        let e = r.event();
        e.project == project
            && e.kind == "view_change_requested"
            && e.data.as_ref().is_some_and(|d| d["id"] == request.id)
    })?;
    (now_ms.saturating_sub(asked.at_ms()) > minutes.saturating_mul(60_000)).then_some(request)
}

/// The session `number`, if it has started and its connection is out of its limit at `now_secs`.
fn limited_session(core: &Core, events: &[Recorded], number: &str, now_secs: u64) -> Option<CenterRef> {
    let registry = registry_of(core);
    let entry = registry.get(number).filter(|entry| entry.state.is_some())?;
    let connection = entry.record.connection.clone()?;
    let limited = limited_connections(events, now_secs).contains_key(&connection);
    limited.then(|| CenterRef {
        number: number.into(),
        connection: Some(connection),
    })
}

/// Whether the journal holds the break-off of the session `number` (R-101).
fn broke_off(events: &[Recorded], number: &str) -> bool {
    events.iter().map(Recorded::event).any(|e| {
        let data = e.data.as_ref();
        e.kind == "session_broke_off" && data.is_some_and(|d| d["session"] == number)
    })
}

/// Records the end of the started center session `number`, unless its turn has already ended it.
fn record_end(core: &mut Core, project: &str, number: &str, reason: &str) {
    let registry = registry_of(core);
    let open = |state: Option<SessionState>| state.is_some_and(|s| !s.is_terminal());
    let Some(entry) = registry.get(number).filter(|entry| open(entry.state)) else {
        return;
    };
    let mut end = created_event(&entry.record, project);
    end.kind = "session_dropped".into();
    end.data = json!({"session": number, "connection": entry.record.connection, "reason": reason});
    if let Err(e) = core.record(end.into_event(0)) {
        eprintln!("kapel: cannot record the end of the center session {number}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Feed;
    use crate::feed::{FeedParts, LocalFeed};
    use crate::host::Host;
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_model::UnitStatus::{AtGate, InList, InMergeQueue, Merged, Running, Stuck};
    use kapel_plan::MoveProof;
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::connections::CONNECTIONS_SET;
    use kapel_project::registry::registration_event;
    use kapel_sessions::{Asker, SessionExtras, session_rule_with};
    use kapel_system::connection::{Connection, added_event};
    use kapel_wire::active::{ActiveKind, record_active_started};
    use kapel_wire::centerhandover::center_links;
    use kapel_wire::projectlife::switch_project_system;
    use kapel_wire::status::record_move_in;
    use kapel_wire::systemauthored::apply_authored;
    use kapel_wire::viewchange::record_request;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const PROJECT: &str = "name='demo'\nplan='p'\nrequirements='r'\nmain_branch='main'\nunits_folder='units'\n\
        required_systems=['linux']\nenv_version='3'\nroles.executor={model='a',effort='low'}\n\
        roles.reviewer={model='b',effort='low'}\nroles.center={model='c',effort='low'}\n";
    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    fn called(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    fn stuck_unit(tag: &str) -> Result<(kapel_model::testdir::TestDir, Core, CenterParts), Box<dyn std::error::Error>> {
        let dir = kapel_model::testdir::TestDir::new(&format!("centerdesk-{tag}"))?;
        std::fs::create_dir_all(dir.join("units/U-1"))?;
        // The stand-in keeps every line it is sent in `claude.in`.
        let script = format!("serve\non\t\tsave-line\t{}\n", dir.join("claude.in").display());
        let claude = crate::standin::install(&dir, "claude", &script)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [InList, Running, Stuck] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let parts = CenterParts {
            repo: dir.join("repo"),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        Ok((dir, core, parts))
    }

    /// An executor that asks a question, keeps the answer it gets in the file `got` and ends its turn.
    fn asking(got: &std::path::Path) -> String {
        let question = r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"which colour?","options":[]}]}}}"#;
        let result = r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}"#;
        format!(
            "serve\non\t\"type\":\"user\"\tprint\t{question}\non\t\"type\":\"control_response\"\tsave-line\t{}\nthen\tprint\t{result}\n",
            got.display()
        )
    }

    const ANSWERING: &str = concat!(
        "serve\non\t\tprint\t",
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"DECISION: answer\n{\"text\": \"take blue\"}"}"#,
        "\n"
    );

    /// Runs the asking executor in a feed, with a center that is the script `center` or with no center role, until
    /// its answer is journaled; the answer must say `want` and nothing may reach the owner.
    fn asked(tag: &str, center: Option<&str>, want: &str) -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core, mut parts) = stuck_unit(tag)?;
        if center.is_none() {
            parts.project.roles.center = None;
        }
        if let Some(script) = center {
            crate::standin::install(&dir, "claude", script)?;
        }
        let host = parts.host.clone();
        let mut feed = LocalFeed::new(FeedParts {
            repo: parts.repo.clone(),
            units: parts.units.clone(),
            project: parts.project.clone(),
            plan: parts.plan.clone(),
            host: host.clone(),
            limiter: toml::from_str("")?,
            assumed: Some(10),
        });
        if center.is_some() {
            feed = feed.with_center(CenterDesk::new(parts, 80));
        }
        // The first call recovers a restart: it comes before any session of this run exists.
        feed.signals(&mut core);
        let got = dir.join("got");
        let mut launching = crate::sessiontask::tests::launching_script(&asking(&got))?;
        launching.tag.unit = "U-1".into();
        let extras = SessionExtras::default();
        launching.notes = extras.notes.clone();
        launching.rule = session_rule_with(Vec::new(), Asker::Executor, None, crate::localos::local_os(), extras);
        kapel_wire::session::record_created(&mut core, &launching.tag.record, "demo")?;
        host.launch(launching)?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let kept = || std::fs::read_to_string(&got).is_ok_and(|said| said.ends_with('\n'));
        // The owner item of a silent give-up is recorded by a later pass than the one that keeps the answer.
        let owed = usize::from(center.is_some());
        while (called(&core, "permission_answered") == 0
            || !kept()
            || kapel_wire::inbox::waiting_from_events(core.events_after(0)).len() < owed)
            && Instant::now() < deadline
        {
            feed.reading(&mut core);
            feed.signals(&mut core);
            std::thread::sleep(Duration::from_millis(10));
        }
        // A few more passes, so that a second owner item is still caught.
        for _ in 0..5 {
            feed.reading(&mut core);
            feed.signals(&mut core);
            std::thread::sleep(Duration::from_millis(10));
        }
        let said = std::fs::read_to_string(&got)?;
        assert!(said.contains("deny") && said.contains(want), "{said}");
        assert_eq!(called(&core, "permission_answered"), 1);
        // A center that gave no decision on the stuck unit's case leaves one item for that unit; nothing else reaches the owner.
        let items = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        assert_eq!(items.len(), owed);
        assert!(
            items
                .iter()
                .all(|i| i.id.starts_with("gave-up-demo-") && i.waits_unit.as_deref() == Some("U-1"))
        );
        let mut events = core.events_after(0).iter().map(|r| r.event());
        assert!(!events.any(|e| (e.kind.contains("inbox") || e.kind.contains("notif"))
            && format!("{:?}", e.data).contains("which colour?")));
        Ok(())
    }

    #[test]
    fn the_centers_answer_reaches_the_asking_executor() -> Result<(), Box<dyn std::error::Error>> {
        asked("answers", Some(ANSWERING), "The center answers: take blue")
    }

    #[test]
    fn a_dropped_center_leaves_no_executor_waiting() -> Result<(), Box<dyn std::error::Error>> {
        asked(
            "silent",
            Some("until\t\"type\":\"user\"\n"),
            "The center answers: the center gave no answer",
        )
    }

    #[test]
    fn without_a_center_role_the_feed_answers_at_once() -> Result<(), Box<dyn std::error::Error>> {
        asked(
            "nocenter",
            None,
            "there is no center; decide within your unit or end the turn",
        )
    }

    #[test]
    fn one_center_session_runs_and_its_decision_frees_the_desk() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("desk")?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 80 });
        assert_eq!(called(&core, "center_called"), 0);
        desk.advance(&mut core, UsageReading { percent: 10 });
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(called(&core, "center_called"), 1);
        let number = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no call")?;
        assert!(desk.turn_ended(&mut core, "other", false, "x").is_empty() && desk.open.is_some());
        desk.turn_ended(&mut core, &number, false, "DECISION: rework\n{\"note\":\"try again\"}");
        assert_eq!((called(&core, "center_decision"), desk.open.is_none()), (1, true));
        Ok(())
    }

    #[test]
    fn the_first_pass_withdraws_stale_owner_items_and_a_second_records_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("sweep")?;
        let item = |id: &str, kind: &str, subject: &str| {
            let data = json!({"id": id, "project": "demo", "kind": kind, "subject": subject});
            Event {
                kind: "inbox_item_added".into(),
                project: "demo".into(),
                data: Some(data),
                ..core_started(false)
            }
        };
        core.record(item("edit-notes-demo-U-1", "question", "U-1"))?;
        core.record(item("center-7", "center_question", "start:U-1:why"))?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 80 });
        assert_eq!(called(&core, "inbox_item_withdrawn"), 2);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        desk.quiet.reset();
        desk.advance(&mut core, UsageReading { percent: 80 });
        assert_eq!(called(&core, "inbox_item_withdrawn"), 2);
        Ok(())
    }

    #[test]
    fn a_pass_withdraws_an_open_item_that_names_a_merged_unit() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut parts) = stuck_unit("stale")?;
        let unit = "[[unit]]\nid='U-8'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        parts.plan = kapel_plan::parse_plan(&format!("{PLAN}{unit}")).map_err(|e| format!("{e:?}"))?;
        let data = json!({"id": "center-1", "project": "demo", "kind": "plan_item_change",
            "title": "Wait for unit U-8, still open", "subject": "U-1"});
        core.record(Event {
            kind: "inbox_item_added".into(),
            project: "demo".into(),
            data: Some(data),
            ..core_started(false)
        })?;
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        for to in [InList, Running, AtGate, InMergeQueue, Merged] {
            record_move_in(&mut core, "demo", "U-8", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 80 });
        assert_eq!(called(&core, "inbox_item_withdrawn"), 1);
        assert!(
            waiting_from_events(core.events_after(0))
                .iter()
                .all(|i| i.id != "center-1")
        );
        Ok(())
    }

    #[test]
    fn four_calls_in_a_short_time_pause_the_project_with_one_owner_item_and_resume_ends_it()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("breaker")?;
        let mut desk = CenterDesk::new(parts, 80);
        for _ in 0..4 {
            let call = Event {
                kind: "center_called".into(),
                project: "demo".into(),
                unit: Some("X-1".into()),
                ..core_started(false)
            };
            core.record(call)?;
        }
        for _ in 0..10 {
            desk.advance(&mut core, UsageReading { percent: 10 });
        }
        let items = waiting_from_events(core.events_after(0));
        assert_eq!((called(&core, "center_paused"), called(&core, "center_called")), (1, 4));
        assert_eq!((items.len(), items[0].kind.as_str()), (1, "center_question"));
        assert!(desk.open.is_none());
        let real = desk.now_ms();
        assert!(tripped(core.events_after(0), "demo", real, 0).is_some());
        assert!(tripped(core.events_after(0), "other", real, 0).is_none());
        desk.clock = Some(real + 10 * 60_000);
        let passes = desk.passes;
        for _ in 0..3 {
            desk.quiet.reset();
            desk.advance(&mut core, UsageReading { percent: 10 });
        }
        assert_eq!(desk.passes, passes + 3);
        assert_eq!((called(&core, "center_paused"), called(&core, "center_called")), (1, 4));
        assert_eq!(
            (waiting_from_events(core.events_after(0)).len(), desk.open.is_none()),
            (1, true)
        );
        let answer = Event {
            kind: "inbox_item_answered".into(),
            data: Some(json!({"item_id": items[0].id, "choice": 0})),
            ..core_started(false)
        };
        core.record(answer)?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((called(&core, "center_called"), desk.open.is_some()), (5, true));
        Ok(())
    }

    #[test]
    fn a_core_start_on_a_newer_build_ends_the_pause_and_withdraws_its_item() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("breaker-build")?;
        let mut desk = CenterDesk::new(parts, 80);
        let start = |build: &str| Event {
            data: Some(json!({"build": build})),
            ..core_started(false)
        };
        let calls = |core: &mut Core, desk: &mut CenterDesk| -> Result<(), Box<dyn std::error::Error>> {
            for _ in 0..4 {
                let call = Event {
                    kind: "center_called".into(),
                    project: "demo".into(),
                    unit: Some("X-1".into()),
                    ..core_started(false)
                };
                core.record(call)?;
            }
            desk.advance(core, UsageReading { percent: 10 });
            Ok(())
        };
        core.record(start("1"))?;
        calls(&mut core, &mut desk)?;
        assert_eq!(
            (
                called(&core, "center_paused"),
                waiting_from_events(core.events_after(0)).len()
            ),
            (1, 1)
        );
        core.record(start("1"))?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(
            (
                called(&core, "inbox_item_withdrawn"),
                waiting_from_events(core.events_after(0)).len()
            ),
            (0, 1)
        );
        core.record(start("2"))?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        let reason = core
            .events_after(0)
            .iter()
            .rfind(|r| r.event().kind == "inbox_item_withdrawn");
        let reason = reason
            .and_then(|r| r.event().data.as_ref())
            .map(|d| d["reason"].clone());
        assert_eq!(reason, Some(json!("the program changed")));
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        desk.open = None;
        calls(&mut core, &mut desk)?;
        assert_eq!(
            (
                called(&core, "center_paused"),
                waiting_from_events(core.events_after(0)).len()
            ),
            (2, 1)
        );
        Ok(())
    }

    #[test]
    fn four_calls_after_a_resume_pause_again_with_a_second_item() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("breaker-again")?;
        let mut desk = CenterDesk::new(parts, 80);
        for round in 0..2 {
            for _ in 0..4 {
                let call = Event {
                    kind: "center_called".into(),
                    project: "demo".into(),
                    unit: Some("X-1".into()),
                    ..core_started(false)
                };
                core.record(call)?;
            }
            desk.advance(&mut core, UsageReading { percent: 10 });
            let items = waiting_from_events(core.events_after(0));
            assert_eq!((called(&core, "center_paused"), items.len()), (round + 1, 1));
            let data = json!({"item_id": items[0].id, "choice": 0});
            core.record(Event {
                kind: "inbox_item_answered".into(),
                data: Some(data),
                ..core_started(false)
            })?;
        }
        Ok(())
    }

    #[test]
    fn an_answer_that_is_not_a_resume_keeps_the_pause_and_raises_one_resume_item()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("breaker-leave")?;
        let mut desk = CenterDesk::new(parts, 80);
        for _ in 0..4 {
            let call = Event {
                kind: "center_called".into(),
                project: "demo".into(),
                unit: Some("X-1".into()),
                ..core_started(false)
            };
            core.record(call)?;
        }
        desk.advance(&mut core, UsageReading { percent: 10 });
        let first = waiting_from_events(core.events_after(0));
        let added = core
            .events_after(0)
            .iter()
            .rfind(|r| r.event().kind == "inbox_item_added");
        let options = added
            .and_then(|r| r.event().data.as_ref())
            .map(|d| d["options"].clone());
        assert_eq!(options, Some(json!(["resume the calls"])));
        let data = json!({"item_id": first[0].id, "choice": 1});
        core.record(Event {
            kind: "inbox_item_answered".into(),
            data: Some(data),
            ..core_started(false)
        })?;
        for _ in 0..3 {
            desk.advance(&mut core, UsageReading { percent: 10 });
        }
        let items = waiting_from_events(core.events_after(0));
        assert_eq!((items.len(), items[0].id.ends_with("-again")), (1, true));
        assert_eq!((called(&core, "center_paused"), called(&core, "center_called")), (1, 4));
        let data = json!({"item_id": items[0].id, "choice": 0});
        core.record(Event {
            kind: "inbox_item_answered".into(),
            data: Some(data),
            ..core_started(false)
        })?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((called(&core, "center_called"), desk.open.is_some()), (5, true));
        Ok(())
    }

    #[test]
    fn calls_and_a_pause_of_another_project_do_not_pause_this_one() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("breaker-other")?;
        let mut desk = CenterDesk::new(parts, 80);
        for kind in ["center_called"; 4].into_iter().chain(["center_paused"]) {
            let other = Event {
                kind: kind.into(),
                project: "other".into(),
                unit: Some("X-1".into()),
                data: Some(json!({"cases": ["X-1"]})),
                ..core_started(false)
            };
            core.record(other)?;
        }
        let before = called(&core, "center_called");
        desk.advance(&mut core, UsageReading { percent: 10 });
        let paused_demo = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "center_paused");
        assert_eq!(paused_demo.filter(|r| r.event().project == "demo").count(), 0);
        assert_eq!(
            (called(&core, "center_called") > before, desk.open.is_some()),
            (true, true)
        );
        Ok(())
    }

    #[test]
    fn a_refused_counter_gets_one_center_session_whose_answer_closes_the_case() -> Result<(), Box<dyn std::error::Error>>
    {
        let (_dir, mut core, mut parts) = stuck_unit("refused-counter")?;
        parts.plan = kapel_plan::parse_plan("wave=1\n").map_err(|e| format!("{e:?}"))?;
        let data = json!({"counter": "c1", "result": "refused: no rule"});
        let (kind, project) = ("counter_reached".into(), "demo".into());
        core.record(Event {
            kind,
            project,
            data: Some(data),
            ..core_started(false)
        })?;
        let mut desk = CenterDesk::new(parts, 80);
        for _ in 0..2 {
            desk.advance(&mut core, UsageReading { percent: 10 });
        }
        assert_eq!(called(&core, "center_called"), 1);
        let number = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no call")?;
        desk.turn_ended(
            &mut core,
            &number,
            false,
            "DECISION: answer\n{\"text\":\"keep the limit\"}",
        );
        assert_eq!((called(&core, "center_decision"), desk.open.is_none()), (1, true));
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((called(&core, "center_called"), desk.open.is_none()), (1, true));
        Ok(())
    }

    #[test]
    fn a_system_counter_at_its_threshold_is_recorded_and_called_as_a_case() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut parts) = stuck_unit("system-counter")?;
        parts.plan = kapel_plan::parse_plan("wave=1\n").map_err(|e| format!("{e:?}"))?;
        let body = "threshold = 2\naction = 'cut'\nevent = 'gate'\nwindow_days = 1\n[filter]\nresult = 'red'";
        let file = json!({
            "name": "web", "logic": "build in steps", "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [],
            "counters": [{"id": "reds", "description": "red gates", "location": "counters/reds", "body": body}],
            "package": {"version": 1, "docs": [], "elements": [{"id": "guard", "kind": "guard",
                "class": "quality", "topic": "other", "enabled": true, "text": "run"}]},
        });
        apply_authored(&mut core, "system-1", None, &file.to_string())?;
        list_connections(&mut core)?;
        let owner = event("demo", CONNECTIONS_SET, Role::Owner, None, json!(null)).who;
        switch_project_system(&mut core, "demo", owner, "web")?;
        for _ in 0..2 {
            core.record(event("demo", "gate", Role::Program, None, json!({"result": "red"})))?;
        }
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(
            (called(&core, "counter_reached"), called(&core, "center_called")),
            (1, 1)
        );
        Ok(())
    }

    #[test]
    fn a_feed_with_a_desk_calls_the_center_for_a_stuck_unit_on_its_second_look()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("feed")?;
        let feed_parts = FeedParts {
            repo: parts.repo.clone(),
            units: parts.units.clone(),
            project: parts.project.clone(),
            plan: parts.plan.clone(),
            host: parts.host.clone(),
            limiter: toml::from_str("")?,
            assumed: Some(10),
        };
        let mut feed = LocalFeed::new(feed_parts).with_center(CenterDesk::new(parts, 80));
        for _ in 0..2 {
            feed.reading(&mut core);
            feed.signals(&mut core);
            assert_eq!(called(&core, "center_called"), 1);
        }
        Ok(())
    }

    #[test]
    fn an_ended_wave_is_reviewed_after_the_cases_and_given_up_on_each_failure() -> Result<(), Box<dyn std::error::Error>>
    {
        let (_dir, mut core, mut parts) = stuck_unit("wave")?;
        let item = "[[item]]\nid='P'\ntitle='t'\nwave=1\n";
        parts.plan = kapel_plan::parse_plan(&PLAN.replace("wave=1\n", &format!("wave=2\n{item}")))
            .map_err(|e| format!("{e:?}"))?;
        let mut desk = CenterDesk::new(parts, 80);
        let ended = json!({"wave": 1, "open_items": ["P"]});
        let wave = event("demo", "wave_ended", Role::Program, None, ended);
        core.record(wave.clone())?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        let case = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no case call")?;
        assert!(matches!(&desk.open, Some((_, Subject::Unit(_), _))));
        desk.turn_ended(&mut core, &case, false, "DECISION: rework\n{\"note\":\"try again\"}");
        let good = "DECISION: wave\n{\"items\":[{\"item\":\"P\",\"outcome\":\"continue\"}]}";
        // The turns of each call as (is_error, text); no turn means that the session is dropped.
        let rows: [(&[(bool, &str)], &str); 4] = [
            (&[(false, "no"), (false, good)], "wave_reviewed"),
            (&[(false, "no"), (false, "no")], "wave_review_gave_up"),
            (&[(true, good)], "wave_review_gave_up"),
            (&[], "wave_review_gave_up"),
        ];
        for (turns, outcome) in rows {
            let before = called(&core, outcome);
            desk.advance(&mut core, UsageReading { percent: 10 });
            let number = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no review call")?;
            let last = core.events_after(0).last().ok_or("no event")?.event();
            let data = json!({"case": "wave", "wave": 1, "session": number});
            assert_eq!((last.kind.as_str(), &last.data), ("center_called", &Some(data)));
            for (is_error, text) in turns {
                assert!(desk.open.is_some());
                desk.turn_ended(&mut core, &number, *is_error, text);
            }
            if turns.is_empty() {
                desk.dropped(&mut core, &number, None);
            }
            assert_eq!((called(&core, outcome), desk.open.is_none()), (before + 1, true));
            let items = waiting_from_events(core.events_after(0));
            let gave_up = called(&core, "wave_review_gave_up");
            assert_eq!(items.len(), gave_up);
            if outcome == "wave_review_gave_up" {
                let event = core
                    .events_after(0)
                    .iter()
                    .map(|e| e.event())
                    .rfind(|e| e.kind == "wave_review_gave_up")
                    .ok_or("no give-up event")?;
                let reason = event.data.as_ref().and_then(|d| d["reason"].as_str());
                let reason = reason.filter(|r| !r.is_empty()).ok_or("no reason")?;
                let item = items.last().ok_or("no item")?;
                let title = format!("The review of wave 1 is given up: {reason}");
                assert_eq!(item.title, title);
                let seq = event.cause.ok_or("no cause")?;
                assert_eq!(item.id, format!("wave-review-gave-up-demo-{seq}"));
            }
            core.record(event("demo", "center_decision", Role::Center, None, json!({})))?;
            core.record(wave.clone())?;
        }
        // A file in place of the units folder fails the launch.
        desk.parts.units = desk.parts.claude.clone().into();
        let calls = called(&core, "center_called");
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(called(&core, "wave_review_gave_up"), 4);
        assert_eq!(called(&core, "center_called"), calls);
        Ok(())
    }

    #[test]
    fn repeated_failed_reviews_of_an_ended_wave_are_counted_and_end_stuck() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("counter")?;
        let plan = PLAN.replace("wave=1\n", "wave=2\n[[item]]\nid='P'\ntitle='t'\nwave=1\n");
        let mut desk = CenterDesk::new(parts, 80);
        desk.parts.plan = kapel_plan::parse_plan(&plan).map_err(|e| format!("{e:?}"))?;
        let ended = json!({"wave": 1, "open_items": ["P"]});
        for _ in 0..12 {
            core.record(event("demo", "center_decision", Role::Center, None, json!({})))?;
            core.record(event("demo", "wave_ended", Role::Program, None, ended.clone()))?;
            desk.advance(&mut core, UsageReading { percent: 10 });
            let number = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no review call")?;
            desk.dropped(&mut core, &number, None);
            if called(&core, "review_stuck") > 0 {
                break;
            }
        }
        let events = core.events_after(0);
        let counted = events.iter().map(|e| e.event()).filter(|e| e.kind == "review_counter");
        let rows: Vec<_> = counted
            .map(|e| (e.unit.clone(), e.data.clone().unwrap_or_default()))
            .collect();
        let gave_up = called(&core, "wave_review_gave_up");
        assert_eq!(rows.len(), gave_up);
        assert_eq!(rows[0], (None, json!({"failures": 1, "action": "continue"})));
        assert!(rows.iter().any(|(_, data)| data["action"] == "cut_finer"));
        assert_eq!(
            rows.last().map(|(_, data)| data["action"].clone()),
            Some(json!("stuck"))
        );
        let stuck = events
            .iter()
            .map(|e| e.event())
            .filter(|e| e.kind == "review_stuck")
            .count();
        assert_eq!(stuck, 1);
        let stuck = events
            .iter()
            .map(|e| e.event())
            .find(|e| e.kind == "review_stuck")
            .ok_or("no stuck")?;
        let seq = stuck.cause.ok_or("no cause")?;
        let items = waiting_from_events(events);
        assert!(
            items
                .iter()
                .any(|item| item.id == format!("wave-review-stuck-demo-{seq}"))
        );
        // The silent give-up of the stuck unit's own case adds one item for the unit.
        assert_eq!(items.len(), gave_up + 2);
        Ok(())
    }

    #[test]
    fn a_pending_view_gets_one_center_session_after_the_cases_and_a_twice_bad_one_no_more()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("view")?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        let case = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no case call")?;
        record_request(&mut core, "demo", "make it blue").map_err(|e| format!("{e:?}"))?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert!(desk.view.is_none());
        desk.turn_ended(&mut core, &case, false, "DECISION: rework\n{\"note\":\"try again\"}");
        let good = "DECISION: view\n{\"retelling\":\"blue\",\"requirements\":[46]}";
        for (answers, outcome) in [(vec![good], "view_recorded"), (vec!["no", "no"], "view_gave_up")] {
            if outcome == "view_gave_up" {
                record_request(&mut core, "demo", "make it red").map_err(|e| format!("{e:?}"))?;
            }
            desk.advance(&mut core, UsageReading { percent: 10 });
            desk.advance(&mut core, UsageReading { percent: 10 });
            let number = desk
                .view
                .as_ref()
                .map(|call| call.number.clone())
                .ok_or("no view call")?;
            assert!(number.starts_with("center-view-"), "{number}");
            for text in answers {
                desk.turn_ended(&mut core, &number, false, text);
            }
            desk.advance(&mut core, UsageReading { percent: 10 });
            assert_eq!((called(&core, outcome), desk.view.is_none()), (1, true));
        }
        assert_eq!(called(&core, "session_created"), 3);
        let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
        assert!(waiting.iter().any(|item| item.id == "view-1-confirm"));
        Ok(())
    }

    fn set_view_wait(core: &mut Core, minutes: u64) -> Result<(), Box<dyn std::error::Error>> {
        let mut settings = settings_from_events(core.events_after(0), "demo").map_err(|e| format!("{e:?}"))?;
        kapel_wire::settingslog::change_setting(
            core,
            &mut settings,
            "demo",
            "view_wait_minutes",
            minutes,
            "center",
            "test",
            1,
        )
        .map_err(|e| format!("{e:?}"))?;
        Ok(())
    }

    #[test]
    fn a_view_older_than_its_setting_is_retold_before_an_open_case_and_a_younger_one_waits()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("viewfirst")?;
        record_request(&mut core, "demo", "make it blue").map_err(|e| format!("{e:?}"))?;
        std::thread::sleep(Duration::from_millis(5));
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((desk.open.is_some(), desk.view.is_some()), (true, false));
        let case = desk.open.take().map(|call| call.0).ok_or("no case call")?;
        desk.parts.host.close(&case);
        set_view_wait(&mut core, 0)?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((desk.open.is_some(), desk.view.is_some()), (false, true));
        assert_eq!(called(&core, "session_created"), 2);
        Ok(())
    }

    #[test]
    fn a_change_of_view_wait_minutes_moves_the_limit() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, _) = view_only("viewlimit")?;
        std::thread::sleep(Duration::from_millis(5));
        let now = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
        let due = |core: &Core, at: u64| overdue_view(core.events_after(0), "demo", at).is_some();
        assert_eq!((due(&core, now), due(&core, now + 11 * 60_000)), (false, true));
        set_view_wait(&mut core, 30)?;
        assert_eq!(
            (due(&core, now + 11 * 60_000), due(&core, now + 31 * 60_000)),
            (false, true)
        );
        set_view_wait(&mut core, 0)?;
        assert!(due(&core, now));
        Ok(())
    }

    fn event(project: &str, kind: &str, role: Role, session: Option<&str>, data: serde_json::Value) -> Event {
        let who = Who {
            role,
            session: session.map(Into::into),
            env: None,
            model: None,
        };
        Event {
            kind: kind.into(),
            project: project.into(),
            who,
            data: Some(data),
            ..core_started(false)
        }
    }

    /// Registers the project with connections a (primary) and b.
    fn list_connections(core: &mut Core) -> Result<(), Box<dyn std::error::Error>> {
        for name in ["a", "b"] {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: "h".into(),
                login: name.into(),
                device: "d1".into(),
            }))?;
        }
        let card = ProjectCard {
            number: 1,
            name: "demo".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let owner = event("demo", CONNECTIONS_SET, Role::Owner, None, json!(null)).who;
        core.record(registration_event(&Registration { card, package }, owner)?)?;
        let listing = json!({"connections": ["a", "b"], "primary": "a"});
        core.record(event("demo", CONNECTIONS_SET, Role::Owner, None, listing))?;
        Ok(())
    }

    #[test]
    fn the_next_center_moves_off_a_limited_primary_with_the_hand_over() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core, mut parts) = stuck_unit("turn")?;
        let second = PLAN.replace("wave=1\n", "").replace("U-1", "U-2");
        parts.plan = kapel_plan::parse_plan(&format!("{PLAN}{second}")).map_err(|e| format!("{e:?}"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [InList, Running, Stuck] {
            record_move_in(&mut core, "demo", "U-2", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        list_connections(&mut core)?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 100 });
        let first = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no first call")?;
        for (kind, data) in [
            ("session_init", json!({})),
            ("session_result", json!({"is_error": false})),
        ] {
            core.record(event("demo", kind, Role::Center, Some(&first), data))?;
        }
        desk.turn_ended(&mut core, &first, false, "DECISION: rework\n{\"note\":\"try again\"}");
        let rejected = json!({"connection": "a", "kind": "k", "status": "rejected", "resets_at": null});
        core.record(event("kapel", "rate_limit", Role::Program, None, rejected))?;
        desk.advance(&mut core, UsageReading { percent: 100 });
        let next = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no second call")?;
        let links = center_links(core.events_after(0), "demo");
        assert_eq!(links, [(first.clone(), next.clone())]);
        let registry = kapel_wire::session::registry_of(&core);
        let connection = |n: &str| registry.get(n).and_then(|e| e.record.connection.clone());
        assert_eq!(
            (connection(&first), connection(&next)),
            (Some("a".into()), Some("b".into()))
        );
        let wanted = format!("Previous central session {first} ran on a");
        let deadline = Instant::now() + Duration::from_secs(10);
        let seen = || std::fs::read_to_string(dir.join("claude.in")).unwrap_or_default();
        while !seen().contains(&wanted) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen().contains(&wanted), "{}", seen());
        Ok(())
    }

    #[test]
    fn a_broken_off_case_session_is_followed_by_one_that_takes_over_its_case() -> Result<(), Box<dyn std::error::Error>>
    {
        let (dir, mut core, parts) = stuck_unit("broke")?;
        list_connections(&mut core)?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        let first = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no first call")?;
        core.record(event("demo", "session_init", Role::Center, Some(&first), json!({})))?;
        let data = json!({"session": first});
        core.record(event("demo", "session_broke_off", Role::Program, None, data))?;
        desk.dropped(&mut core, &first, None);
        assert!(desk.open.is_none());
        let state = registry_of(&core).get(&first).and_then(|e| e.state);
        assert_eq!(state, Some(SessionState::Dropped));
        desk.advance(&mut core, UsageReading { percent: 10 });
        let next = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no second call")?;
        let events = core.events_after(0).iter().map(Recorded::event);
        let calls: Vec<_> = events
            .filter(|e| e.kind == "center_called")
            .map(|e| (e.unit.clone(), e.cause))
            .collect();
        assert!(calls.len() == 2 && calls[0] == calls[1], "{calls:?}");
        assert_eq!(called(&core, "center_gave_up"), 0);
        assert_eq!(center_links(core.events_after(0), "demo"), [(first.clone(), next)]);
        let wanted = format!("Previous central session {first} ran on a");
        let deadline = Instant::now() + Duration::from_secs(10);
        let seen = || std::fs::read_to_string(dir.join("claude.in")).unwrap_or_default();
        while !seen().contains(&wanted) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen().contains(&wanted), "{}", seen());
        Ok(())
    }

    #[test]
    fn a_case_waits_while_another_central_session_is_open() -> Result<(), Box<dyn std::error::Error>> {
        use kapel_sessions::{Effort, Permissions, RoleVariant, SystemRef};
        let (_dir, mut core, parts) = stuck_unit("busy")?;
        list_connections(&mut core)?;
        let rec = |number: &str| SessionRecord {
            number: number.into(),
            device: "d1".into(),
            folder: "f".into(),
            role: Role::Center,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "s".into(),
                package_version: "1".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: None,
            connection: Some("a".into()),
        };
        // `c1` stays open; `c2`, recorded after it, is ended, so the turn starts a next session.
        for number in ["c1", "c2"] {
            record_created(&mut core, &rec(number), "demo")?;
        }
        let end = |core: &mut Core, number: &str, kind: &str| -> Result<(), Box<dyn std::error::Error>> {
            let mut event = created_event(&rec(number), "demo");
            event.kind = kind.into();
            core.append(event.into_event(core.next_seq()?))?;
            Ok(())
        };
        end(&mut core, "c2", "session_init")?;
        end(&mut core, "c2", "session_dropped")?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(
            (called(&core, "center_gave_up"), called(&core, "center_called")),
            (0, 0)
        );
        assert_eq!((called(&core, "session_created"), desk.open.is_none()), (2, true));
        end(&mut core, "c1", "session_init")?;
        end(&mut core, "c1", "session_dropped")?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(
            (called(&core, "center_gave_up"), called(&core, "center_called")),
            (0, 1)
        );
        Ok(())
    }

    /// A desk whose only waiting work is one pending view request: its plan has no unit, so no case comes first.
    fn view_only(tag: &str) -> Result<(kapel_model::testdir::TestDir, Core, CenterParts), Box<dyn std::error::Error>> {
        let (dir, mut core, mut parts) = stuck_unit(tag)?;
        parts.plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        record_request(&mut core, "demo", "make it blue").map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, parts))
    }

    #[test]
    fn a_view_waits_while_another_central_session_is_open() -> Result<(), Box<dyn std::error::Error>> {
        use kapel_sessions::{Effort, Permissions, RoleVariant, SystemRef};
        let (_dir, mut core, parts) = view_only("viewbusy")?;
        list_connections(&mut core)?;
        let rec = |number: &str| SessionRecord {
            number: number.into(),
            device: "d1".into(),
            folder: "f".into(),
            role: Role::Center,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "s".into(),
                package_version: "1".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: None,
            connection: Some("a".into()),
        };
        // `c1` stays open; `c2`, recorded after it, is ended, so the retelling starts a next session.
        for number in ["c1", "c2"] {
            record_created(&mut core, &rec(number), "demo")?;
        }
        let end = |core: &mut Core, number: &str, kind: &str| -> Result<(), Box<dyn std::error::Error>> {
            let mut event = created_event(&rec(number), "demo");
            event.kind = kind.into();
            core.append(event.into_event(core.next_seq()?))?;
            Ok(())
        };
        end(&mut core, "c2", "session_init")?;
        end(&mut core, "c2", "session_dropped")?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((called(&core, "view_gave_up"), desk.view.is_none()), (0, true));
        assert_eq!(called(&core, "session_created"), 2);
        end(&mut core, "c1", "session_init")?;
        end(&mut core, "c1", "session_dropped")?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((called(&core, "view_gave_up"), desk.view.is_none()), (0, false));
        Ok(())
    }

    #[test]
    fn a_view_call_that_cannot_launch_is_given_up_and_not_tried_again() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core, mut parts) = view_only("viewlaunch")?;
        // A file where the folder of the units should be: the folder of the session cannot be made.
        parts.units = dir.join("blocked");
        std::fs::write(&parts.units, "")?;
        let blocked = parts.units.clone();
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((called(&core, "view_gave_up"), desk.view.is_none()), (1, true));
        // The launch could work now, yet the request is not taken again.
        std::fs::remove_file(&blocked)?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((called(&core, "view_gave_up"), desk.view.is_none()), (1, true));
        assert_eq!(called(&core, "session_created"), 0);
        Ok(())
    }

    #[test]
    fn a_broken_off_view_retelling_is_followed_by_one_that_gets_the_hand_over() -> Result<(), Box<dyn std::error::Error>>
    {
        let (dir, mut core, parts) = view_only("viewbroke")?;
        list_connections(&mut core)?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        let first = desk
            .view
            .as_ref()
            .map(|call| call.number.clone())
            .ok_or("no first call")?;
        core.record(event("demo", "session_init", Role::Center, Some(&first), json!({})))?;
        let data = json!({"session": first});
        core.record(event("demo", "session_broke_off", Role::Program, None, data))?;
        desk.dropped(&mut core, &first, None);
        assert!(desk.view.is_none());
        desk.advance(&mut core, UsageReading { percent: 10 });
        let next = desk
            .view
            .as_ref()
            .map(|call| call.number.clone())
            .ok_or("no second call")?;
        assert_eq!(center_links(core.events_after(0), "demo"), [(first.clone(), next)]);
        let wanted = format!("Previous central session {first} ran on a");
        let deadline = Instant::now() + Duration::from_secs(10);
        let seen = || std::fs::read_to_string(dir.join("claude.in")).unwrap_or_default();
        while !seen().contains(&wanted) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let text = seen();
        let line = text.lines().find(|line| line.contains(&wanted)).ok_or(text.clone())?;
        assert!(line.contains("changed a view. Retell"), "{line}");
        Ok(())
    }

    #[test]
    fn a_view_call_on_a_limited_connection_is_ended_and_its_request_stays_pending()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = view_only("viewlimit")?;
        list_connections(&mut core)?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 100 });
        let call = desk.view.as_ref().ok_or("no view call")?;
        let (number, id) = (call.number.clone(), call.id.clone());
        core.record(event("demo", "session_init", Role::Center, Some(&number), json!({})))?;
        desk.advance(&mut core, UsageReading { percent: 100 });
        assert!(desk.view.is_some() && called(&core, "session_dropped") == 0);
        let rejected = json!({"connection": "a", "kind": "k", "status": "rejected", "resets_at": null});
        core.record(event("kapel", "rate_limit", Role::Program, None, rejected))?;
        desk.advance(&mut core, UsageReading { percent: 100 });
        assert!(desk.view.is_none());
        assert_eq!(
            (called(&core, "session_dropped"), called(&core, "view_gave_up")),
            (1, 0)
        );
        let pending = viewdesk::oldest(core.events_after(0), "demo").map(|request| request.id);
        assert_eq!(pending.as_ref(), Some(&id));
        // The pending request gets a new call on the free connection.
        desk.advance(&mut core, UsageReading { percent: 100 });
        let next = desk.view.as_ref().ok_or("no second view call")?;
        assert!(next.id == id && next.number != number);
        let registry = kapel_wire::session::registry_of(&core);
        let connection = registry.get(&next.number).and_then(|e| e.record.connection.clone());
        assert_eq!(connection.as_deref(), Some("b"));
        Ok(())
    }

    #[test]
    fn an_exhausted_held_case_gets_its_item_and_no_fourth_center_session() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut parts) = stuck_unit("exhausted")?;
        parts.plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let held = event(
            "demo",
            "safety_net_held",
            Role::Program,
            Some("U-1"),
            json!({"spot": "a.rs"}),
        );
        let seq = core.record(held)?.event().seq;
        for _ in 0..3 {
            let mut gave_up = event("demo", "center_gave_up", Role::Program, None, json!({}));
            gave_up.unit = Some("a.rs".into());
            gave_up.cause = Some(seq);
            core.record(gave_up)?;
        }
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(
            (called(&core, "inbox_item_added"), called(&core, "center_called")),
            (1, 0)
        );
        assert!(desk.open.is_none());
        Ok(())
    }

    /// A desk over a journal with an exhausted held case whose item is not yet recorded.
    fn exhausted_desk(
        tag: &str,
    ) -> Result<(kapel_model::testdir::TestDir, Core, CenterDesk), Box<dyn std::error::Error>> {
        let (dir, mut core, mut parts) = stuck_unit(tag)?;
        parts.plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let held = event(
            "demo",
            "safety_net_held",
            Role::Program,
            Some("U-1"),
            json!({"spot": "a.rs"}),
        );
        let seq = core.record(held)?.event().seq;
        for _ in 0..3 {
            let mut gave_up = event("demo", "center_gave_up", Role::Program, None, json!({}));
            gave_up.unit = Some("a.rs".into());
            gave_up.cause = Some(seq);
            core.record(gave_up)?;
        }
        Ok((dir, core, CenterDesk::new(parts, 80)))
    }

    #[test]
    fn the_cases_are_folded_once_over_an_unchanged_journal_and_again_when_the_plan_changes()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut parts) = stuck_unit("fold-once")?;
        parts.plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((desk.folds, desk.passes), (1, 1));
        let mut plan = desk.parts.plan.clone();
        plan.units = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?.units;
        desk.replan(&plan);
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(
            (desk.folds, desk.open.is_some()),
            (2, true),
            "a case that appeared is found"
        );
        Ok(())
    }

    #[test]
    fn a_quiet_journal_skips_the_pass_until_an_event_is_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut parts) = stuck_unit("quiet-pass")?;
        parts.plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let mut desk = CenterDesk::new(parts, 80);
        for _ in 0..3 {
            desk.advance(&mut core, UsageReading { percent: 10 });
        }
        let first = desk.passes;
        assert!(first <= 2, "only the passes that wrote or found nothing new run");
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(desk.passes, first, "an unchanged journal is not looked at again");
        let report = event("demo", "research_report", Role::Program, None, json!({"text": "late"}));
        core.record(report)?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((desk.passes, desk.folds), (first + 1, 2));
        Ok(())
    }

    #[test]
    fn a_pass_over_a_journal_that_grew_only_by_bulk_events_finds_the_same_case()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, parts) = stuck_unit("bulk-pass")?;
        // A paused center keeps the pass from calling, so only the test writes to the journal.
        core.record(event("demo", "center_paused", Role::Program, None, json!({})))?;
        let mut desk = CenterDesk::new(parts, 80);
        let found = |desk: &CenterDesk| desk.folded.as_ref().map(|(_, kept)| kept.cases.clone());
        desk.pass(&mut core, UsageReading { percent: 10 });
        let first = found(&desk).ok_or("no fold")?;
        assert_eq!(first.iter().map(|c| c.unit.as_str()).collect::<Vec<_>>(), ["U-1"]);
        core.record(event("demo", "tool_call", Role::Program, None, json!({})))?;
        desk.pass(&mut core, UsageReading { percent: 10 });
        assert_eq!((desk.folds, found(&desk)), (1, Some(first.clone())));
        desk.folded = None;
        desk.pass(&mut core, UsageReading { percent: 10 });
        assert_eq!((desk.folds, found(&desk)), (2, Some(first)));
        Ok(())
    }

    #[test]
    fn a_new_journal_event_folds_the_cases_again_and_a_report_that_appeared_is_found()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut parts) = stuck_unit("fold-event")?;
        parts.plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        let report = event("demo", "research_report", Role::Program, None, json!({"text": "late"}));
        core.record(report)?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!((desk.folds, desk.open.is_some()), (2, true));
        Ok(())
    }

    #[test]
    fn the_exhausted_pass_runs_once_while_the_journal_and_the_plan_stay_and_again_when_either_changes()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut desk) = exhausted_desk("exhausted-skip")?;
        let last = |core: &Core| core.events_after(0).last().map_or(0, |r| r.event().seq);
        // The desk believes the pass found nothing at this seq: the pass is skipped and records no item.
        desk.checked = Some((last(&core), 0));
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(called(&core, "inbox_item_added"), 0);
        // A changed plan runs the pass.
        let mut plan = desk.parts.plan.clone();
        plan.units = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?.units;
        desk.replan(&plan);
        desk.checked = Some((last(&core), 0));
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(called(&core, "inbox_item_added"), 1);
        Ok(())
    }

    #[test]
    fn a_new_journal_event_runs_the_exhausted_pass_again_and_a_pass_that_found_nothing_is_remembered()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut desk) = exhausted_desk("exhausted-seq")?;
        desk.checked = Some((0, 0));
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(called(&core, "inbox_item_added"), 1);
        assert_eq!(desk.checked, None, "a pass that recorded something is repeated");
        desk.advance(&mut core, UsageReading { percent: 10 });
        let at = core.events_after(0).last().map(|r| r.event().seq);
        assert_eq!(desk.checked, at.map(|at| (at, 0)));
        Ok(())
    }

    #[test]
    fn a_bulk_event_leaves_the_exhausted_key_and_a_status_event_changes_it() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut desk) = exhausted_desk("exhausted-bulk")?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        desk.advance(&mut core, UsageReading { percent: 10 });
        let kept = desk.checked;
        assert!(kept.is_some());
        core.record(event("demo", "tool_call", Role::Executor, Some("U-1"), json!({})))?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_eq!(desk.checked, kept);
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(&mut core, "demo", "U-1", InList, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert_ne!(desk.checked, kept);
        Ok(())
    }

    #[test]
    fn the_oldest_unread_report_wakes_a_fresh_center_whose_gap_is_applied_and_a_failed_turn_marks_it_read()
    -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core, mut parts) = stuck_unit("report")?;
        parts.plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let report = |kind, text| event("demo", kind, Role::Program, None, json!({"text": text}));
        core.record(report("research_report", "first"))?;
        core.record(report("subcenter_report", "second"))?;
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 90 });
        assert_eq!(called(&core, "center_called"), 0);
        desk.advance(&mut core, UsageReading { percent: 10 });
        let number = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no report call")?;
        let gap = "GAP: {\"title\":\"no rule\",\"rule\":\"R-014\"}\nnoted";
        desk.turn_ended(&mut core, &number, false, gap);
        assert_eq!(
            (called(&core, "plan_item_added"), called(&core, "center_report_read")),
            (1, 1)
        );
        desk.advance(&mut core, UsageReading { percent: 10 });
        let second = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no second call")?;
        assert_ne!(number, second);
        desk.turn_ended(&mut core, &second, true, "boom");
        let reads: Vec<_> = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "center_report_read")
            .collect();
        let reason = reads.last().and_then(|r| r.event().data.as_ref()?["reason"].as_str());
        assert_eq!((reads.len(), reason), (2, Some("the center's turn failed: boom")));
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert!(desk.open.is_none());
        Ok(())
    }

    #[test]
    fn a_report_is_in_the_prompt_of_the_next_center_session_is_marked_read_and_missing_from_the_one_after()
    -> Result<(), Box<dyn std::error::Error>> {
        let (dir, mut core, parts) = stuck_unit("reports")?;
        let data = json!({"session": "C-1", "items": ["P-1"], "reason": "line_cap"});
        core.record(event("demo", "subcenter_report", Role::Program, None, data))?;
        let seen = || std::fs::read_to_string(dir.join("claude.in")).unwrap_or_default();
        let mut desk = CenterDesk::new(parts, 80);
        desk.advance(&mut core, UsageReading { percent: 10 });
        let first = desk.open.as_ref().map(|call| call.0.clone()).ok_or("no call")?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen().contains("Report of sub-center") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen().contains("ended by") && seen().contains("line_cap"));
        assert_eq!(called(&core, "center_report_read"), 1);
        let mut record = registry_of(&core).get(&first).ok_or("no session")?.record.clone();
        (record.number, record.started_by) = ("S-9".into(), Some(first.clone()));
        record_created(&mut core, &record, "demo")?;
        record_active_started(&mut core, "demo", ActiveKind::Line, "L-1", Some("U-1"), "S-9")?;
        desk.turn_ended(&mut core, &first, false, "DECISION: rework\n{\"note\":\"again\"}");
        std::fs::write(dir.join("claude.in"), "")?;
        for to in [Running, Stuck] {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        desk.advance(&mut core, UsageReading { percent: 10 });
        assert!(desk.open.is_some());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen().contains("leads") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen().contains("Sub-center S-9 leads L-1") && !seen().contains("Report of sub-center"));
        Ok(())
    }
}
