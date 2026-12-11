//! The harness of a local run: workers are sessions of the session host on this device (R-005, R-013).

use crate::cardversions::CardVersions;
use crate::centerlaunch::code_root;
use crate::claudeargs::claude_flags;
use crate::devcheck::run_within;
use crate::devprobe::probe_this_device;
use crate::host::{Host, Launching, Tag};
use crate::localos::local_os;
use crate::placer::lacks;
use crate::projectkeys::KeySpec;
use crate::sessionenv;
use crate::sessionnumbers::next_number;
use crate::sessiontask::Pin;
use crate::unitdirs;
use kapel_device::{DeviceCard, Os, ProbeError, probe_plan};
use kapel_gate::reviewtask::ParentText;
use kapel_metrics::Settings;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_runs::run::Requirements;
use kapel_sessions::hardguard::ReadGuard;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{CodeTools, NewSession, Notes, PermRule, Permissions, SessionRecord, StartItem, Started};
use kapel_sessions::{
    PlanTools, SessionBrief, SessionExtras, SessionGift, SystemRef, WorkerRequest, brief_of, gift_args,
};
use kapel_sessions::{center_rules, executor_rules, guard_main, reviewer_rules};
use kapel_wire::sessionexec::Harness;
use kapel_wire::unitdiff::{UnitDiffError, read_unit_raw_diff};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

const ROLES: &str = "the local run starts executors, reviewers and sub-centers only";

/// How long one probe of this device may run.
const PROBE_LIMIT: Duration = Duration::from_secs(30);

/// What is known of this device: probed once, and each program a run has named asked once.
struct Facts {
    os: Os,
    memory_mb: u64,
    programs: BTreeMap<String, bool>,
}

impl Facts {
    /// A failed probe leaves the memory unknown; the system is then the one this program was built for.
    fn probe() -> Facts {
        let probed = probe_this_device(PROBE_LIMIT).ok();
        Facts {
            os: probed.as_ref().map_or_else(local_os, |found| found.os),
            memory_mb: probed.map_or(u64::MAX, |found| found.memory_mib),
            programs: BTreeMap::new(),
        }
    }
}

/// Whether this device has the program; true also when it cannot be asked (an unknown fact).
fn has_program(name: &str) -> bool {
    let steps = match probe_plan(local_os(), &[name.to_string()]) {
        Ok(steps) => steps,
        Err(error) => return !matches!(error, ProbeError::BadProgramName(_)),
    };
    // The plan has no program step for claude, which runs the sessions.
    let key = format!("program:{name}");
    let Some(step) = steps.iter().find(|step| step.key == key) else {
        return true;
    };
    let output = run_within(Command::new("sh").args(["-c", &step.command]), PROBE_LIMIT);
    output.is_none_or(|[stdout, _]| String::from_utf8_lossy(&stdout).starts_with(&format!("{key}=")))
}

/// What a local harness works with; `repo` and `units` are absolute.
pub struct HarnessParts {
    pub repo: PathBuf,
    pub units: PathBuf,
    pub project: LocalProject,
    pub plan: PlanFile,
    pub requirements: String,
    pub claude: String,
    pub host: Arc<Host>,
    /// What every worker's init line has to show; None checks nothing.
    pub pin: Option<Pin>,
    /// The texts of the parents the journal's views and declined versions give, as (parent, text).
    pub journal: Vec<(String, String)>,
}

/// Asks for the executor and reviewer sessions of a local run.
pub struct LocalHarness {
    pub(crate) parts: HarnessParts,
    /// The first number the journal had free when this harness was built.
    first_free: u64,
    /// Session number -> the unit it was requested for.
    asked: HashMap<String, String>,
    /// The system of the next worker request's unit; None means the project name.
    unit_system: Option<String>,
    /// The system's model for the next worker request; None means the project file's model.
    role_model: Option<String>,
    /// What the system gives the session of the next launch (R-005); a cell, as a start borrows the harness.
    gift: Cell<Option<SessionGift>>,
    /// None until a run with requirements asks.
    facts: Option<Facts>,
    /// The most lines a session may read whole (R-093); None sets no limit.
    read_limit: Option<u64>,
    /// The Claude Code versions the device cards record.
    device_versions: CardVersions,
    /// The keys the local config names for this project (R-070); empty when it names none.
    project_keys: Vec<KeySpec>,
}

impl LocalHarness {
    pub fn new(parts: HarnessParts, first_free: u64) -> LocalHarness {
        LocalHarness {
            parts,
            first_free,
            asked: HashMap::new(),
            unit_system: None,
            role_model: None,
            gift: Cell::new(None),
            facts: None,
            read_limit: Settings::default_of("read_limit_lines"),
            device_versions: CardVersions::default(),
            project_keys: Vec::new(),
        }
    }

    /// The keys of this project that the local config names (R-070).
    pub fn with_project_keys(mut self, keys: Vec<KeySpec>) -> LocalHarness {
        self.project_keys = keys;
        self
    }

    #[allow(dead_code, reason = "the run environment reads the keys in the next unit")]
    pub(crate) fn project_keys(&self) -> &[KeySpec] {
        &self.project_keys
    }

    /// The read limit of the served settings; None keeps the built-in default.
    /// The most lines a file may have to be read whole, from the served settings.
    pub(crate) fn read_limit(&self) -> Option<u64> {
        self.read_limit
    }

    pub fn with_read_limit(mut self, lines: Option<u64>) -> LocalHarness {
        self.read_limit = lines.or(self.read_limit);
        self
    }

    /// The Claude Code versions the device cards record, for the sessions on those devices (R-008).
    pub fn with_device_cards(mut self, cards: &[DeviceCard]) -> LocalHarness {
        self.device_versions = CardVersions::new(cards);
        self
    }

    /// The versions this harness pins by, shared: what a clone follows, the next pin sees.
    pub fn card_versions(&self) -> CardVersions {
        self.device_versions.clone()
    }

    /// The pin of a session on the ssh device `device`: the version its card records, else the global pin;
    /// the required capabilities are the global ones.
    pub(crate) fn pin_on(&self, device: &str) -> Option<Pin> {
        let global = self.parts.pin.clone();
        let Some(version) = self.device_versions.get(device) else {
            return global;
        };
        Some(Pin {
            version: Some(version),
            required: global.map(|pin| pin.required).unwrap_or_default(),
        })
    }

    pub(crate) fn parts(&self) -> &HarnessParts {
        &self.parts
    }

    /// The gift of the next launch, forgotten here; an empty one if there is none.
    pub(crate) fn take_gift(&self) -> SessionGift {
        self.gift.take().unwrap_or_default()
    }

    /// The own folder of the sub-center session `number`.
    fn sub_folder(&self, number: &str) -> PathBuf {
        self.parts.units.join(format!("sub-{number}"))
    }

    /// The unit a session number was asked for; the number is forgotten.
    pub(crate) fn take_asked(&mut self, number: &str) -> Result<String, String> {
        self.asked
            .remove(number)
            .ok_or_else(|| format!("session {number} was not asked for"))
    }

    /// What the start of a worker on `unit` asks for; remembers which unit the number is for.
    pub(crate) fn worker_request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        // Taken first: whatever this request ends in, the next one does not see it.
        let system = self.unit_system.take();
        let model = self.role_model.take();
        let project = &self.parts.project;
        let setting = match role {
            Role::Executor => &project.roles.executor,
            Role::Reviewer => &project.roles.reviewer,
            // A sub-center is asked for with no unit (R-016).
            Role::Center if unit.is_empty() => project.roles.center.as_ref().unwrap_or(&project.roles.executor),
            _ => return Err(ROLES.into()),
        };
        let number = next_number(self.first_free).to_string();
        let folder = match role {
            Role::Center => self.sub_folder(&number),
            _ => self.parts.units.join(unit),
        };
        self.asked.insert(number.clone(), unit.into());
        Ok(WorkerRequest {
            session: NewSession {
                device: "local".into(),
                folder: folder.to_string_lossy().into_owned(),
                role,
                model: model.unwrap_or_else(|| setting.model.clone()),
                effort: setting.effort,
                permissions: Permissions::Default,
                started_by: None,
            },
            system: SystemRef {
                name: system.unwrap_or_else(|| project.name.clone()),
                package_version: project.env_version.clone(),
            },
            number,
            inputs: vec![WorkerInput::Task],
            items: vec![StartItem::Rules],
        })
    }
}

impl Harness for LocalHarness {
    fn unit_system(&mut self, system: Option<String>) {
        self.unit_system = system;
    }

    fn role_model(&mut self, model: Option<String>) {
        self.role_model = model;
    }

    fn gift(&mut self, gift: SessionGift) {
        self.gift.set(Some(gift));
    }

    fn replan(&mut self, plan: &PlanFile) {
        self.parts.plan = plan.clone();
    }

    fn reparent(&mut self, pairs: &[(String, String)]) {
        self.parts.journal = pairs.to_vec();
    }

    fn must_wait(&mut self, _unit: &str, needs: &Requirements) -> bool {
        if *needs == Requirements::default() {
            return false;
        }
        let facts = self.facts.get_or_insert_with(Facts::probe);
        let has = |name: &&String| {
            let known = facts.programs.entry((*name).clone());
            *known.or_insert_with(|| has_program(name))
        };
        let programs = needs.programs.iter().filter(has).cloned().collect();
        lacks(needs, "local", facts.os, programs, facts.memory_mb)
    }

    fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        self.worker_request(role, unit)
    }

    /// A batch reviewer reads the commits of several units: only the project repository holds all (R-057).
    fn batch_request(&mut self, first: &str) -> Result<WorkerRequest, String> {
        let mut request = self.worker_request(Role::Reviewer, first)?;
        request.session.folder = self.parts.repo.to_string_lossy().into_owned();
        Ok(request)
    }

    fn parents(&mut self, unit: &str) -> Vec<ParentText> {
        unitdirs::parent_texts(
            &self.parts.plan,
            &self.parts.requirements,
            &unitdirs::rule_texts(&self.parts.repo, &self.parts.project),
            &self.parts.journal,
            unit,
        )
    }

    fn base(&mut self, unit: &str) -> Option<String> {
        unitdirs::base_of(&self.parts.units, unit)
    }

    /// Read in the project repository, which the hand-in has fetched the commit into (R-057, R-077).
    fn unit_diff(&self, unit: &str, commit: &str) -> Result<String, UnitDiffError> {
        // A unit without a recorded base gives the empty revision, which the reading refuses.
        let base = unitdirs::base_of(&self.parts.units, unit).unwrap_or_default();
        read_unit_raw_diff(&self.parts.repo, &base, commit)
    }

    /// An executor's unit folder is made or reused here; a reviewer's must be there already.
    /// A sub-center gets its own folder, made here, and no write root.
    /// A number is launched once and a gift serves one launch: both are forgotten, also when the launch fails.
    fn launch(&mut self, started: &Started) -> Result<(), String> {
        let launched = self.launch_asked(started);
        // A launch refused before the start has not taken the gift.
        self.gift.set(None);
        launched
    }
}

impl LocalHarness {
    /// Whether the session is a batch reviewer: only `batch_request` asks for a reviewer in the project repository.
    pub(crate) fn is_batch_review(&self, record: &SessionRecord) -> bool {
        record.role == Role::Reviewer && Path::new(&record.folder) == self.parts.repo
    }

    /// Finds the folder and rules of the asked-for session and starts it.
    fn launch_asked(&mut self, started: &Started) -> Result<(), String> {
        let (parts, record) = (&self.parts, &started.record);
        let batch = self.is_batch_review(record);
        let unknown = || format!("session {} was not asked for", record.number);
        let unit = self.asked.remove(&record.number).ok_or_else(unknown)?;
        let (folder, rules) = match record.role {
            Role::Reviewer if batch => (parts.repo.clone(), reviewer_rules()),
            Role::Executor => {
                let main = &parts.project.main_branch;
                let folder = unitdirs::ensure_unit_folder(&parts.repo, &parts.units, &unit, main)?;
                (folder, executor_rules())
            }
            Role::Reviewer => {
                let folder = parts.units.join(&unit);
                if !folder.is_dir() {
                    return Err(format!("there is no unit folder {}", folder.display()));
                }
                (folder, reviewer_rules())
            }
            Role::Center if unit.is_empty() => {
                let folder = self.sub_folder(&record.number);
                std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
                let unrooted = Started {
                    record: record.clone(),
                    prompt: started.prompt.clone(),
                    write_roots: Vec::new(),
                };
                return self.start_in(&unrooted, unit, &folder, center_rules());
            }
            _ => return Err(ROLES.into()),
        };
        self.start_in(started, unit, &folder, rules)
    }

    /// Starts the session of `started` for `unit` on this device, in `folder`.
    pub(crate) fn start_in(
        &self,
        started: &Started,
        unit: String,
        folder: &Path,
        rules: Vec<PermRule>,
    ) -> Result<(), String> {
        let (parts, record) = (&self.parts, &started.record);
        let gift = self.take_gift();
        let given = Some(unit.as_str()).filter(|unit| !unit.is_empty());
        let plan = brief_of(&parts.plan, given);
        let task = match record.role {
            Role::Executor | Role::Reviewer => started.prompt.clone(),
            _ => String::new(),
        };
        let notes = Notes::default();
        let brief = SessionBrief {
            unit: given.map(String::from),
            plan: plan.clone(),
            task,
            notes: notes.clone(),
        };
        let code = CodeTools {
            root: match record.role {
                Role::Center => code_root(folder, &parts.repo),
                _ => folder.to_path_buf(),
            },
        };
        let read = self.read_limit.map(|lines| ReadGuard {
            limit_lines: usize::try_from(lines).unwrap_or(usize::MAX),
            folder: folder.to_path_buf(),
            counter: None,
        });
        let extras = SessionExtras {
            tools: vec![Box::new(PlanTools(brief)), Box::new(code)],
            notes: notes.clone(),
            read,
        };
        let launch = started
            .launch_with(local_os(), rules, extras)
            .map_err(|e| e.to_string())?;
        let flags = gift_args(&gift, &plan, launch.args).map_err(|e| e.to_string())?;
        let args = claude_flags(record, flags);
        let (program, args, prepare) =
            if matches!(record.role, Role::Executor | Role::Reviewer) && sessionenv::declares(folder) {
                let job = sessionenv::job(
                    folder.to_path_buf(),
                    parts.project.name.clone(),
                    parts.host.connection_dir(record.connection.as_deref()),
                    parts.claude.clone(),
                    args,
                );
                (String::new(), Vec::new(), Some(job))
            } else {
                (parts.claude.clone(), args, None)
            };
        let launching = Launching {
            folder: Some(folder.to_path_buf()),
            tag: Tag {
                record: record.clone(),
                unit,
            },
            program,
            args,
            hooks: launch.hooks,
            rule: guard_main(parts.project.main_branch.clone(), launch.rule),
            prompt: started.prompt.clone(),
            pin: parts.pin.clone(),
            notes,
        };
        match prepare {
            Some(job) => parts.host.launch_prepared(launching, "local", job),
            None => parts.host.launch(launching),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use kapel_sessions::Effort;
    use kapel_wire::unitclone::{HandInRead, read_hand_in};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "3"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }
"#;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-001", title = "Item", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-001", title = "One", files = [], size = 10, what = "do one" }]
"#;

    const REQUIREMENTS: &str = "### R-001 First\n- What: one\n";

    /// A temp folder that is removed when dropped, also when an assert fails.
    pub(crate) struct Dir(pub(crate) PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn temp(name: &str) -> Dir {
        let fresh = kapel_model::testdir::TestDir::new(&format!("harness-{name}")).unwrap();
        Dir(fresh.to_path_buf())
    }

    pub(crate) fn harness(dir: &Dir, claude: &str) -> Result<LocalHarness, Box<dyn std::error::Error>> {
        let parts = HarnessParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
            requirements: REQUIREMENTS.into(),
            claude: claude.into(),
            host: Arc::new(Host::new()?),
            pin: None,
            journal: Vec::new(),
        };
        Ok(LocalHarness::new(parts, 7))
    }

    #[test]
    fn the_harness_holds_the_keys_of_its_project_and_none_by_default() -> Outcome {
        let dir = temp("keys");
        let config = "[[project_key]]\nproject = 'demo'\nname = 'A_KEY'\nenv = 'X_A'\n\
                      [[project_key]]\nproject = 'other'\nname = 'B_KEY'\nenv = 'X_B'\n\
                      [[project_key]]\nproject = 'demo'\nname = 'C_KEY'\nenv = 'X_C'\n";
        assert!(harness(&dir, "claude")?.project_keys().is_empty());
        let keys = crate::projectkeys::keys_of(config, "demo")?;
        let held = harness(&dir, "claude")?.with_project_keys(keys);
        let names: Vec<&str> = held.project_keys().iter().map(|k| k.name.as_str()).collect();
        assert_eq!(names, ["A_KEY", "C_KEY"]);
        let none = crate::projectkeys::keys_of(config, "absent")?;
        assert!(
            harness(&dir, "claude")?
                .with_project_keys(none)
                .project_keys()
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn a_run_waits_for_what_this_device_lacks() -> Outcome {
        let dir = temp("wait");
        let mut harness = harness(&dir, "claude")?;
        assert!(!harness.must_wait("U-1", &Requirements::default()) && harness.facts.is_none());
        harness.facts = Some(Facts {
            os: Os::Linux,
            memory_mb: 1024,
            programs: BTreeMap::new(),
        });
        for (needs, waits) in [
            (r#"{"os":"linux","device":"local","min_memory_mb":1024}"#, false),
            (r#"{"os":"windows"}"#, true),
            (r#"{"device":"dev-a"}"#, true),
            (r#"{"min_memory_mb":1025}"#, true),
            // A bad name is refused before any program is asked.
            (r#"{"programs":["not a name"]}"#, true),
        ] {
            let parsed = Requirements::from_json(needs).map_err(|e| format!("{e:?}"))?;
            assert_eq!(harness.must_wait("U-1", &parsed), waits, "{needs}");
        }
        Ok(())
    }

    // Unix only: the programs of a device are probed with `sh`.
    #[cfg(unix)]
    #[test]
    fn a_run_waits_for_a_program_this_device_lacks() -> Outcome {
        let dir = temp("wait-programs");
        let mut harness = harness(&dir, "claude")?;
        harness.facts = Some(Facts {
            os: Os::Linux,
            memory_mb: 1024,
            programs: BTreeMap::new(),
        });
        for (needs, waits) in [
            (r#"{"programs":["sh","claude"]}"#, false),
            (r#"{"programs":["sh","kapel-no-such-program"]}"#, true),
        ] {
            let parsed = Requirements::from_json(needs).map_err(|e| format!("{e:?}"))?;
            assert_eq!(harness.must_wait("U-1", &parsed), waits, "{needs}");
        }
        Ok(())
    }

    // Linux only: the memory facts are read the Linux way.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_probe_of_this_device_gives_its_system_and_memory() {
        let facts = Facts::probe();
        assert_eq!(facts.os, Os::Linux);
        assert!(facts.memory_mb > 0 && facts.memory_mb < u64::MAX);
    }

    #[test]
    fn a_request_follows_the_role_and_numbers_count_up() -> Outcome {
        let dir = temp("request");
        let mut harness = harness(&dir, "claude")?;
        assert!(harness.worker_request(Role::Center, "U-1").is_err());
        let mut last = 6;
        for (role, model, effort) in [
            (Role::Executor, "model-a", Effort::Medium),
            (Role::Reviewer, "model-b", Effort::High),
        ] {
            let got = harness.worker_request(role, "U-1")?;
            let session = got.session;
            let number: u64 = got.number.parse()?;
            assert!(number > last, "{number} after {last}");
            last = number;
            assert_eq!(
                (session.role, session.model.as_str(), session.effort),
                (role, model, effort)
            );
            assert_eq!(session.device, "local");
            assert_eq!(PathBuf::from(session.folder), dir.0.join("units").join("U-1"));
            assert_eq!((session.permissions, session.started_by), (Permissions::Default, None));
            assert_eq!(
                (got.system.name.as_str(), got.system.package_version.as_str()),
                ("demo", "3")
            );
            assert_eq!(got.inputs, [WorkerInput::Task]);
            assert_eq!(got.items, [StartItem::Rules]);
        }
        Ok(())
    }

    #[test]
    fn two_harnesses_over_one_journal_give_distinct_numbers() -> Outcome {
        let dir = temp("two");
        let (mut one, mut two) = (harness(&dir, "claude")?, harness(&dir, "claude")?);
        let first: u64 = one.request(Role::Executor, "U-1")?.number.parse()?;
        let second: u64 = two.request(Role::Executor, "U-2")?.number.parse()?;
        let third: u64 = one.request(Role::Reviewer, "U-1")?.number.parse()?;
        assert!(7 <= first && first < second && second < third);
        Ok(())
    }

    #[test]
    fn a_request_carries_the_unit_system_and_else_the_project_name() -> Outcome {
        let dir = temp("system");
        let mut harness = harness(&dir, "claude")?;
        harness.unit_system(Some("web".into()));
        let got = harness.request(Role::Executor, "U-1")?.system;
        assert_eq!((got.name.as_str(), got.package_version.as_str()), ("web", "3"));
        harness.unit_system(None);
        assert_eq!(harness.request(Role::Executor, "U-2")?.system.name, "demo");
        Ok(())
    }

    #[test]
    fn a_request_carries_the_system_model_once_and_else_the_project_files() -> Outcome {
        let dir = temp("model");
        let mut harness = harness(&dir, "claude")?;
        harness.role_model(Some("model-s".into()));
        assert_eq!(harness.request(Role::Executor, "U-1")?.session.model, "model-s");
        assert_eq!(harness.request(Role::Executor, "U-2")?.session.model, "model-a");
        Ok(())
    }

    #[test]
    fn a_sub_center_request_takes_the_center_setting_else_the_executors() -> Outcome {
        let dir = temp("center");
        let mut harness = harness(&dir, "claude")?;
        let session = harness.request(Role::Center, "")?.session;
        assert_eq!((session.model.as_str(), session.effort), ("model-a", Effort::Medium));
        let text = format!("{PROJECT}roles.center = {{ model = \"model-c\", effort = \"low\" }}\n");
        harness.parts.project = kapel_project::localproject::parse_project(&text)?;
        let got = harness.request(Role::Center, "")?;
        let session = got.session;
        assert_eq!((session.model.as_str(), session.effort), ("model-c", Effort::Low));
        assert_eq!((session.role, session.device.as_str()), (Role::Center, "local"));
        assert_eq!(
            PathBuf::from(session.folder),
            dir.0.join("units").join(format!("sub-{}", got.number))
        );
        Ok(())
    }

    #[test]
    fn a_launch_starts_the_claude_program_itself_so_a_missing_one_is_refused() -> Outcome {
        let dir = temp("missing");
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(&repo)?;
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "c"],
        ] {
            let mut git = std::process::Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-C"]);
            assert!(git.arg(&repo).args(args).status()?.success(), "git {args:?}");
        }
        let mut harness = harness(&dir, &dir.0.join("no-such-claude").to_string_lossy())?;
        let request = harness.request(Role::Executor, "U-1")?;
        let statuses = HashMap::from([("U-1".to_string(), kapel_model::UnitStatus::Running)]);
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = &harness.parts.plan;
        let started = kapel_sessions::start_executor(request, "demo", "U-1", plan, &statuses, &rules, None)
            .map_err(|refused| refused.error)?;
        let error = harness.launch(&started).err().ok_or("a missing claude was started")?;
        assert!(error.contains("os error 2"), "{error}");
        assert!(
            dir.0.join("units").join("U-1").is_dir(),
            "the unit folder is made before the start"
        );
        Ok(())
    }

    #[test]
    fn an_executor_launch_makes_the_unit_folder_and_a_reviewer_runs_in_it() -> Outcome {
        use kapel_sessions::SessionHook;
        use std::process::Command;
        use std::time::{Duration, Instant};
        let dir = temp("launch");
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(&repo)?;
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "c"],
        ] {
            let mut git = Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-C"]);
            assert!(git.arg(&repo).args(args).status()?.success(), "git {args:?}");
        }
        // The prompt path is relative: each session saves it in its own working folder.
        let script = "note-args\nserve\non\t\tsave-line\tprompt.stdin\n";
        let claude = crate::standin::install(&dir.0, "claude", script)?;
        let mut harness = harness(&dir, &claude.to_string_lossy())?;
        harness.gift(SessionGift {
            prompt: "rule: test first".into(),
            hooks: vec![SessionHook {
                event: "PreToolUse".into(),
                matcher: "Bash".into(),
                command: "check-it".into(),
            }],
            agents: Vec::new(),
        });
        let request = harness.request(Role::Executor, "U-1")?;
        let statuses = HashMap::from([("U-1".to_string(), kapel_model::UnitStatus::Running)]);
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = &harness.parts.plan;
        let started = kapel_sessions::start_executor(request, "demo", "U-1", plan, &statuses, &rules, None)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let again = format!("session {} was not asked for", started.record.number);
        assert_eq!(harness.launch(&started), Err(again));
        let seen_file = PathBuf::from(format!("{}.seen", claude.display()));
        let wait_seen = || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !seen_file.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::fs::read_to_string(&seen_file)
        };
        let seen = wait_seen()?;
        let lines: Vec<&str> = seen.lines().collect();
        let folder = dir.0.join("units").join("U-1");
        assert_eq!(lines.first().map(PathBuf::from).as_ref(), Some(&folder));
        assert!(lines.windows(2).any(|pair| pair == ["--model", "model-a"]), "{seen}");
        for flag in ["--setting-sources=", "--settings"] {
            assert!(lines.contains(&flag), "{flag}: {seen}");
        }
        let value = |flag: &str| lines.iter().skip_while(|line| **line != flag).nth(1).copied();
        assert_eq!(lines.iter().filter(|line| **line == "--settings").count(), 1, "{seen}");
        let settings: serde_json::Value = serde_json::from_str(value("--settings").ok_or("no settings")?)?;
        assert_eq!(settings["autoMemoryEnabled"], false);
        assert_eq!(settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "check-it");
        // The system prompt has several lines: it runs from its flag to the next one.
        let system = seen.split_once("--append-system-prompt\n").ok_or("no system prompt")?.1;
        let system = system.split_once("\n--mcp-config\n").ok_or("no tools after it")?.0;
        for text in ["rule: test first", "item P-001: Item"] {
            assert!(system.contains(text), "{text}: {seen}");
        }
        assert!(
            value("--mcp-config").is_some_and(|servers| servers.contains("\"kapel\"")),
            "{seen}"
        );
        let base = harness.base("U-1").ok_or("no base")?;
        std::fs::remove_file(&seen_file)?;
        let request = harness.request(Role::Reviewer, "U-1")?;
        let parents = harness.parents("U-1");
        let plan = &harness.parts.plan;
        let started = kapel_sessions::start_reviewer(request, "demo", "U-1", plan, &parents, &base, &base)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let seen = wait_seen()?;
        let lines: Vec<&str> = seen.lines().collect();
        assert_eq!(lines.first().map(PathBuf::from), Some(folder));
        assert!(lines.windows(2).any(|pair| pair == ["--model", "model-b"]), "{seen}");
        assert!(!seen.contains("rule: test first"), "the gift is taken once: {seen}");
        std::fs::remove_file(&seen_file)?;
        let text = format!("{PROJECT}roles.center = {{ model = \"model-c\", effort = \"low\" }}\n");
        harness.parts.project = kapel_project::localproject::parse_project(&text)?;
        let request = harness.request(Role::Center, "")?;
        let started = kapel_sessions::start_center(request, "demo", "", "lead the item".into())
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let seen = wait_seen()?;
        let lines: Vec<&str> = seen.lines().collect();
        let own = dir.0.join("units").join(format!("sub-{}", started.record.number));
        assert_eq!(lines.first().map(PathBuf::from).as_ref(), Some(&own));
        assert!(lines.windows(2).any(|pair| pair == ["--model", "model-c"]), "{seen}");
        // Each session writes its prompt in its own folder: a slow earlier session cannot truncate this one.
        let stdin = own.join("prompt.stdin");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !std::fs::read_to_string(&stdin)
            .unwrap_or_default()
            .contains("lead the item")
        {
            assert!(Instant::now() < deadline, "no prompt");
            std::thread::sleep(Duration::from_millis(10));
        }
        harness.parts.host.close(&started.record.number);
        let tag = loop {
            let mut events = harness.parts.host.drain().into_iter();
            if let Some(event) = events.find(|event| event.tag.record.number == started.record.number) {
                break event.tag;
            }
            assert!(Instant::now() < deadline, "no event");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(tag.unit, "");
        Ok(())
    }

    #[test]
    fn the_diff_of_a_committed_unit_is_read_and_an_unknown_base_is_an_error() -> Outcome {
        let dir = temp("diff");
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(&repo)?;
        let git = |folder: &Path, args: &[&str]| -> Outcome {
            let mut git = Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-C"]);
            assert!(git.arg(folder).args(args).status()?.success(), "git {args:?}");
            Ok(())
        };
        git(&repo, &["init", "-q", "-b", "main"])?;
        git(&repo, &["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "c"])?;
        let harness = harness(&dir, "claude")?;
        let units = &harness.parts.units;
        let folder = unitdirs::ensure_unit_folder(&repo, units, "U-1", "main")?;
        std::fs::write(folder.join("work.txt"), "done\n")?;
        git(&folder, &["add", "work.txt"])?;
        git(&folder, &["commit", "-q", "--no-gpg-sign", "-m", "work"])?;
        let base = harness.parts.units.join("U-1.base");
        let recorded = std::fs::read_to_string(&base)?;
        let HandInRead::Commit(tip) = read_hand_in(&repo, &folder, "U-1", &recorded)? else {
            return Err("not handed in".into());
        };
        let diff = harness.unit_diff("U-1", &tip)?;
        assert!(diff.contains("+++ b/work.txt") && diff.contains("\n+done\n"), "{diff}");
        std::fs::write(&base, "no-such-base")?;
        assert!(matches!(harness.unit_diff("U-1", &tip), Err(UnitDiffError::Git { .. })));
        std::fs::remove_file(&base)?;
        assert!(matches!(
            harness.unit_diff("U-1", &tip),
            Err(UnitDiffError::BadRevision(_))
        ));
        Ok(())
    }

    #[test]
    fn a_local_session_gets_the_code_tools_and_the_read_limit() -> Outcome {
        let dir = temp("narrow");
        let folder = dir.0.join("units").join("U-1");
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join("long.rs"), "a\nb\nc\nd\n")?;
        let ask = r#"{"type":"control_request","request_id":"h1","request":{"subtype":"hook_callback","callback_id":"read_guard","input":{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"long.rs"}}}}"#;
        let list = r#"{"type":"control_request","request_id":"m1","request":{"subtype":"mcp_message","server_name":"kapel","message":{"jsonrpc":"2.0","id":1,"method":"tools/list"}}}"#;
        let saved = dir.0.join("claude.answers");
        let script = format!(
            "serve\non\t\"type\":\"user\"\tprint\t{ask}\nthen\tprint\t{list}\n\
             on\t\"type\":\"control_response\"\tsave-line\t{}\n",
            saved.display()
        );
        let claude = crate::standin::install(&dir.0, "claude", &script)?;
        let mut harness = harness(&dir, &claude.to_string_lossy())?.with_read_limit(Some(3));
        let request = harness.request(Role::Reviewer, "U-1")?;
        let parents = harness.parents("U-1");
        let plan = &harness.parts.plan;
        let started = kapel_sessions::start_reviewer(request, "demo", "U-1", plan, &parents, "b0", "c1")
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut answers = String::new();
        while answers.lines().count() < 2 {
            assert!(std::time::Instant::now() < deadline, "no answers: {answers}");
            std::thread::sleep(Duration::from_millis(10));
            answers = std::fs::read_to_string(&saved).unwrap_or_default();
        }
        let answer = |id: &str| answers.lines().find(|line| line.contains(id)).ok_or("no answer");
        let denied = answer("\"h1\"")?;
        assert!(denied.contains(r#""permissionDecision":"deny""#), "{denied}");
        let listed = answer("\"m1\"")?;
        for name in ["code_map", "file_skeleton", "code_window", "code_search"] {
            assert!(listed.contains(name), "{name}: {listed}");
        }
        harness.parts.host.close(&started.record.number);
        let note = loop {
            let mut events = harness.parts.host.drain().into_iter();
            let noted = events.find_map(|event| match event.seen {
                crate::host::Seen::Note(note) => Some(note),
                _ => None,
            });
            if let Some(note) = noted {
                break note;
            }
            assert!(std::time::Instant::now() < deadline, "no note");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(note.kind, "read_refused");
        assert_eq!(note.data["limit"], 3);
        Ok(())
    }

    #[test]
    fn a_sub_center_reads_the_main_checkout_with_the_code_tools() -> Outcome {
        let dir = temp("subcode");
        std::fs::create_dir_all(dir.0.join("repo").join("docs"))?;
        std::fs::write(dir.0.join("repo").join("docs").join("x.md"), "# Title\n")?;
        let call = r#"{"type":"control_request","request_id":"m1","request":{"subtype":"mcp_message","server_name":"kapel","message":{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"code_map","arguments":{}}}}}"#;
        let saved = dir.0.join("claude.answers");
        let script = format!(
            "serve\non\t\"type\":\"user\"\tprint\t{call}\non\t\"type\":\"control_response\"\tsave-line\t{}\n",
            saved.display()
        );
        let claude = crate::standin::install(&dir.0, "claude", &script)?;
        let mut harness = harness(&dir, &claude.to_string_lossy())?;
        let request = harness.request(Role::Center, "")?;
        let started =
            kapel_sessions::start_center(request, "demo", "", "lead".into()).map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut answer = String::new();
        while !answer.contains("m1") {
            assert!(std::time::Instant::now() < deadline, "no answer: {answer}");
            std::thread::sleep(Duration::from_millis(10));
            answer = std::fs::read_to_string(&saved).unwrap_or_default();
        }
        assert!(answer.contains("docs/x.md"), "{answer}");
        harness.parts.host.close(&started.record.number);
        Ok(())
    }

    #[test]
    fn an_unasked_number_and_a_reviewer_without_a_unit_folder_are_refused() -> Outcome {
        let dir = temp("refused");
        let mut harness = harness(&dir, "claude")?;
        let parents = harness.parents("U-1");
        let asked = harness.request(Role::Reviewer, "U-1")?;
        let mut unasked = asked.clone();
        unasked.number = "unasked".into();
        let folder = dir.0.join("units").join("U-1");
        for (request, error) in [
            (unasked, "session unasked was not asked for".to_string()),
            (asked, format!("there is no unit folder {}", folder.display())),
        ] {
            let plan = &harness.parts.plan;
            let started = kapel_sessions::start_reviewer(request, "demo", "U-1", plan, &parents, "b0", "c1")
                .map_err(|refused| refused.error)?;
            harness.gift(SessionGift::default());
            assert_eq!(harness.launch(&started), Err(error));
            assert_eq!(harness.gift.take(), None);
            let again = format!("session {} was not asked for", started.record.number);
            assert_eq!(harness.launch(&started), Err(again));
        }
        assert!(!folder.exists());
        Ok(())
    }

    #[test]
    fn a_unit_under_a_view_parent_gives_its_reviewer_the_owners_words() -> Outcome {
        let dir = temp("view-parent");
        std::fs::create_dir_all(&dir.0)?;
        let mut core = kapel_core::core::Core::open(&dir.0.join("journal.jsonl"))?;
        let id = kapel_wire::viewchange::record_request(&mut core, "demo", "make it faster")
            .map_err(|e| format!("{e:?}"))?;
        kapel_wire::viewchange::record_retelling(&mut core, "demo", &id, "faster please", &[1])
            .map_err(|e| format!("{e:?}"))?;
        let mut harness = harness(&dir, "claude")?;
        let plan = PLAN.replace(r#"["R-001"]"#, r#"["view:view-1"]"#);
        harness.parts.plan = kapel_plan::parse_plan(&plan).map_err(|e| format!("{e:?}"))?;
        assert!(!harness.parents("U-1")[0].text.contains("make it faster"));
        harness.reparent(&kapel_wire::viewchange::journal_parents(core.events_after(0), "demo"));
        let parents = harness.parents("U-1");
        assert_eq!(parents.len(), 1);
        assert!(parents[0].text.contains("make it faster"));
        assert!(kapel_gate::reviewtask::build_review_task("One", "Item", &parents).is_ok());
        Ok(())
    }
}
