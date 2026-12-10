//! The loop's executor that starts sessions through the checks of `start_executor` (R-005, R-015, R-095).

use crate::buildloop::SubcenterAsk;
use crate::centerapply::{accepted_breaches, rework_note};
use crate::codegate::system_marks;
use crate::linestart::{Executor, ExecutorStart, Rejected};
use crate::rolemodel::system_role_models;
use crate::rulegate;
use crate::runestimate::unit_run_kind;
use crate::sessionconn::on_connection;
use crate::settingslog::settings_from_events;
use crate::subcenterhandoff::{center_number, handover};
use crate::subcenterlines::{line_owner, review_owner};
use crate::systemgift::{started_version, system_gift};
use crate::unitdiff::UnitDiffError;
use kapel_env::class::{Class, Element, ElementKind};
use kapel_env::codeprompt::prompt_section_for;
use kapel_env::coderules::CodeRules;
use kapel_env::declared::Value;
use kapel_gate::reviewtask::{
    Accepted, AddedQuestion, ParentText, accepted_section, dependents_section, rules_line_except,
};
use kapel_journal::{Recorded, State};
use kapel_metrics::settings::Settings;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::projectsystem::current_system;
use kapel_project::systemuse::system_of_unit;
use kapel_runs::run::{RequirementError, Requirements, RunKind};
use kapel_sessions::rolemodel::ModelRole;
use kapel_sessions::start::start_executor_marked;
pub use kapel_sessions::startreview::Additions;
use kapel_sessions::startreview::{BatchReview, start_batch_reviewer, start_reviewer_with};
use kapel_sessions::{
    NewEvent, Refused, RunCap, Scope, SessionGift, SessionRecord, Started, WorkerRequest, created_event,
    start_subcenter,
};
use serde_json::json;
use std::collections::HashMap;

/// The setting that switches the question `question-<name>`; the security questions share one setting (R-158).
fn setting_of_question(name: &str) -> String {
    if name.starts_with("security-") {
        "review_security_questions".to_string()
    } else {
        format!("review_{name}_question")
    }
}

/// The added questions of the enabled `elements` whose setting `review_<name>_question` is on, and their
/// security rules with ids; an element of an optional setting only while that setting is on.
pub fn additions_of(elements: &[Element], on: impl Fn(&str) -> bool) -> Additions {
    let mut added = Additions::default();
    let rules = elements.iter().filter(|e| e.kind == ElementKind::Rule && e.enabled);
    for element in rules.filter(|e| rulegate::applies(&e.id, &on)) {
        let text = element.text.trim().to_string();
        let id = element.id.clone();
        match element.id.strip_prefix("question-") {
            Some(name) if rulegate::setting_of(&id).is_some() || on(&setting_of_question(name)) => {
                added.questions.push(AddedQuestion { id, text })
            }
            Some(_) => {}
            None if element.class == Class::Security => added.security_rules.push((id, text)),
            None => {}
        }
    }
    added
}

/// The additions of the project's current system under its effective settings; empty without a system.
pub fn review_additions(project: &str, events: &[Recorded]) -> Result<Additions, String> {
    let Some(name) = current_system(project, events) else {
        return Ok(Additions::default());
    };
    let store = crate::systemword::systems_from_journal(events).map_err(|e| format!("{e:?}"))?;
    let Some(entry) = store.get(&name) else {
        return Ok(Additions::default());
    };
    let settings = crate::declaredvalue::effective_settings(events, project).map_err(|e| e.to_string())?;
    let on = |name: &str| {
        let found = settings.iter().find(|s| s.setting.declaration.name == name);
        found.is_some_and(|s| s.setting.current == Value::Text("on".into()))
    };
    Ok(additions_of(&entry.system().package.elements, on))
}

/// The only thing that touches a real session.
pub trait Harness {
    /// The system the unit of the next worker request was given out under, if recorded (R-135).
    fn unit_system(&mut self, _system: Option<String>) {}

    /// The model the unit's system holds for the role of the next worker request, if it holds one (R-013).
    fn role_model(&mut self, _model: Option<String>) {}

    /// What the system gives the session of the next worker request, taken by the next launch (R-005).
    fn gift(&mut self, _gift: SessionGift) {}

    /// The plan was replaced: later requests are about units of this one (R-031).
    fn replan(&mut self, _plan: &PlanFile) {}

    /// The texts of the parents that views and declined versions of the journal give plan items, as (parent, text).
    fn reparent(&mut self, _pairs: &[(String, String)]) {}

    /// Whether no device can take a run of the unit with these needs now (R-067, R-068).
    fn must_wait(&mut self, _unit: &str, _needs: &Requirements) -> bool {
        false
    }

    /// What to ask for when a worker of `role` starts on the unit.
    fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String>;

    /// What to ask for when one reviewer starts over a batch of units, asked for as the unit `first` (R-057).
    /// This call is what tells a harness that the start is a batch; a wrapping harness passes it on.
    fn batch_request(&mut self, first: &str) -> Result<WorkerRequest, String> {
        self.request(Role::Reviewer, first)
    }

    /// The texts of the parent requirements of the unit's plan item, in the item's order.
    fn parents(&mut self, unit: &str) -> Vec<ParentText>;

    /// The commit the unit's work started from, if known.
    fn base(&mut self, unit: &str) -> Option<String>;

    /// The diff of the unit's `commit` from its base, as git prints it; by default this harness reads none (R-057).
    fn unit_diff(&self, _unit: &str, _commit: &str) -> Result<String, UnitDiffError> {
        let why = "this harness reads no unit diffs";
        Err(UnitDiffError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            why,
        )))
    }

    /// Launches a start that passed every check; the error is the reason it did not start.
    fn launch(&mut self, started: &Started) -> Result<(), String>;
}

/// The rejection of a start that the session checks refused.
fn rejected(refused: Box<Refused>) -> Rejected {
    Rejected {
        reason: refused.error.to_string(),
        event: refused.event,
    }
}

/// The asked request; a refused one and a blank session number are refused without an event.
#[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
fn numbered(asked: Result<WorkerRequest, String>) -> Result<WorkerRequest, Rejected> {
    let unrecorded = |reason| Rejected { reason, event: None };
    let request = asked.map_err(unrecorded)?;
    if request.number.trim().is_empty() {
        return Err(unrecorded("the session number must not be blank".to_string()));
    }
    Ok(request)
}

/// Starts executor and reviewer sessions. For an executor, `admit` runs the start checks, `start` launches what they passed.
pub struct SessionExecutor<H: Harness> {
    harness: H,
    project: String,
    plan: PlanFile,
    rules: CodeRules,
    line_cap: Option<RunCap>,
    admitted: Option<(String, Started)>,
    sole_device: Option<String>,
}

impl<H: Harness> SessionExecutor<H> {
    pub fn new(harness: H, project: String, plan: PlanFile, rules: CodeRules, line_cap: Option<RunCap>) -> Self {
        Self {
            harness,
            project,
            plan,
            rules,
            line_cap,
            admitted: None,
            sole_device: None,
        }
    }

    /// Every run of this executor goes to the device `name`, so it waits for room there (R-064, R-067).
    #[must_use]
    pub fn with_sole_device(mut self, name: impl Into<String>) -> Self {
        self.sole_device = Some(name.into());
        self
    }

    /// What the harness asks for a worker of `role` on the unit, if it passes `numbered`.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn requested(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, Rejected> {
        numbered(self.harness.request(role, unit))
    }

    /// Tells the harness the unit's system and that system's model of the role, for the next request.
    fn tell_system(&mut self, role: ModelRole, unit: &str, events: &[Recorded]) {
        let system = system_of_unit(&self.project, unit, events);
        self.tell(role, system, events);
    }

    /// Tells the harness this system and its model of the role, for the next request.
    fn tell(&mut self, role: ModelRole, system: Option<String>, events: &[Recorded]) {
        let models = system.as_deref().map(|name| system_role_models(events, name));
        let model = models.and_then(|models| models.get(role).map(str::to_string));
        self.harness.unit_system(system);
        self.harness.role_model(model);
    }

    /// Refuses a start under a system other than the one the unit was given out under (R-135).
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn under_unit_system(&self, request: &WorkerRequest, unit: &str, events: &[Recorded]) -> Result<(), Rejected> {
        let asked = &request.system.name;
        let Some(required) = system_of_unit(&self.project, unit, events).filter(|required| required != asked) else {
            return Ok(());
        };
        let reason = format!("unit {unit} must start under the system {required}, not {asked}");
        Err(self.refusal(request, Some(unit), reason, events))
    }

    /// The additions of the project's system for a reviewer; a start whose system cannot be read is refused.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn additions(&self, request: &WorkerRequest, unit: &str, events: &[Recorded]) -> Result<Additions, Rejected> {
        review_additions(&self.project, events).map_err(|reason| self.refusal(request, Some(unit), reason, events))
    }

    /// A refusal of the asked-for start, with its event if the request makes a session record.
    fn refusal(&self, request: &WorkerRequest, unit: Option<&str>, reason: String, events: &[Recorded]) -> Rejected {
        let record = SessionRecord::new(request.session.clone(), request.system.clone(), request.number.clone());
        let event = record.ok().map(|mut record| {
            on_connection(&mut record, &self.project, events);
            self.rejection_event(&record, unit, &reason)
        });
        Rejected { reason, event }
    }

    /// Hands the harness what the request's system gives its session and sets the request to the version of
    /// that system, if it is stored (R-135); refuses the start if that cannot be told.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn hand_gift(
        &mut self,
        request: &mut WorkerRequest,
        unit: Option<&str>,
        events: &[Recorded],
    ) -> Result<(), Rejected> {
        let name = &request.system.name;
        let given = system_gift(events, &self.project, name, request.session.role);
        let given = given.and_then(|gift| Ok((gift, started_version(events, name)?)));
        let (gift, version) = given.map_err(|reason| self.refusal(request, unit, reason, events))?;
        if let Some(version) = version {
            request.system.package_version = version;
        }
        self.harness.gift(gift);
        Ok(())
    }

    /// The `session_start_rejected` event of a start refused for `reason`.
    fn rejection_event(&self, record: &SessionRecord, unit: Option<&str>, reason: &str) -> NewEvent {
        let mut event = created_event(record, &self.project);
        event.kind = "session_start_rejected".into();
        event.data = json!({"reason": reason, "session": record.number, "device": record.device});
        if let Some(connection) = &record.connection {
            event.data["connection"] = connection.as_str().into();
        }
        if let Some(unit) = unit {
            event.data["unit"] = unit.into();
        }
        event
    }

    /// Launches a reviewer or sub-center; a failure carries its `session_start_rejected` event.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn launch_recorded(&mut self, started: &Started, unit: Option<&str>) -> Result<(), Rejected> {
        self.harness.launch(started).map_err(|reason| {
            let event = Some(self.rejection_event(&started.record, unit, &reason));
            Rejected { reason, event }
        })
    }

    /// A reviewer start that passed its checks and was launched; it reviews the latest handed-in commit of the unit.
    /// With no such commit or no base it is refused without an event.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn start_review(&mut self, unit: &str, events: &[Recorded], extra: &str) -> Result<SessionRecord, Rejected> {
        let parents = self.harness.parents(unit);
        self.tell_system(ModelRole::Reviewer, unit, events);
        let mut request = self.requested(Role::Reviewer, unit)?;
        let owner = review_owner(events, &self.project, &self.plan, unit);
        request.session.started_by = owner.or(request.session.started_by);
        self.under_unit_system(&request, unit, events)?;
        let (base, commit) = self.review_range(unit, events)?;
        self.hand_gift(&mut request, Some(unit), events)?;
        let added = self.additions(&request, unit, events)?;
        let range = (base.as_str(), commit.as_str());
        let started = start_reviewer_with(request, &self.project, unit, &self.plan, &parents, range, &added);
        let lines = self.unit_lines(unit);
        self.launch_review(started.map_err(rejected)?, Some(unit), events, extra, lines)
    }

    /// One reviewer for the units, asked for as the first one's, over the latest handed-in commit of each (R-057).
    /// Refused as a whole as `start_review` refuses a single unit.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn start_batch(&mut self, units: &[String], events: &[Recorded]) -> Result<SessionRecord, Rejected> {
        let first = units.first().map_or("", String::as_str);
        self.tell_system(ModelRole::Reviewer, first, events);
        let mut request = numbered(self.harness.batch_request(first))?;
        let owner = review_owner(events, &self.project, &self.plan, first);
        request.session.started_by = owner.or(request.session.started_by);
        let mut asked = Vec::new();
        for unit in units {
            self.under_unit_system(&request, unit, events)?;
            let (base, commit) = self.review_range(unit, events)?;
            asked.push((unit, self.harness.parents(unit), base, commit));
        }
        self.hand_gift(&mut request, None, events)?;
        let reviews: Vec<_> = asked
            .iter()
            .map(|(unit, parents, base, commit)| BatchReview {
                unit_id: unit,
                parents,
                base,
                commit,
            })
            .collect();
        let added = self.additions(&request, first, events)?;
        let started = start_batch_reviewer(request, &self.project, &self.plan, &reviews, &added);
        let lines = units.iter().map(|unit| self.unit_lines(unit)).max().unwrap_or(u32::MAX);
        self.launch_review(started.map_err(rejected)?, None, events, "", lines)
    }

    /// The size the plan gives a unit; an unknown unit counts as the largest, so that no rule is dropped for it.
    fn unit_lines(&self, unit: &str) -> u32 {
        self.plan
            .units
            .iter()
            .find(|u| u.id == unit)
            .map_or(u32::MAX, |u| u.size)
    }

    /// The base and the latest handed-in commit of the unit; without either the refusal has no event.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn review_range(&mut self, unit: &str, events: &[Recorded]) -> Result<(String, String), Rejected> {
        let unrecorded = |reason| Rejected { reason, event: None };
        let handed_in = events
            .iter()
            .rev()
            .map(Recorded::event)
            .find(|e| e.kind == "result_handed_in" && e.project == self.project && e.unit.as_deref() == Some(unit));
        let commit = handed_in.and_then(|e| e.data.as_ref()?.get("commit")?.as_str());
        let commit = commit.ok_or_else(|| unrecorded(format!("unit {unit} has no handed-in commit")))?;
        let base = self.harness.base(unit).filter(|base| !base.trim().is_empty());
        let base = base.ok_or_else(|| unrecorded(format!("the base of unit {unit} is not known")))?;
        Ok((base, commit.to_string()))
    }

    /// Completes the prompt of an admitted reviewer and launches it.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn launch_review(
        &mut self,
        mut started: Started,
        unit: Option<&str>,
        events: &[Recorded],
        extra: &str,
        lines: u32,
    ) -> Result<SessionRecord, Rejected> {
        on_connection(&mut started.record, &self.project, events);
        started.prompt.push_str(extra);
        let ids: Vec<&str> = self.rules.picked(lines).iter().map(|r| r.id.as_str()).collect();
        let accepted: Vec<Accepted> = unit.map_or_else(Vec::new, |u| {
            accepted_breaches(events, &self.project, u)
                .into_iter()
                .map(|(rule, files, word)| Accepted {
                    rule,
                    files,
                    word: word.to_string(),
                })
                .collect()
        });
        let depends = |deps: &[String]| unit.is_some_and(|me| deps.iter().any(|d| d == me));
        let units = self.plan.units.iter().filter(|u| depends(&u.deps));
        let titles: Vec<&str> = units.map(|u| u.title.as_str()).collect();
        started.prompt.push_str(&accepted_section(&accepted));
        started.prompt.push_str(&dependents_section(&titles));
        started.prompt.push_str(&rules_line_except(&ids, &accepted));
        if let Some(section) = prompt_section_for(&self.rules, lines) {
            let ask = "For each rule above that the change violates, add a line `VIOLATED: <rule id> | <place>` after the verdict line.";
            started.prompt.push_str(&format!("\n{section}\n\n{ask}\n"));
        }
        self.launch_recorded(&started, unit)?;
        Ok(started.record)
    }

    /// A sub-center start under the main center that passed its checks and was launched with its hand-over.
    #[allow(clippy::result_large_err, reason = "a refusal carries its journal event by value")]
    fn launch_subcenter(
        &mut self,
        ask: &SubcenterAsk,
        existing: &[Scope],
        events: &[Recorded],
    ) -> Result<(SessionRecord, Scope), Rejected> {
        let system = current_system(&self.project, events).unwrap_or_else(|| self.project.clone());
        self.tell(ModelRole::SubCenter, Some(system), events);
        let mut request = self.requested(Role::Center, "")?;
        request.session.started_by = Some(center_number(events, &self.project));
        self.hand_gift(&mut request, None, events)?;
        let scope = Scope {
            owner: request.number.clone(),
            items: ask.items.clone(),
            areas: ask.areas.clone(),
        };
        let start = start_subcenter(
            request.session,
            request.system,
            request.number,
            &self.project,
            ask.worktree_roots.clone(),
            existing,
            scope,
            ask.line_cap,
        )
        .map_err(|refused| Rejected {
            reason: refused.error.to_string(),
            event: refused.event,
        })?;
        let mut started = Started {
            record: start.record,
            prompt: handover(events, &self.project, &self.plan, ask),
            write_roots: start.write_roots,
        };
        on_connection(&mut started.record, &self.project, events);
        self.launch_recorded(&started, None)?;
        Ok((started.record, start.scope))
    }
}

impl<H: Harness> Executor for SessionExecutor<H> {
    fn needs(&self, unit: &str, events: &[Recorded]) -> Result<(RunKind, Requirements), String> {
        let planned = self.plan.units.iter().find(|u| u.id == unit);
        let needs = match planned.and_then(|u| u.needs.as_deref()) {
            Some(text) => Requirements::from_json(text).map_err(|refused| match refused {
                RequirementError::Unknown { field } => format!("unknown requirement field `{field}`"),
                RequirementError::Invalid(why) => format!("bad requirements: {why}"),
            })?,
            None => Requirements::default(),
        };
        let holds = self
            .plan
            .units
            .iter()
            .any(|u| u.id != unit && u.deps.iter().any(|d| d == unit));
        let kind = if holds {
            RunKind::HoldsOtherWork
        } else {
            let limit = settings_from_events(events, &self.project)
                .ok()
                .and_then(|settings| settings.get("short_run_seconds"))
                .or_else(|| Settings::default_of("short_run_seconds"))
                .unwrap_or_default();
            unit_run_kind(events, &self.project, limit)
        };
        Ok((kind, needs))
    }

    fn must_wait(&mut self, unit: &str) -> bool {
        let needs = self.needs(unit, &[]);
        needs.is_ok_and(|(_, needs)| self.harness.must_wait(unit, &needs))
    }

    fn sole_device(&self) -> Option<String> {
        self.sole_device.clone()
    }

    fn admit(&mut self, unit: &str, events: &[Recorded]) -> Result<Option<String>, Rejected> {
        self.admitted = None;
        self.tell_system(ModelRole::Executor, unit, events);
        let mut request = self.requested(Role::Executor, unit)?;
        let owner = line_owner(events, &self.project, &self.plan, unit);
        request.session.started_by = owner.or(request.session.started_by);
        self.under_unit_system(&request, unit, events)?;
        self.hand_gift(&mut request, Some(unit), events)?;
        let status = State::from_events(events).status_in(&self.project, unit);
        let statuses: HashMap<_, _> = status.map(|s| (unit.to_string(), s)).into_iter().collect();
        // A system that cannot be read leaves the usual mark; the gate reports it.
        let marks = system_marks(&self.project, unit, events).unwrap_or_default();
        let mut started = start_executor_marked(
            request,
            &self.project,
            unit,
            &self.plan,
            &statuses,
            (&self.rules, &marks),
            self.line_cap.as_mut(),
        )
        .map_err(|refused| Rejected {
            reason: refused.error.to_string(),
            event: refused.event,
        })?;
        if let Some(note) = rework_note(events, &self.project, unit) {
            started.prompt = format!("{}\n\n## From the center\n{note}", started.prompt);
        }
        on_connection(&mut started.record, &self.project, events);
        let record = &started.record;
        let starter = record.started_by.clone().unwrap_or_else(|| record.number.clone());
        self.admitted = Some((unit.to_string(), started));
        Ok(Some(starter))
    }

    fn target(&self, unit: &str) -> Option<String> {
        let admitted = self.admitted.as_ref().filter(|(admitted, _)| admitted == unit);
        admitted.map(|(_, started)| started.record.device.clone())
    }

    fn start(&mut self, unit: &str) -> Result<ExecutorStart, String> {
        let (_, started) = self
            .admitted
            .take_if(|(admitted, _)| admitted == unit)
            .ok_or_else(|| format!("no admitted start of unit {unit}"))?;
        self.harness.launch(&started)?;
        Ok(ExecutorStart {
            device: started.record.device.clone(),
            session: started.record,
        })
    }

    fn replan(&mut self, plan: &PlanFile) {
        self.plan = plan.clone();
        self.harness.replan(plan);
    }

    fn reparent(&mut self, pairs: &[(String, String)]) {
        self.harness.reparent(pairs);
    }

    fn review(&mut self, unit: &str, events: &[Recorded]) -> Option<Result<SessionRecord, Rejected>> {
        Some(self.start_review(unit, events, ""))
    }

    fn unit_diff(&self, unit: &str, commit: &str) -> Result<String, UnitDiffError> {
        self.harness.unit_diff(unit, commit)
    }

    fn batch_review(&mut self, units: &[String], events: &[Recorded]) -> Option<Result<SessionRecord, Rejected>> {
        Some(self.start_batch(units, events))
    }

    fn weakening_review(
        &mut self,
        unit: &str,
        findings: &[String],
        events: &[Recorded],
    ) -> Option<Result<SessionRecord, Rejected>> {
        let lines: String = findings.iter().map(|f| format!("- {f}\n")).collect();
        let extra = format!(
            "\n## This is the separate review of weakened tests\n{lines}\
             Is each weakening justified by the unit and its parent requirements?\n\
             The first line of your answer is exactly VERDICT: pass or VERDICT: fail.\n"
        );
        Some(self.start_review(unit, events, &extra))
    }

    fn subcenter(
        &mut self,
        ask: &SubcenterAsk,
        existing: &[Scope],
        events: &[Recorded],
    ) -> Option<Result<(SessionRecord, Scope), Rejected>> {
        Some(self.launch_subcenter(ask, existing, events))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::buildloop::StepOutcome;
    use crate::giveout::GiveOutInputs;
    use crate::handin::accept_hand_in;
    use crate::linestart::{LineStart, start_line};
    use crate::pick::LoopContext;
    use crate::runevents::{record_run_finished, record_run_started};
    use crate::settingslog::change_setting;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::coderules::{CodeRule, RuleScope};
    use kapel_env::package::{Package, Version};
    use kapel_gate::reviewtask::{answer_section, build_review_task};
    use kapel_journal::Who;
    use kapel_metrics::settings::Settings;
    use kapel_model::{RunOutcome, UnitStatus};
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_project::systemuse::given_out_event;
    use kapel_runs::run::RunId;
    use kapel_sessions::{Effort, NewSession, Permissions, StartItem, SystemRef, WorkerInput};
    use kapel_system::content::{ActionKind, Hook, Moment, Part};
    use kapel_system::record::Author;
    use kapel_system::store::SystemStore;
    use kapel_system::system::System;

    type R = Result<(), Box<dyn std::error::Error>>;

    pub(crate) const PLAN: &str = r#"
wave = 1
item = [{ id = "P-001", title = "Item", parent = ["R-1"], wave = 1 }]
unit = [{ id = "U-001", item = "P-001", title = "One", files = [], size = 10, what = "one" }]
"#;

    /// Asks for a session in `folder` and keeps the prompts it launched; in a `no-launch` folder every launch fails.
    /// The base is `b0`; in a `no-base` folder there is none and in a `blank-base` folder it is blank.
    pub(crate) struct StandIn {
        pub(crate) folder: String,
        pub(crate) number: String,
        pub(crate) launched: Vec<String>,
        pub(crate) write_roots: usize,
        pub(crate) gifts: Vec<SessionGift>,
    }

    impl Harness for StandIn {
        fn gift(&mut self, gift: SessionGift) {
            self.gifts.push(gift);
        }

        fn request(&mut self, role: Role, _unit: &str) -> Result<WorkerRequest, String> {
            Ok(WorkerRequest {
                session: NewSession {
                    device: "dev-a".into(),
                    folder: self.folder.clone(),
                    role,
                    model: "m1".into(),
                    effort: Effort::Low,
                    permissions: Permissions::Default,
                    started_by: (role == Role::Center).then(|| "S-0".into()),
                },
                system: SystemRef {
                    name: "sys".into(),
                    package_version: "1.2".into(),
                },
                number: match role {
                    Role::Reviewer if !self.number.trim().is_empty() => "S-2".into(),
                    _ => self.number.clone(),
                },
                inputs: vec![WorkerInput::Task],
                items: vec![StartItem::Rules],
            })
        }

        fn parents(&mut self, _unit: &str) -> Vec<ParentText> {
            vec![ParentText {
                id: "R-1".into(),
                text: "parent text".into(),
            }]
        }

        fn base(&mut self, _unit: &str) -> Option<String> {
            if self.folder.ends_with("no-base") {
                return None;
            }
            let blank = self.folder.ends_with("blank-base");
            Some(if blank { "  " } else { "b0" }.into())
        }

        fn launch(&mut self, started: &Started) -> Result<(), String> {
            self.launched.push(started.prompt.clone());
            self.write_roots = started.write_roots.len();
            if self.folder.ends_with("no-launch") {
                return Err("the harness did not start".into());
            }
            Ok(())
        }
    }

    #[test]
    fn a_good_start_records_the_session_and_launches_the_prompt_of_the_unit() -> R {
        let dir = TestDir::new("sessionexec", "good")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let result = start_line(&mut core, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        assert_eq!(result, LineStart::Started(RunId(1)));
        let recorded = core.events_after(0).iter().skip(before);
        let kinds: Vec<_> = recorded.map(|r| r.event().kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["run_queued", "session_created", "run_started", "active_started"]
        );
        let prompts = &executor.harness.launched;
        assert_eq!(prompts.len(), 1);
        assert!(prompts.iter().all(|p| p.starts_with("Unit U-001: One\n")));
        Ok(())
    }

    #[test]
    fn the_executor_prompt_ends_with_the_rework_note_of_the_center() -> R {
        let dir = TestDir::new("sessionexec", "rework-note")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let admitted = executor.admit("U-001", core.events_after(0));
        admitted.map_err(|refused| refused.reason)?;
        executor.start("U-001")?;
        let data = json!({"outcome": "rework", "note": "check the empty case"});
        let decision = crate::base::draft_in("p", "center_decision", Role::Center, Some("U-001"), data);
        core.record(decision)?;
        let admitted = executor.admit("U-001", core.events_after(0));
        admitted.map_err(|refused| refused.reason)?;
        let targets = ["U-001", "U-002"].map(|unit| executor.target(unit));
        assert_eq!(targets, [Some("dev-a".to_string()), None]);
        executor.start("U-001")?;
        let [plain, reworked] = executor.harness.launched.as_slice() else {
            return Err("not two launches".into());
        };
        assert!(!plain.contains("## From the center"));
        let want = format!("{plain}\n\n## From the center\ncheck the empty case");
        assert_eq!(reworked, &want);
        Ok(())
    }

    #[test]
    fn a_refused_start_records_the_refusal_and_the_stuck_move_and_never_launches() -> R {
        let dir = TestDir::new("sessionexec", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: "wt".into(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let result = start_line(&mut core, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        let reason = "the folder of a session must be absolute";
        assert_eq!(result, LineStart::Failed(reason.into()));
        let recorded = core.events_after(0).iter().skip(before);
        let kinds: Vec<_> = recorded.map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds, ["session_start_rejected", kapel_journal::state::STATUS_KIND]);
        let status = State::from_events(core.events_after(0)).status_in("p", "U-001");
        assert_eq!(status, Some(UnitStatus::Stuck));
        assert!(executor.start("U-001").is_err());
        assert!(executor.harness.launched.is_empty());
        Ok(())
    }

    #[test]
    fn a_blank_session_number_is_refused_without_an_event_and_never_launches() -> R {
        for number in ["", "  "] {
            let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            let harness = StandIn {
                folder: std::env::temp_dir().join("wt").to_string_lossy().into_owned(),
                number: number.into(),
                launched: Vec::new(),
                write_roots: 0,
                gifts: Vec::new(),
            };
            let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
            let refused = executor.admit("U-001", &[]).err().ok_or("admitted")?;
            assert_eq!(refused.reason, "the session number must not be blank");
            assert!(refused.event.is_none());
            assert!(executor.start("U-001").is_err());
            let ask = SubcenterAsk {
                items: vec!["P-001".into()],
                areas: Vec::new(),
                worktree_roots: vec![std::env::temp_dir().join("wt")],
                line_cap: 2,
            };
            let review = executor.review("U-001", &[]).and_then(Result::err);
            let sub = executor.subcenter(&ask, &[], &[]).and_then(Result::err);
            for refused in [review.ok_or("reviewed")?, sub.ok_or("started")?] {
                assert_eq!(refused.reason, "the session number must not be blank");
                assert!(refused.event.is_none());
            }
            assert!(executor.harness.launched.is_empty());
        }
        Ok(())
    }

    /// Starts the line of U-001 under `plan`; gives the result and the events the start recorded.
    fn started_under(name: &str, plan: &str) -> Result<(LineStart, Vec<Recorded>), Box<dyn std::error::Error>> {
        let dir = TestDir::new("sessionexec", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(plan).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let result = start_line(&mut core, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        Ok((result, core.events_after(0).iter().skip(before).cloned().collect()))
    }

    #[test]
    fn an_unknown_requirement_refuses_the_run_without_queueing_it_or_asking_the_owner() -> R {
        let plan = PLAN.replace(r#"what = "one""#, r#"what = "one", needs = '{"gpu":"big"}'"#);
        let (result, events) = started_under("gpu", &plan)?;
        let reason = "unknown requirement field `gpu`";
        assert_eq!(result, LineStart::Failed(reason.into()));
        let kinds: Vec<_> = events.iter().map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds, ["run_refused", kapel_journal::state::STATUS_KIND]);
        let refused = events.first().ok_or("no event")?.event();
        assert_eq!(
            (
                refused.project.as_str(),
                refused.unit.as_deref(),
                refused.run.as_deref()
            ),
            ("p", Some("U-001"), Some("1"))
        );
        assert_eq!(refused.data, Some(json!({"reason": reason})));
        Ok(())
    }

    #[test]
    fn a_run_is_queued_with_its_kind_and_requirements() -> R {
        let needing = PLAN.replace(r#"what = "one""#, r#"what = "one", needs = '{"os":"windows"}'"#);
        let held = r#"unit = [{ id = "U-002", item = "P-001", title = "Two", deps = ["U-001"], files = [], size = 10, what = "two" }, "#;
        let holding = PLAN.replace("unit = [", held);
        for (name, plan, kind, os) in [
            ("os", needing, "long", json!("windows")),
            ("holds", holding, "holds_other_work", json!(null)),
        ] {
            let (result, events) = started_under(name, &plan)?;
            assert_eq!(result, LineStart::Started(RunId(1)));
            let queued = events.first().ok_or("no event")?.event();
            assert_eq!(queued.kind, "run_queued");
            let needs = json!({"os": os, "programs": [], "min_memory_mb": 0, "device": null});
            assert_eq!(queued.data, Some(json!({"kind": kind, "needs": needs})));
        }
        Ok(())
    }

    #[test]
    fn a_unit_run_after_a_long_finished_one_is_queued_as_long() -> R {
        let dir = TestDir::new("sessionexec", "estimate")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        record_run_started(&mut core, "p", RunId(1), "U-000", "a")?;
        std::thread::sleep(std::time::Duration::from_millis(20));
        record_run_finished(&mut core, "p", RunId(1), "U-000", Some("a"), RunOutcome::Green)?;
        let (kind, _) = executor.needs("U-001", core.events_after(0))?;
        assert_eq!(kind, RunKind::Short);
        let mut settings = Settings::default();
        change_setting(&mut core, &mut settings, "p", "short_run_seconds", 0, "owner", "w", 1)?;
        let (kind, _) = executor.needs("U-001", core.events_after(0))?;
        assert_eq!(kind, RunKind::Long);
        Ok(())
    }

    type HandedIn = (Vec<StepOutcome>, Vec<String>, StandIn, Vec<Recorded>);

    /// Starts the executor's line, then hands in its unit with the reviewer asked for in `folder`;
    /// gives the outcomes, the kinds the hand-in recorded, the harness and the journal.
    fn hand_in_reviewed(name: &str, folder: &str) -> Result<HandedIn, Box<dyn std::error::Error>> {
        let dir = TestDir::new("sessionexec", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan.clone(), rules, None);
        start_line(&mut core, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        executor.harness.folder = folder.into();
        let before = core.events_after(0).len();
        let inputs = GiveOutInputs {
            base_tip: None,
            env_version_checked: true,
            known_requirements: Vec::new(),
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "p",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let outcomes = accept_hand_in(&mut core, &ctx, &mut executor, "S-1", "U-001".into(), "c1".into())
            .map_err(|e| format!("{e:?}"))?;
        let recorded = core.events_after(0).iter().skip(before);
        let kinds = recorded.map(|r| r.event().kind.clone()).collect();
        Ok((outcomes, kinds, executor.harness, core.events_after(0).to_vec()))
    }

    #[test]
    fn an_accepted_result_starts_a_reviewer_with_the_review_task_and_no_write_root() -> R {
        let folder = std::env::temp_dir().join("wt").to_string_lossy().into_owned();
        let (outcomes, kinds, mut harness, _) = hand_in_reviewed("review", &folder)?;
        let started = StepOutcome::ReviewStarted {
            unit: "U-001".into(),
            session: "S-2".into(),
        };
        assert_eq!(outcomes.get(1), Some(&started));
        assert_eq!(
            kinds,
            ["result_handed_in", "review_batch_unreadable", "session_created"]
        );
        let task = build_review_task("One", "Item", &harness.parents("U-001")).map_err(|e| format!("{e:?}"))?;
        let prompt = task + &answer_section("b0", "c1");
        assert_eq!((harness.launched.get(1), harness.write_roots), (Some(&prompt), 0));
        Ok(())
    }

    #[test]
    fn the_reviewer_gets_the_latest_commit_of_its_unit_and_is_refused_without_a_commit_or_a_base() -> R {
        let dir = TestDir::new("sessionexec", "review-range")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let hand_ins = [
            ("p", "U-001", "c1"),
            ("p", "U-001", "c2"),
            ("p", "U-002", "c3"),
            ("q", "U-001", "c4"),
        ];
        for (project, unit, commit) in hand_ins {
            let data = serde_json::json!({"unit": unit, "commit": commit});
            let mut event = crate::base::draft_in("kapel", "result_handed_in", Role::Executor, Some(unit), data);
            event.project = project.into();
            event.seq = core.next_seq()?;
            core.append(event)?;
        }
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let reviewed = executor.review("U-001", core.events_after(0)).ok_or("no reviews")?;
        reviewed.map_err(|refused| refused.reason)?;
        let parents = executor.harness.parents("U-001");
        let task = build_review_task("One", "Item", &parents).map_err(|e| format!("{e:?}"))?;
        assert_eq!(executor.harness.launched, [task + &answer_section("b0", "c2")]);
        let others = core.events_after(core.next_seq()? - 3);
        let no_commit = "unit U-001 has no handed-in commit";
        let no_base = "the base of unit U-001 is not known";
        for (folder, events, reason) in [
            ("wt", &[][..], no_commit),
            ("wt", others, no_commit),
            ("no-base", core.events_after(0), no_base),
            ("blank-base", core.events_after(0), no_base),
        ] {
            executor.harness.folder = std::env::temp_dir().join(folder).to_string_lossy().into_owned();
            let refused = executor.review("U-001", events).and_then(Result::err);
            let refused = refused.ok_or("reviewed")?;
            assert_eq!((refused.reason.as_str(), refused.event), (reason, None));
            assert_eq!(executor.harness.launched.len(), 1);
        }
        Ok(())
    }

    #[test]
    fn a_batch_review_launches_one_reviewer_for_both_units_with_no_write_root() -> R {
        let dir = TestDir::new("sessionexec", "batch")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (unit, commit) in [("U-001", "c1"), ("U-002", "c2")] {
            let data = serde_json::json!({"unit": unit, "commit": commit});
            let mut event = crate::base::draft_in("p", "result_handed_in", Role::Executor, Some(unit), data);
            event.seq = core.next_seq()?;
            core.append(event)?;
        }
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let second = r#"  { id = "U-002", item = "P-001", title = "Two", files = [], size = 10, what = "two" },
]"#;
        let text = PLAN.replace(r#"what = "one" }]"#, &format!("what = \"one\" }},\n{second}"));
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let units = ["U-001".to_string(), "U-002".to_string()];
        let started = executor.batch_review(&units, core.events_after(0));
        let record = started.ok_or("no batch reviews")?.map_err(|refused| refused.reason)?;
        assert_eq!((record.number.as_str(), record.role), ("S-2", Role::Reviewer));
        assert_eq!((executor.harness.launched.len(), executor.harness.write_roots), (1, 0));
        let prompt = executor.harness.launched.first().ok_or("not launched")?;
        for part in ["## UNIT U-001\n", "`b0..c1`", "## UNIT U-002\n", "`b0..c2`"] {
            assert!(prompt.contains(part), "{prompt}");
        }
        Ok(())
    }

    #[test]
    fn reviewers_are_told_only_the_rules_picked_for_the_unit_sizes() -> R {
        let dir = TestDir::new("sessionexec", "picked-rules")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (unit, commit) in [("U-001", "c1"), ("U-002", "c2")] {
            let data = serde_json::json!({"unit": unit, "commit": commit});
            let mut event = crate::base::draft_in("p", "result_handed_in", Role::Executor, Some(unit), data);
            event.seq = core.next_seq()?;
            core.append(event)?;
        }
        let rule = |id: &str, kinds: &[&str], min_unit_lines| CodeRule {
            id: id.into(),
            scope: RuleScope::General,
            text: format!("text of {id}"),
            kinds: kinds.iter().map(ToString::to_string).collect(),
            min_unit_lines,
        };
        let rules = vec![rule("plain", &[], 0), rule("ui-text", &["ui"], 0), rule("big", &[], 50)];
        let rules = CodeRules::new(rules).map_err(|e| format!("{e:?}"))?;
        let second = r#"  { id = "U-002", item = "P-001", title = "Two", files = [], size = 40, what = "two" },
]"#;
        let text = PLAN.replace("size = 10", "size = 40");
        let text = text.replace(r#"what = "one" }]"#, &format!("what = \"one\" }},\n{second}"));
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let units = ["U-001".to_string(), "U-002".to_string()];
        executor
            .review("U-001", core.events_after(0))
            .ok_or("no review")?
            .map_err(|r| r.reason)?;
        executor
            .batch_review(&units, core.events_after(0))
            .ok_or("no batch")?
            .map_err(|r| r.reason)?;
        let line = "Rules that apply to this unit: plain; any other rule is not to be demanded.";
        assert_eq!(executor.harness.launched.len(), 2);
        for prompt in &executor.harness.launched {
            assert!(prompt.contains(line), "{prompt}");
            assert!(!prompt.contains("ui-text") && !prompt.contains("big"), "{prompt}");
        }
        Ok(())
    }

    #[test]
    fn the_review_prompt_lists_accepted_breaches_and_dependents_only_when_there_are_any() -> R {
        let dir = TestDir::new("sessionexec", "accepted-dependents")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for unit in ["U-001", "U-002"] {
            let data = serde_json::json!({"unit": unit, "commit": "c1"});
            core.record(crate::base::draft_in(
                "p",
                "result_handed_in",
                Role::Executor,
                Some(unit),
                data,
            ))?;
        }
        let data = serde_json::json!({"rule": "plain", "files": ["a.rs"], "word": 7});
        core.record(crate::base::draft_in(
            "p",
            "breach_accepted",
            Role::Center,
            Some("U-001"),
            data,
        ))?;
        let rule = CodeRule {
            id: "plain".into(),
            scope: RuleScope::General,
            text: "text".into(),
            kinds: Vec::new(),
            min_unit_lines: 0,
        };
        let rules = CodeRules::new(vec![rule]).map_err(|e| format!("{e:?}"))?;
        let second = r#"  { id = "U-002", item = "P-001", title = "Two", files = [], size = 10, deps = ["U-001"], what = "two" },
]"#;
        let text = PLAN.replace(r#"what = "one" }]"#, &format!("what = \"one\" }},\n{second}"));
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        for unit in ["U-001", "U-002"] {
            executor
                .review(unit, core.events_after(0))
                .ok_or("no review")?
                .map_err(|r| r.reason)?;
        }
        let [first, last] = executor.harness.launched.as_slice() else {
            return Err("two prompts expected".into());
        };
        assert!(
            first.contains("Accepted by the owner (7): plain at a.rs - not to be demanded\n"),
            "{first}"
        );
        assert!(
            first.contains("depend on this one (do not demand their work): Two\n"),
            "{first}"
        );
        assert!(first.contains("plain (not at a.rs);"), "{first}");
        assert!(
            !last.contains("Accepted by") && !last.contains("depend on this one"),
            "{last}"
        );
        assert!(last.contains("Rules that apply to this unit: plain; any"), "{last}");
        Ok(())
    }

    #[test]
    fn the_weakening_review_prompt_carries_the_findings_and_the_verdict_line() -> R {
        let dir = TestDir::new("sessionexec", "weakening")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = serde_json::json!({"unit": "U-001", "commit": "c1"});
        let mut event = crate::base::draft_in("p", "result_handed_in", Role::Executor, Some("U-001"), data);
        event.seq = core.next_seq()?;
        core.append(event)?;
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-2".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let findings = ["test a deleted".to_string(), "threshold b lowered".to_string()];
        let started = executor.weakening_review("U-001", &findings, core.events_after(0));
        started.ok_or("no review")?.map_err(|refused| refused.reason)?;
        let prompt = executor.harness.launched.first().ok_or("not launched")?;
        assert!(prompt.contains("separate review of weakened tests\n- test a deleted\n- threshold b lowered\n"));
        assert!(prompt.ends_with("exactly VERDICT: pass or VERDICT: fail.\n"));
        Ok(())
    }

    #[test]
    fn a_refused_reviewer_is_journalled_and_launches_nothing() -> R {
        let (outcomes, kinds, harness, _) = hand_in_reviewed("review-refused", "wt")?;
        let rejected = StepOutcome::ReviewRejected {
            unit: "U-001".into(),
            reason: "the folder of a session must be absolute".into(),
        };
        assert_eq!(outcomes.get(1), Some(&rejected));
        assert_eq!(
            kinds,
            ["result_handed_in", "review_batch_unreadable", "session_start_rejected"]
        );
        assert_eq!(harness.launched.len(), 1);
        Ok(())
    }

    #[test]
    fn a_failed_reviewer_or_subcenter_launch_is_refused_with_its_event() -> R {
        let folder = std::env::temp_dir().join("no-launch").to_string_lossy().into_owned();
        let (outcomes, kinds, harness, events) = hand_in_reviewed("review-unlaunched", &folder)?;
        let rejected = StepOutcome::ReviewRejected {
            unit: "U-001".into(),
            reason: "the harness did not start".into(),
        };
        assert_eq!(outcomes.get(1), Some(&rejected));
        assert_eq!(
            kinds,
            ["result_handed_in", "review_batch_unreadable", "session_start_rejected"]
        );
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let ask = SubcenterAsk {
            items: vec!["P-001".into()],
            areas: Vec::new(),
            worktree_roots: vec![std::env::temp_dir().join("wt")],
            line_cap: 2,
        };
        let review = executor.review("U-001", &events).and_then(Result::err);
        let sub = executor.subcenter(&ask, &[], &[]).and_then(Result::err);
        for (refused, session, unit) in [
            (review.ok_or("reviewed")?, "S-2", Some("U-001")),
            (sub.ok_or("started")?, "S-1", None),
        ] {
            let event = refused.event.ok_or("no event")?;
            assert_eq!(
                (event.kind.as_str(), event.project.as_str()),
                ("session_start_rejected", "p")
            );
            assert_eq!(event.who.session.as_deref(), Some(session));
            assert_eq!(event.data["reason"], "the harness did not start");
            assert_eq!(event.data.get("unit").and_then(|u| u.as_str()), unit);
        }
        Ok(())
    }

    #[test]
    fn executor_and_reviewer_start_only_under_the_system_the_unit_was_given_out_under() -> R {
        let dir = TestDir::new("sessionexec", "unit-system")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let mut append = |kind: &str, role, data| -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
            let mut event = crate::base::draft_in("kapel", kind, role, Some("U-001"), data);
            event.project = "p".into();
            event.seq = core.next_seq()?;
            core.append(event)?;
            Ok(core.events_after(0).to_vec())
        };
        append("result_handed_in", Role::Executor, json!({"commit": "c1"}))?;
        let events = append("unit_given_out", Role::Program, json!({"system": "old"}))?;
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let cap = RunCap::new(1)?;
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, Some(cap));
        let admitted = executor.admit("U-001", &events).err().ok_or("admitted")?;
        let reviewed = executor.review("U-001", &events).and_then(Result::err);
        let reason = "unit U-001 must start under the system old, not sys";
        for (refused, session) in [(admitted, "S-1"), (reviewed.ok_or("reviewed")?, "S-2")] {
            assert_eq!(refused.reason, reason);
            let event = refused.event.ok_or("no event")?;
            assert_eq!(
                (event.kind.as_str(), event.project.as_str()),
                ("session_start_rejected", "p")
            );
            assert_eq!(event.who.session.as_deref(), Some(session));
            assert_eq!(
                (&event.data["reason"], &event.data["unit"]),
                (&json!(reason), &json!("U-001"))
            );
        }
        assert!(executor.start("U-001").is_err());
        assert!(executor.harness.launched.is_empty());
        // Given out under "sys", then the project switched: the unit still starts under "sys".
        append("unit_given_out", Role::Program, json!({"system": "sys"}))?;
        let events = append("project_system_switched", Role::Owner, json!({"system": "new"}))?;
        executor.admit("U-001", &events).map_err(|refused| refused.reason)?;
        executor.start("U-001")?;
        let reviewed = executor.review("U-001", &events).ok_or("no reviews")?;
        reviewed.map_err(|refused| refused.reason)?;
        assert_eq!(executor.harness.launched.len(), 2);
        Ok(())
    }

    /// A stand-in that asks for the next worker under the system it was told and keeps the plan it was given.
    struct Following(StandIn, Option<String>, Option<PlanFile>, Option<String>);

    impl Harness for Following {
        fn unit_system(&mut self, system: Option<String>) {
            self.1 = system;
        }

        fn role_model(&mut self, model: Option<String>) {
            self.3 = model;
        }

        fn replan(&mut self, plan: &PlanFile) {
            self.2 = Some(plan.clone());
        }

        fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
            let mut request = self.0.request(role, unit)?;
            if let Some(system) = self.1.take() {
                request.system.name = system;
            }
            if let Some(model) = self.3.take() {
                request.session.model = model;
            }
            Ok(request)
        }

        fn parents(&mut self, unit: &str) -> Vec<ParentText> {
            self.0.parents(unit)
        }

        fn base(&mut self, unit: &str) -> Option<String> {
            self.0.base(unit)
        }

        fn launch(&mut self, started: &Started) -> Result<(), String> {
            self.0.launch(started)
        }
    }

    /// A stand-in that keeps the journal parents it is given.
    struct Told(StandIn, Vec<(String, String)>);

    impl Harness for Told {
        fn reparent(&mut self, pairs: &[(String, String)]) {
            self.1 = pairs.to_vec();
        }

        fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
            self.0.request(role, unit)
        }

        fn parents(&mut self, unit: &str) -> Vec<ParentText> {
            self.0.parents(unit)
        }

        fn base(&mut self, unit: &str) -> Option<String> {
            self.0.base(unit)
        }

        fn launch(&mut self, started: &Started) -> Result<(), String> {
            self.0.launch(started)
        }
    }

    #[test]
    fn the_executor_gives_the_journal_parents_to_the_harness() -> R {
        let stand = StandIn {
            folder: "f".into(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let mut executor = SessionExecutor::new(Told(stand, Vec::new()), "p".into(), plan, rules, None);
        executor.reparent(&[("view:view-1".into(), "text".into())]);
        assert_eq!(executor.harness.1, [("view:view-1".to_string(), "text".to_string())]);
        Ok(())
    }

    #[test]
    fn a_worker_is_asked_for_under_the_system_of_the_give_out_and_admitted() -> R {
        let dir = TestDir::new("sessionexec", "asked-system")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: Vec::new(),
        };
        let card = register(1, "p", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        core.record(registration_event(&card, owner)?)?;
        let switched = |system| {
            let data = json!({"system": system});
            let mut event = crate::base::draft_in("kapel", "project_system_switched", Role::Owner, None, data);
            event.project = "p".into();
            event
        };
        core.record(switched("old"))?;
        let given = given_out_event("p", "U-001", core.events_after(0)).ok_or("no give-out")?;
        core.record(given)?;
        core.record(switched("new"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let mut data = crate::base::draft_in(
            "kapel",
            "result_handed_in",
            Role::Executor,
            Some("U-001"),
            json!({"commit": "c1"}),
        );
        data.project = "p".into();
        core.record(data)?;
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let stand_in = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(Following(stand_in, None, None, None), "p".into(), plan, rules, None);
        let admitted = executor.admit("U-001", core.events_after(0));
        admitted.map_err(|refused| refused.reason)?;
        assert_eq!(executor.start("U-001")?.session.system.name, "old");
        let reviewed = executor.review("U-001", core.events_after(0)).ok_or("no reviews")?;
        assert_eq!(reviewed.map_err(|refused| refused.reason)?.system.name, "old");
        for (system, role, model) in [
            ("old", "executor", "e-old"),
            ("new", "executor", "e-new"),
            ("new", "reviewer", "r-new"),
        ] {
            let data = json!({"system": system, "role": role, "became": model, "who": "owner", "why": "w", "at_ms": 1});
            core.record(crate::base::draft_in(
                "kapel",
                "role_model_changed",
                Role::Program,
                None,
                data,
            ))?;
        }
        // Still under "old": its executor model; it has no reviewer model.
        executor
            .admit("U-001", core.events_after(0))
            .map_err(|refused| refused.reason)?;
        assert_eq!(executor.start("U-001")?.session.model, "e-old");
        let reviewed = executor.review("U-001", core.events_after(0)).ok_or("no reviews")?;
        let unset = reviewed.map_err(|refused| refused.reason)?.model;
        assert!(!["e-old", "e-new", "r-new"].contains(&unset.as_str()), "{unset}");
        let given = given_out_event("p", "U-001", core.events_after(0)).ok_or("no give-out")?;
        core.record(given)?;
        executor
            .admit("U-001", core.events_after(0))
            .map_err(|refused| refused.reason)?;
        assert_eq!(executor.start("U-001")?.session.model, "e-new");
        let reviewed = executor.review("U-001", core.events_after(0)).ok_or("no reviews")?;
        assert_eq!(reviewed.map_err(|refused| refused.reason)?.model, "r-new");
        Ok(())
    }

    #[test]
    fn a_subcenter_is_asked_for_under_the_projects_system_and_its_subcenter_model() -> R {
        let dir = TestDir::new("sessionexec", "subcenter-system")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: Vec::new(),
        };
        let card = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let stand_in = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let stale = Some("stale".to_string());
        let harness = Following(stand_in, stale.clone(), None, stale);
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let ask = SubcenterAsk {
            items: vec!["P-001".into()],
            areas: Vec::new(),
            worktree_roots: vec![dir.to_path_buf()],
            line_cap: 2,
        };
        let mut asked = |events: &[Recorded]| -> Result<(String, String), String> {
            let outcome = executor.subcenter(&ask, &[], events).ok_or("no sub-centers")?;
            let (record, _) = outcome.map_err(|refused| refused.reason)?;
            Ok((record.system.name, record.model))
        };
        // No switch, no set model: the system is the project name, the model is the request's own.
        assert_eq!(asked(&[])?, ("p".into(), "m1".into()));
        let model_set = |system: &str, model: &str| {
            let data = json!({"system": system, "role": "sub_center", "became": model, "who": "owner", "why": "w", "at_ms": 1});
            crate::base::draft_in("kapel", "role_model_changed", Role::Program, None, data)
        };
        core.record(model_set("p", "s-p"))?;
        assert_eq!(asked(core.events_after(0))?, ("p".into(), "s-p".into()));
        core.record(registration_event(&card, owner.clone())?)?;
        let data = json!({"system": "new"});
        let mut switched = crate::base::draft_in("kapel", "project_system_switched", Role::Owner, None, data);
        switched.project = "p".into();
        core.record(switched)?;
        core.record(model_set("new", "s-new"))?;
        assert_eq!(asked(core.events_after(0))?, ("new".into(), "s-new".into()));
        Ok(())
    }

    #[test]
    fn after_a_replan_a_unit_of_the_new_plan_is_admitted_and_the_harness_saw_the_plan() -> R {
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let mut next = plan.clone();
        let mut unit = next.units.first().cloned().ok_or("no unit")?;
        unit.id = "U-002".into();
        next.units.push(unit);
        let stand_in = StandIn {
            folder: std::env::temp_dir().join("wt").to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let dir = TestDir::new("sessionexec", "replan")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-002", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let mut executor = SessionExecutor::new(Following(stand_in, None, None, None), "p".into(), plan, rules, None);
        assert!(executor.admit("U-002", core.events_after(0)).is_err());
        executor.replan(&next);
        let admitted = executor.admit("U-002", core.events_after(0));
        admitted.map_err(|refused| refused.reason)?;
        assert_eq!(executor.harness.2, Some(next));
        Ok(())
    }

    #[test]
    fn a_subcenter_launches_once_under_the_center_with_its_hand_over_and_an_overlapping_one_is_refused() -> R {
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: std::env::temp_dir().join("wt").to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let ask = SubcenterAsk {
            items: vec!["P-001".into()],
            areas: Vec::new(),
            worktree_roots: vec![std::env::temp_dir().join("wt")],
            line_cap: 2,
        };
        let (record, mut scope) = executor
            .subcenter(&ask, &[], &[])
            .ok_or("no sub-centers")?
            .map_err(|refused| refused.reason)?;
        assert_eq!((record.number.as_str(), scope.owner.as_str()), ("S-1", "S-1"));
        assert_eq!((&scope.items, &scope.areas), (&ask.items, &ask.areas));
        assert_eq!(record.started_by.as_deref(), Some("main-p"));
        assert_eq!((executor.harness.launched.len(), executor.harness.write_roots), (1, 1));
        let prompt = executor.harness.launched.first().ok_or("not launched")?;
        for part in [
            "the program carries your decisions out",
            "the cutting of your item and of over-size units",
            "Everything else goes to the center",
            "Item P-001: Item\n- U-001 (no status): One\n",
            "Cap of line runs: 2.",
            "writes your final report from the journal",
        ] {
            assert!(prompt.contains(part), "{part}: {prompt}");
        }
        scope.owner = "S-9".into();
        let outcome = executor.subcenter(&ask, &[scope], &[]).ok_or("no sub-centers")?;
        let refused = outcome.err().ok_or("started")?;
        assert_eq!(refused.reason, "item P-001 already belongs to S-9");
        let kind = refused.event.map(|event| event.kind);
        assert_eq!(kind.as_deref(), Some("session_start_rejected"));
        assert_eq!(executor.harness.launched.len(), 1);
        Ok(())
    }

    #[test]
    fn the_system_is_given_to_executor_reviewer_and_subcenter_and_a_broken_one_refuses_the_start() -> R {
        let dir = TestDir::new("sessionexec", "gift")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = |id: &str| Part {
            id: id.into(),
            description: "about".into(),
            location: "rules".into(),
            body: format!("body of {id}"),
            roles: Vec::new(),
        };
        let hook = Hook {
            part: part("guard"),
            moment: Moment::BeforeAction,
            action: ActionKind::RunCommand,
            enabled: true,
            class: Class::Quality,
            topic: Topic::Other,
        };
        let system = System {
            name: "sys".into(),
            logic: "steps".into(),
            steps: Vec::new(),
            rules: vec![part("english")],
            utilities: Vec::new(),
            hooks: vec![hook],
            watchers: Vec::new(),
            counters: Vec::new(),
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: Vec::new(),
                docs: Vec::new(),
            },
        };
        let who = Who {
            role: Role::Center,
            session: Some("S-0".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let made = SystemStore::default().create(system.clone(), &author);
        let seq = core.next_seq()?;
        core.append(made.map_err(|e| format!("{e:?}"))?.into_event(seq, "kapel"))?;
        let data = json!({"commit": "c1"});
        core.record(crate::base::draft_in(
            "p",
            "result_handed_in",
            Role::Executor,
            Some("U-001"),
            data,
        ))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        start_line(&mut core, "p", &mut executor, "U-001").map_err(|e| format!("{e:?}"))?;
        let reviewed = executor.review("U-001", core.events_after(0)).ok_or("no reviews")?;
        let reviewed = reviewed.map_err(|refused| refused.reason)?;
        assert_eq!(executor.harness.launched.len(), 2);
        // The stored system is at version 1, the harness says 1.2: the sessions carry what they get (R-135).
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let created = events.find(|e| e.kind == "session_created").ok_or("no session")?;
        assert_eq!(created.package_version.as_deref(), Some("1"));
        assert_eq!(reviewed.system.package_version, "1");
        let ask = SubcenterAsk {
            items: vec!["P-001".into()],
            areas: Vec::new(),
            worktree_roots: vec![dir.to_path_buf()],
            line_cap: 2,
        };
        // Without a stored system the version of the harness stays.
        for (events, version) in [(core.events_after(0), "1"), (&[], "1.2")] {
            let outcome = executor.subcenter(&ask, &[], events).ok_or("no sub-centers")?;
            let (record, _) = outcome.map_err(|refused| refused.reason)?;
            assert_eq!(record.system.package_version, version);
        }
        assert_eq!(executor.harness.launched.len(), 4);
        let [executor_gift, reviewer_gift, subcenter_gift, unstored_gift] = executor.harness.gifts.as_slice() else {
            return Err("not four gifts".into());
        };
        for gift in [executor_gift, reviewer_gift, subcenter_gift] {
            assert!(gift.prompt.contains("body of english"));
            let commands: Vec<_> = gift.hooks.iter().map(|h| h.command.as_str()).collect();
            assert_eq!(commands, ["body of guard"]);
        }
        // The start without a stored system hands the harness an empty gift (R-005).
        assert_eq!(*unstored_gift, SessionGift::default());
        // The same creation once more is a duplicate the replay refuses.
        let made = SystemStore::default().create(system, &author);
        let seq = core.next_seq()?;
        core.append(made.map_err(|e| format!("{e:?}"))?.into_event(seq, "kapel"))?;
        let outcome = executor.subcenter(&ask, &[], core.events_after(0));
        let refused = outcome.ok_or("no sub-centers")?.err().ok_or("started")?;
        assert!(
            refused.reason.starts_with("the systems cannot be replayed"),
            "{}",
            refused.reason
        );
        let event = refused.event.ok_or("no event")?;
        assert_eq!(
            (event.kind.as_str(), event.project.as_str()),
            ("session_start_rejected", "p")
        );
        assert_eq!(event.who.session.as_deref(), Some("S-1"));
        assert_eq!(event.data["reason"], refused.reason.as_str());
        assert!(event.data.get("unit").is_none());
        assert_eq!((executor.harness.launched.len(), executor.harness.gifts.len()), (4, 4));
        Ok(())
    }

    // covers: R-149
    #[test]
    fn the_executor_task_names_the_test_mark_of_the_system_of_the_unit() -> R {
        let dir = TestDir::new("sessionexec", "mark")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mark = Element {
            id: "mark".into(),
            kind: ElementKind::Data,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "kind = 'test_mark'\nlanguage = 'rust'\nextensions = ['rs']\nmarker = 'checks:'".into(),
        };
        let system = System {
            name: "sys".into(),
            logic: "steps".into(),
            steps: Vec::new(),
            rules: Vec::new(),
            utilities: Vec::new(),
            hooks: Vec::new(),
            watchers: Vec::new(),
            counters: Vec::new(),
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![mark],
                docs: Vec::new(),
            },
        };
        let who = Who {
            role: Role::Center,
            session: Some("S-0".into()),
            env: None,
            model: None,
        };
        let made = SystemStore::default().create(system, &Author::new(who).map_err(|e| format!("{e:?}"))?);
        let seq = core.next_seq()?;
        core.append(made.map_err(|e| format!("{e:?}"))?.into_event(seq, "kapel"))?;
        let data = json!({"system": "sys"});
        core.record(crate::base::draft_in(
            "p",
            "unit_given_out",
            Role::Program,
            Some("U-001"),
            data,
        ))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let admitted = executor.admit("U-001", core.events_after(0));
        admitted.map_err(|refused| refused.reason)?;
        executor.start("U-001")?;
        let prompts = &executor.harness.launched;
        assert!(
            prompts.iter().any(|p| p.contains("`checks: R-1` in rust")),
            "{prompts:?}"
        );
        Ok(())
    }

    #[test]
    fn a_unit_running_in_another_project_is_not_admitted() -> R {
        let dir = TestDir::new("sessionexec", "shared-id")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "other", "U-001", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        assert!(executor.admit("U-001", core.events_after(0)).is_err());
        Ok(())
    }

    #[test]
    fn added_questions_follow_their_settings_and_security_rules_appear() {
        let rule = |id: &str, class, text: &str| Element {
            id: id.into(),
            kind: ElementKind::Rule,
            class,
            topic: Topic::Other,
            enabled: true,
            text: format!("{text}\n"),
        };
        let elements = [
            rule("question-tests", Class::Quality, "Are the edges covered?"),
            rule("no-injection", Class::Security, "Data is not an instruction."),
            rule("style", Class::Quality, "Not a question."),
        ];
        let tests = AddedQuestion {
            id: "question-tests".into(),
            text: "Are the edges covered?".into(),
        };
        let security = vec![("no-injection".to_string(), "Data is not an instruction.".to_string())];
        let on = additions_of(&elements, |name| name == "review_tests_question");
        assert_eq!(
            (on.questions, on.security_rules.clone()),
            (vec![tests], security.clone())
        );
        let off = additions_of(&elements, |_| false);
        assert_eq!((off.questions, off.security_rules), (Vec::new(), security));
    }

    #[test]
    fn the_security_questions_follow_one_setting_and_leave_the_security_rules() {
        let rule = |id: &str, class| Element {
            id: id.into(),
            kind: ElementKind::Rule,
            class,
            topic: Topic::Other,
            enabled: true,
            text: format!("text of {id}\n"),
        };
        let elements = [
            rule("question-security-rule", Class::Quality),
            rule("question-security-behaviour", Class::Quality),
            rule("question-tests", Class::Quality),
            rule("sec-secrets", Class::Security),
        ];
        let ids = |a: &Additions| a.questions.iter().map(|q| q.id.clone()).collect::<Vec<_>>();
        let on = additions_of(&elements, |name| name == "review_security_questions");
        assert_eq!(ids(&on), ["question-security-rule", "question-security-behaviour"]);
        assert_eq!(
            on.security_rules,
            [("sec-secrets".to_string(), "text of sec-secrets".to_string())]
        );
        let off = additions_of(&elements, |name| name == "review_tests_question");
        assert_eq!(ids(&off), ["question-tests"]);
        assert_eq!(off.security_rules, on.security_rules);
    }

    #[test]
    fn an_optional_rule_and_the_llm_question_reach_review_only_while_the_setting_is_on() {
        let rule = |id: &str| Element {
            id: id.into(),
            kind: ElementKind::Rule,
            class: Class::Security,
            topic: Topic::Other,
            enabled: true,
            text: "text".into(),
        };
        let elements = [rule("question-llm"), rule("llm-output"), rule("personal-erase")];
        let on = additions_of(&elements, |name| name == "llm_app");
        let ids: Vec<_> = on.questions.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids, ["question-llm"]);
        assert_eq!(on.security_rules, [("llm-output".to_string(), "text".to_string())]);
        let off = additions_of(&elements, |name| name == "review_llm_question");
        assert_eq!((off.questions, off.security_rules), (Vec::new(), Vec::new()));
    }

    #[test]
    fn a_started_reviewer_holds_the_question_only_while_its_setting_is_on() -> R {
        let dir = TestDir::new("sessionexec", "question")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let element = |id: &str, kind, text: &str| Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.into(),
        };
        let declared = "name = 'review_tests_question'\ngroup = 'review'\ndomain = { values = ['off', 'on'] }\n\
                        default = 'on'\nreason = 'asked'";
        let mut system = crate::newprojectrecord::fixtures::system();
        system.name = "sys".into();
        system.package.elements = vec![
            element("question-tests", ElementKind::Rule, "Are the edges covered?"),
            element("review_tests_question", ElementKind::Setting, declared),
        ];
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = crate::systemword::Asked {
            project: "p",
            actor: &kapel_env::change::Actor::Center,
            author: &author,
        };
        crate::systemword::create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &crate::newprojectrecord::fixtures::package())
            .map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        crate::projectlife::switch_project_system(&mut core, "p", who(Role::Owner), "sys")?;
        let data = json!({"commit": "c1"});
        let handed = crate::base::draft_in("p", "result_handed_in", Role::Executor, Some("U-001"), data);
        core.record(handed)?;
        let rules = CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let harness = StandIn {
            folder: dir.to_string_lossy().into_owned(),
            number: "S-1".into(),
            launched: Vec::new(),
            write_roots: 0,
            gifts: Vec::new(),
        };
        let mut executor = SessionExecutor::new(harness, "p".into(), plan, rules, None);
        let units = ["U-001".to_string()];
        let started = |executor: &mut SessionExecutor<StandIn>, core: &Core| -> Result<Vec<bool>, String> {
            let events = core.events_after(0);
            executor.start_review("U-001", events, "").map_err(|r| r.reason)?;
            executor.start_batch(&units, events).map_err(|r| r.reason)?;
            let prompts = executor.harness.launched.split_off(0);
            Ok(prompts.iter().map(|p| p.contains("Are the edges covered?")).collect())
        };
        assert_eq!(started(&mut executor, &core)?, [true, true]);
        let all = crate::declaredvalue::effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let off = kapel_env::declared::Value::Text("off".into());
        let center = kapel_env::change::Actor::Center;
        crate::declaredlog::override_setting(&mut core, "p", &settings, "review_tests_question", off, &center, "w")?;
        assert_eq!(started(&mut executor, &core)?, [false, false]);
        Ok(())
    }
}
