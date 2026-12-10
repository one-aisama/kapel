//! Worker start checks with a journalled refusal; executor start with its starting prompt (R-095, R-015, R-005, R-016).

use crate::assigned::{TaskRefusal, given_out};
use crate::folderrule::RootInFolder;
use crate::params::{Permissions, SystemRef};
use crate::record::{NewSession, SessionError, SessionRecord};
use crate::runcap::{CapReached, RunCap, ZeroCap};
use crate::scope::Overlap;
use crate::startset::{StartItem, check_start_set};
use crate::stream::{NewEvent, new_event};
use crate::workerinput::{InputError, WorkerInput, check_worker_input};
use kapel_env::codeprompt::prompt_section_for;
use kapel_env::coderules::CodeRules;
use kapel_env::datadecl::TestMarkSpec;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{PlanFile, Unit, asked_requirements};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What is asked for at the start of a worker.
#[derive(Debug, Clone)]
pub struct WorkerRequest {
    pub session: NewSession,
    pub system: SystemRef,
    pub number: String,
    pub inputs: Vec<WorkerInput>,
    pub items: Vec<StartItem>,
}

/// A worker start that passed every check.
#[derive(Debug)]
pub struct Started {
    pub record: SessionRecord,
    pub prompt: String,
    /// What `decide_guarded` gets as the write roots of the session.
    pub write_roots: Vec<PathBuf>,
}

/// Why a start is refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StartError {
    #[error(transparent)]
    Record(SessionError),
    #[error("the start does not take the role {}", .0.label())]
    WrongRole(Role),
    #[error("start input refused: {}", input_reason(.0))]
    Input(InputError),
    #[error(
        "start items outside the project's system: {}",
        .0.iter().map(|i| item_name(*i)).collect::<Vec<_>>().join(", ")
    )]
    Foreign(Vec<StartItem>),
    #[error("the folder of a session must be absolute")]
    RelativeFolder,
    #[error("permissions {0:?} write without a permission request, past the write guard")]
    UnguardedPermissions(Permissions),
    #[error(transparent)]
    Task(TaskRefusal),
    #[error(transparent)]
    Cap(CapReached),
    #[error("unit {0} or its item is not in the plan")]
    UnknownUnit(String),
    #[error("a batch review needs at least one unit")]
    EmptyBatch,
    #[error("the parent texts do not match the parents of plan item {item}: expected [{}], got [{}]", .expected.join(", "), .got.join(", "))]
    ParentTexts {
        item: String,
        expected: Vec<String>,
        got: Vec<String>,
    },
    #[error("plan item {0} has no parents")]
    NoParents(String),
    #[error("a sub-center must be started by the center's session")]
    NoStarter,
    #[error("worktree root is not absolute: {0}")]
    RelativeRoot(PathBuf),
    #[error(transparent)]
    RootInFolder(RootInFolder),
    #[error("the scope owner {0} is not the new session")]
    OwnerMismatch(String),
    #[error(transparent)]
    Scope(Overlap),
    #[error(transparent)]
    ZeroCap(ZeroCap),
}

/// A refused input in plain words.
fn input_reason(error: &InputError) -> String {
    match error {
        InputError::MissingTask => "the task is missing".to_string(),
        InputError::Foreign(inputs) => {
            let names: Vec<&str> = inputs.iter().map(|i| input_name(*i)).collect();
            format!("a worker must not get {}", names.join(", "))
        }
    }
}

/// A start input in plain words.
fn input_name(input: WorkerInput) -> &'static str {
    match input {
        WorkerInput::Task => "the task",
        WorkerInput::OwnerLatestMessage => "the owner's latest message",
        WorkerInput::OwnerConversation => "the owner's conversation",
        WorkerInput::SpawnerLatestMessage => "the spawner's latest message",
    }
}

/// A start item in plain words.
fn item_name(item: StartItem) -> &'static str {
    match item {
        StartItem::Rules => "the rules",
        StartItem::Plan => "the plan",
        StartItem::Permissions => "the permissions",
        StartItem::Hooks => "the hooks",
        StartItem::RoleTools => "the role tools",
        StartItem::OwnerPersonalFile => "the owner's personal file",
        StartItem::HarnessMemory => "the harness memory",
    }
}

/// A refused start and its journal event; no event only when the record itself is invalid.
#[derive(Debug, PartialEq)]
pub struct Refused {
    pub error: StartError,
    pub event: Option<NewEvent>,
}

/// The start of an executor on a given-out unit. `line_cap` is the cap of a sub-center whose line
/// this start opens; it is counted last, so a refused start never counts.
pub fn start_executor(
    req: WorkerRequest,
    project: &str,
    unit_id: &str,
    plan: &PlanFile,
    statuses: &HashMap<String, UnitStatus>,
    rules: &CodeRules,
    line_cap: Option<&mut RunCap>,
) -> Result<Started, Box<Refused>> {
    start_executor_marked(req, project, unit_id, plan, statuses, (rules, &[]), line_cap)
}

/// [`start_executor`] whose task names the test marks the project's system declares (R-149).
pub fn start_executor_marked(
    req: WorkerRequest,
    project: &str,
    unit_id: &str,
    plan: &PlanFile,
    statuses: &HashMap<String, UnitStatus>,
    (rules, marks): (&CodeRules, &[TestMarkSpec]),
    line_cap: Option<&mut RunCap>,
) -> Result<Started, Box<Refused>> {
    let record = admit(req, Role::Executor, project, unit_id)?;
    let checked = given_out(plan, statuses, unit_id)
        .map_err(StartError::Task)
        .and_then(|unit| {
            if let Some(cap) = line_cap {
                cap.start_line().map_err(StartError::Cap)?;
            }
            Ok(unit)
        });
    match checked {
        Ok(unit) => Ok(Started {
            prompt: prompt(plan, unit, rules, marks),
            write_roots: vec![PathBuf::from(&record.folder)],
            record,
        }),
        Err(error) => Err(refused(&record, project, Some(unit_id), error)),
    }
}

/// How an executor hands in: the program reads the unit folder at the end of its turn (R-015, R-058).
const HAND_IN: &str = "## Hand-in\n\n\
Work in the current folder. When the check of the unit passes, commit all the work on the current branch; \
do not create or switch branches. Leave the working tree clean, then end the turn. \
A test with skeleton in its file or test name is a placeholder; when your unit builds real behaviour it checked, \
delete it and add a real test in the same change. \
A new dependency is added to the project's declared list (pyproject.toml, requirements*.txt, package.json and its \
lock file); the gate prepare installs it, and you never install packages yourself. \
The program reads the commit itself, so you do not need to report a hash. \
If the owner's view needed for the unit is unclear or not described, do not guess; \
end the turn with a final text whose first line is UNCLEAR: followed by the question.";

/// The line naming the requirement ids among the parents of the unit's plan item, with the test mark the gate
/// reads (R-149); nothing when there are none.
fn requirements_line(plan: &PlanFile, unit: &Unit, marks: &[TestMarkSpec]) -> String {
    let is_requirement = |id: &&String| {
        let number = id.strip_prefix("R-").unwrap_or("");
        !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    };
    let asked = asked_requirements(plan, &unit.id);
    let ids: Vec<&str> = asked.ids.iter().filter(is_requirement).map(String::as_str).collect();
    if ids.is_empty() {
        return String::new();
    }
    let ids = ids.join(", ");
    let forms = mark_forms(unit, marks, &ids);
    let (rule, whose) = if asked.own {
        ("name every one of them whose Check is a test", "of them")
    } else {
        (
            "name at least one of them whose Check is a test, and name every one of them that the unit's tests check (those your tests check)",
            "of those your tests check",
        )
    };
    format!(
        "\nRequirements: {ids} (docs of the project). The unit's tests must {rule}: the commit of \
this unit must add, in a test file, a comment line of exactly this form next to the test the unit adds or changes, \
with the ids {whose}: {forms}. \
A mark that is already in the file does not count, so add the line again."
    )
}

/// The mark lines of the languages of the unit's files, of every declared mark when none of them fits;
/// the usual `covers:` lines when the system declares no mark.
fn mark_forms(unit: &Unit, marks: &[TestMarkSpec], ids: &str) -> String {
    if marks.is_empty() {
        return format!("`# covers: {ids}` in Python, `// covers: {ids}` in Rust and TypeScript");
    }
    let fits = |mark: &&TestMarkSpec| {
        let mut extensions = unit.files.iter().filter_map(|f| f.rsplit_once('.'));
        extensions.any(|(_, ext)| mark.extensions.iter().any(|x| x == ext))
    };
    let mut chosen: Vec<&TestMarkSpec> = marks.iter().filter(fits).collect();
    if chosen.is_empty() {
        chosen = marks.iter().collect();
    }
    let form = |mark: &&TestMarkSpec| format!("`{} {ids}` in {} (after its comment sign)", mark.marker, mark.language);
    chosen.iter().map(form).collect::<Vec<_>>().join(", ")
}

/// The starting prompt of an executor: its unit, how to hand in, then the code rules of the project, if any.
fn prompt(plan: &PlanFile, unit: &Unit, rules: &CodeRules, marks: &[TestMarkSpec]) -> String {
    let mut text = format!(
        "Unit {}: {}\n{}\nFiles: {}\nCheck: {}{}\n\n{HAND_IN}",
        unit.id,
        unit.title,
        unit.what,
        unit.files.join(", "),
        unit.check,
        requirements_line(plan, unit, marks)
    );
    if let Some(section) = prompt_section_for(rules, unit.size) {
        text.push_str("\n\n");
        text.push_str(&section);
    }
    text
}

/// The record of an agent's worker start that passed the checks of the request, for a start of `role`.
pub(crate) fn admit(
    req: WorkerRequest,
    role: Role,
    project: &str,
    unit_id: &str,
) -> Result<SessionRecord, Box<Refused>> {
    admit_by(req, role, project, unit_id, check_guarded)
}

/// [`admit`] with the check of the record that the kind of start asks for.
pub(crate) fn admit_by(
    req: WorkerRequest,
    role: Role,
    project: &str,
    unit_id: &str,
    check: fn(&SessionRecord) -> Result<(), StartError>,
) -> Result<SessionRecord, Box<Refused>> {
    let record = SessionRecord::new(req.session, req.system, req.number).map_err(|e| {
        let error = StartError::Record(e);
        Box::new(Refused { error, event: None })
    })?;
    let checked = if record.role != role {
        Err(StartError::WrongRole(record.role))
    } else {
        check_worker_input(record.role, &req.inputs)
            .map_err(StartError::Input)
            .and_then(|()| check_start_set(record.role, &req.items).map_err(StartError::Foreign))
            .and_then(|()| check(&record))
    };
    match checked {
        Ok(()) => Ok(record),
        Err(error) => Err(refused(&record, project, Some(unit_id), error)),
    }
}

/// The write guard reads writes against an absolute folder (R-016).
pub(crate) fn check_folder(record: &SessionRecord) -> Result<(), StartError> {
    if !Path::new(&record.folder).is_absolute() && !is_windows_drive_path(&record.folder) {
        return Err(StartError::RelativeFolder);
    }
    Ok(())
}

/// An agent's start: an absolute folder, and permissions under which a write asks for permission (R-016).
pub(crate) fn check_guarded(record: &SessionRecord) -> Result<(), StartError> {
    check_folder(record)?;
    match record.permissions {
        Permissions::Default | Permissions::Plan => Ok(()),
        p @ (Permissions::AcceptEdits | Permissions::Bypass) => Err(StartError::UnguardedPermissions(p)),
    }
}

/// A drive path of a Windows device, such as `C:/dir`: absolute there, whatever system the core runs on.
fn is_windows_drive_path(folder: &str) -> bool {
    matches!(folder.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

/// A refusal of a start with a valid record, with its `session_start_rejected` event.
pub(crate) fn refused(record: &SessionRecord, project: &str, unit_id: Option<&str>, error: StartError) -> Box<Refused> {
    let mut data = json!({"reason": error.to_string()});
    if let Some(unit) = unit_id {
        data["unit"] = unit.into();
    }
    let event = Some(new_event(record, project, "session_start_rejected", data));
    Box::new(Refused { error, event })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::params::Effort;
    use kapel_env::coderules::{CodeRule, RuleScope};
    use kapel_plan::parse_plan;

    const PLAN: &str = r#"
wave = 1
unit = [
  { id = "U-001", item = "P-001", title = "One", files = ["a.rs", "b.rs"], size = 10, check = "run it", what = "do one" },
]
"#;
    const TASK: &str = "Unit U-001: One\ndo one\nFiles: a.rs, b.rs\nCheck: run it\n\n## Hand-in\n\n\
Work in the current folder. When the check of the unit passes, commit all the work on the current branch; \
do not create or switch branches. Leave the working tree clean, then end the turn. \
A test with skeleton in its file or test name is a placeholder; when your unit builds real behaviour it checked, \
delete it and add a real test in the same change. \
A new dependency is added to the project's declared list (pyproject.toml, requirements*.txt, package.json and its \
lock file); the gate prepare installs it, and you never install packages yourself. \
The program reads the commit itself, so you do not need to report a hash. \
If the owner's view needed for the unit is unclear or not described, do not guess; \
end the turn with a final text whose first line is UNCLEAR: followed by the question.";

    fn rules(ids: &[&str]) -> CodeRules {
        let rule = |id: &&str| CodeRule {
            id: id.to_string(),
            scope: RuleScope::General,
            text: format!("text of {id}"),
            kinds: vec![],
            min_unit_lines: 0,
        };
        CodeRules::new(ids.iter().map(rule).collect()).expect("valid rules")
    }

    fn start(
        req: WorkerRequest,
        unit: &str,
        rules: &CodeRules,
        cap: Option<&mut RunCap>,
    ) -> Result<Started, Box<Refused>> {
        let plan = parse_plan(PLAN).expect("plan");
        let statuses = HashMap::from([(unit.to_string(), UnitStatus::Running)]);
        start_executor(req, "p", unit, &plan, &statuses, rules, cap)
    }

    fn assert_refused(got: Box<Refused>, unit: &str, error: StartError) {
        let event = got.event.expect("event");
        assert_eq!(
            (event.kind.as_str(), event.project.as_str()),
            ("session_start_rejected", "p")
        );
        assert_eq!(event.data["unit"], unit);
        assert_eq!(event.data["reason"], error.to_string());
        assert_eq!(got.error, error);
    }

    // covers: R-054
    #[test]
    fn prompt_without_rules_is_the_task_and_the_folder_is_the_write_root() {
        let got = start(request(), "U-001", &rules(&[]), None).expect("started");
        assert_eq!(got.prompt, TASK);
        assert_eq!(got.write_roots, vec![std::env::temp_dir().join("wt")]);
        assert_eq!(got.record.number, "S-1");
    }

    // covers: R-005, R-058, R-149
    #[test]
    fn prompt_names_the_requirement_parents_of_the_item_and_the_test_mark() {
        let item = r#"item = [{ id = "P-001", title = "t", parent = ["P-000", "R-001", "R-002"], wave = 1 }]"#;
        let plan = parse_plan(&format!("{PLAN}{item}")).expect("plan");
        let statuses = HashMap::from([("U-001".to_string(), UnitStatus::Running)]);
        let got = start_executor(request(), "p", "U-001", &plan, &statuses, &rules(&[]), None).expect("started");
        let line = "Requirements: R-001, R-002 (docs of the project). The unit's tests must name at least one of them \
whose Check is a test, and name every one of them that the unit's tests check (those your tests check): the commit \
of this unit must add, in a test file, a comment line of exactly this form next to the test the unit adds or changes, \
with the ids of those your tests check: `# covers: R-001, R-002` in Python, `// covers: R-001, R-002` in Rust and TypeScript. A mark that is \
already in the file does not count, so add the line again.";
        let want = TASK.replace("Check: run it", &format!("Check: run it\n{line}"));
        assert_eq!(got.prompt, want);
    }

    // covers: R-149
    #[test]
    fn prompt_names_the_marker_the_system_declares_for_the_languages_of_the_files() {
        let item = r#"item = [{ id = "P-001", title = "t", parent = ["R-001"], wave = 1 }]"#;
        let plan = parse_plan(&format!("{PLAN}{item}")).expect("plan");
        let statuses = HashMap::from([("U-001".to_string(), UnitStatus::Running)]);
        let mark = |language: &str, ext: &str, marker: &str| TestMarkSpec {
            language: language.into(),
            extensions: vec![ext.into()],
            marker: marker.into(),
        };
        let (rust, go) = (mark("rust", "rs", "checks:"), mark("go", "go", "proves:"));
        let rules = rules(&[]);
        let named = |marks: &[TestMarkSpec]| {
            let data = (&rules, marks);
            let got = start_executor_marked(request(), "p", "U-001", &plan, &statuses, data, None);
            got.expect("started").prompt
        };
        let prompt = named(&[rust, go.clone()]);
        assert!(prompt.contains("check: `checks: R-001` in rust (after its comment sign). A mark"));
        assert!(prompt.contains("those your tests check") && !prompt.contains("For each of them"));
        assert!(!prompt.contains("covers:") && !prompt.contains("proves:"));
        assert!(named(&[go]).contains("`proves: R-001` in go"));
    }

    // covers: R-149, R-058
    #[test]
    fn prompt_of_a_unit_with_its_own_list_says_every_one_else_keeps_the_earlier_wording() {
        let item = r#"item = [{ id = "P-001", title = "t", parent = ["R-001", "R-002"], wave = 1 }]"#;
        let statuses = HashMap::from([("U-001".to_string(), UnitStatus::Running)]);
        let prompt = |plan: &str| {
            let plan = parse_plan(plan).expect("plan");
            start_executor(request(), "p", "U-001", &plan, &statuses, &rules(&[]), None)
                .expect("started")
                .prompt
        };
        let own = prompt(&format!(
            "{}{item}",
            PLAN.replace("do one\"", "do one\", requirements = [\"R-002\"]")
        ));
        assert!(own.contains("Requirements: R-002 (docs"));
        assert!(own.contains("must name every one of them whose Check is a test: the commit"));
        assert!(own.contains("`// covers: R-002` in Rust") && !own.contains("R-001"));
        assert!(!own.contains("those your tests check") && !own.contains("at least one"));
        let parents = prompt(&format!("{PLAN}{item}"));
        assert!(parents.contains("Requirements: R-001, R-002 (docs"));
        assert!(parents.contains("(those your tests check)") && parents.contains("at least one of them"));
    }

    #[test]
    fn prompt_with_two_rules_ends_with_their_section() {
        let got = start(request(), "U-001", &rules(&["r1", "r2"]), None).expect("started");
        let section = "## Code rules of the project\n\n### r1\ntext of r1\n\n### r2\ntext of r2";
        assert_eq!(got.prompt, format!("{TASK}\n\n{section}"));
    }

    #[test]
    fn unit_not_in_the_task_list_is_refused_with_the_event() {
        let got = start(request(), "U-009", &rules(&[]), None).expect_err("refused");
        let refusal = TaskRefusal::NotInPlan { unit: "U-009".into() };
        assert_refused(got, "U-009", StartError::Task(refusal));
    }

    #[test]
    fn unit_not_running_is_refused_with_the_event() {
        let plan = parse_plan(PLAN).expect("plan");
        let statuses = HashMap::from([("U-001".to_string(), UnitStatus::AtGate)]);
        let got = start_executor(request(), "p", "U-001", &plan, &statuses, &rules(&[]), None).expect_err("refused");
        let refusal = TaskRefusal::NotGivenOut {
            unit: "U-001".into(),
            status: UnitStatus::AtGate,
        };
        assert_refused(got, "U-001", StartError::Task(refusal));
    }

    #[test]
    fn reached_cap_is_refused_with_the_event() {
        let mut cap = RunCap::new(1).expect("cap");
        assert!(start(request(), "U-001", &rules(&[]), Some(&mut cap)).is_ok());
        let got = start(request(), "U-001", &rules(&[]), Some(&mut cap)).expect_err("refused");
        assert_refused(got, "U-001", StartError::Cap(CapReached { cap: 1 }));
    }

    #[test]
    fn refused_start_leaves_the_cap_uncounted() {
        let mut cap = RunCap::new(1).expect("cap");
        let mut relative = request();
        relative.session.folder = "wt".into();
        assert!(start(relative, "U-001", &rules(&[]), Some(&mut cap)).is_err());
        assert!(start(request(), "U-009", &rules(&[]), Some(&mut cap)).is_err());
        assert_eq!(cap.start_line(), Ok(1));
    }

    pub(crate) fn request() -> WorkerRequest {
        WorkerRequest {
            session: NewSession {
                device: "dev-a".into(),
                folder: std::env::temp_dir().join("wt").to_string_lossy().into_owned(),
                role: Role::Executor,
                model: "m1".into(),
                effort: Effort::Low,
                permissions: Permissions::Default,
                started_by: None,
            },
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            number: "S-1".into(),
            inputs: vec![WorkerInput::Task],
            items: vec![StartItem::Rules],
        }
    }

    #[test]
    fn wrong_role_input_and_foreign_item_are_refused_with_the_event() {
        let mut req = request();
        req.session.role = Role::Reviewer;
        assert_refused(
            admit(req, Role::Executor, "p", "U-001").expect_err("refused"),
            "U-001",
            StartError::WrongRole(Role::Reviewer),
        );
        let mut req = request();
        req.inputs.push(WorkerInput::OwnerConversation);
        let input = InputError::Foreign(vec![WorkerInput::OwnerConversation]);
        assert_refused(
            admit(req, Role::Executor, "p", "U-001").expect_err("refused"),
            "U-001",
            StartError::Input(input),
        );
        let mut req = request();
        req.items.push(StartItem::HarnessMemory);
        assert_refused(
            admit(req, Role::Executor, "p", "U-001").expect_err("refused"),
            "U-001",
            StartError::Foreign(vec![StartItem::HarnessMemory]),
        );
    }

    #[test]
    fn input_and_item_refusals_have_a_readable_reason() {
        let reason = |req| {
            let got = admit(req, Role::Executor, "p", "U-001").expect_err("refused");
            got.event.expect("event").data["reason"].clone()
        };
        let mut req = request();
        req.inputs.clear();
        assert_eq!(reason(req), "start input refused: the task is missing");
        let mut req = request();
        req.inputs
            .extend([WorkerInput::OwnerConversation, WorkerInput::SpawnerLatestMessage]);
        assert_eq!(
            reason(req),
            "start input refused: a worker must not get the owner's conversation, the spawner's latest message"
        );
        let mut req = request();
        req.items
            .extend([StartItem::HarnessMemory, StartItem::OwnerPersonalFile]);
        assert_eq!(
            reason(req),
            "start items outside the project's system: the harness memory, the owner's personal file"
        );
    }

    #[test]
    fn relative_folder_is_refused_with_the_event() {
        let mut req = request();
        req.session.folder = "wt".into();
        assert_refused(
            admit(req, Role::Executor, "p", "U-001").expect_err("refused"),
            "U-001",
            StartError::RelativeFolder,
        );
    }

    #[test]
    fn windows_drive_folder_passes() {
        for folder in ["C:/kapel/demo/U-1", r"d:\kapel\demo\U-1"] {
            let mut req = request();
            req.session.folder = folder.into();
            assert!(admit(req, Role::Executor, "p", "U-001").is_ok(), "{folder}");
        }
    }

    #[test]
    fn drive_without_separator_and_relative_folders_are_refused() {
        for folder in ["C:kapel", "C:", "1:/kapel", "CC:/kapel", "kapel/demo", r"kapel\demo"] {
            let mut req = request();
            req.session.folder = folder.into();
            let got = admit(req, Role::Executor, "p", "U-001").expect_err(folder);
            assert_refused(got, "U-001", StartError::RelativeFolder);
        }
    }

    #[test]
    fn only_default_and_plan_permissions_pass() {
        for permissions in [Permissions::AcceptEdits, Permissions::Bypass] {
            let mut req = request();
            req.session.permissions = permissions;
            assert_refused(
                admit(req, Role::Executor, "p", "U-001").expect_err("refused"),
                "U-001",
                StartError::UnguardedPermissions(permissions),
            );
        }
        for permissions in [Permissions::Default, Permissions::Plan] {
            let mut req = request();
            req.session.permissions = permissions;
            assert!(admit(req, Role::Executor, "p", "U-001").is_ok());
        }
    }

    #[test]
    fn invalid_record_is_refused_without_an_event() {
        let mut req = request();
        req.session.model = " ".into();
        let got = admit(req, Role::Executor, "p", "U-001").expect_err("invalid record");
        assert_eq!(got.error, StartError::Record(SessionError::Empty("model")));
        assert_eq!(got.event, None);
    }

    #[test]
    fn refusal_without_a_unit_has_no_unit_key() {
        let error = StartError::WrongRole(Role::Executor);
        let got = refused(&crate::stream::tests::rec(), "p", None, error);
        let event = got.event.expect("event");
        assert_eq!(event.data.get("unit"), None);
        assert_eq!(event.data["reason"], got.error.to_string());
    }
}
