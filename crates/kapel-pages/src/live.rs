//! The hook for what the journal does not hold: plans, asks, machines, folders, outside sessions (R-125, R-127).

use crate::sessionactions::Parameters;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::Recorded;
use kapel_link::{Ask, DeviceCheck, DeviceDraft, Document, Folders, Machine, NewProject};
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_runs::list::RunList;
use kapel_sessions::SessionRecord;

/// Slow work of a hook: it owns all it needs, so it runs while neither the core nor the hook is held.
pub type Job<T> = Box<dyn FnOnce() -> T + Send>;

/// The end of a deferred creation session start: it is run with the core locked again.
pub type CreationEnd = Box<dyn FnOnce(&mut Core) -> Result<(), Refusal> + Send>;

/// The end of a deferred owner session start: run with the core locked again, it answers the seq `continue_session` and `start_session` answer.
pub type SessionEnd = Box<dyn FnOnce(&mut Core) -> Result<u64, Refusal> + Send>;

/// Live facts of the running core; every default answers "nothing known".
pub trait Live: Send {
    fn plan(&mut self, _project: &str) -> Option<PlanFile> {
        None
    }
    fn asks(&mut self, _session: &str) -> Vec<Ask> {
        Vec::new()
    }
    fn machines(&mut self, _events: &[Recorded]) -> Vec<Machine> {
        Vec::new()
    }
    fn folders(&mut self, _device: &str, _path: &str) -> Result<Folders, Refusal> {
        Err(Refusal::Unavailable("no folder browser here".to_string()))
    }
    /// The slow form of `folders`; `None` leaves the query to `folders`.
    fn folders_job(&mut self, _device: &str, _path: &str) -> Option<Job<Result<Folders, Refusal>>> {
        None
    }
    fn create_folder(&mut self, _device: &str, _path: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable("no folder browser here".to_string()))
    }
    /// The slow form of `create_folder`; `None` leaves the action to `create_folder`.
    fn create_folder_job(&mut self, _device: &str, _path: &str) -> Option<Job<Result<(), Refusal>>> {
        None
    }
    /// Probes the drafted device; its fields are already checked (R-061).
    fn check_device(&mut self, _draft: &DeviceDraft) -> Result<DeviceCheck, Refusal> {
        Err(Refusal::Unavailable("no device probe here".to_string()))
    }
    /// The slow form of `check_device`; `None` leaves the query to `check_device`.
    fn check_device_job(&mut self, _draft: &DeviceDraft) -> Option<Job<Result<DeviceCheck, Refusal>>> {
        None
    }
    /// Connects the drafted device and answers the seq of its record; its fields are already checked (R-061).
    fn connect_device(&mut self, _core: &mut Core, _draft: &DeviceDraft) -> Result<u64, Refusal> {
        Err(Refusal::Unavailable("no device connector here".to_string()))
    }
    /// Sets the projects the device is available to, with no restart (R-061).
    fn admit_device(&mut self, _core: &mut Core, _device: &str, _projects: &[String]) -> Result<(), Refusal> {
        Err(Refusal::Unavailable("no device admission here".to_string()))
    }
    /// Looks at the local device again, so programs installed since the start are seen.
    fn recheck_local(&mut self, _core: &mut Core) {}
    /// Told after the login folder of a connection is recorded, so a running host can learn it.
    fn connection_dir_set(&mut self, _connection: &str, _dir: &str) {}
    /// Refuses a project whose folder cannot be seeded; asked before anything is recorded.
    fn folder_fit(&mut self, _new: &NewProject) -> Result<(), Refusal> {
        Ok(())
    }
    /// Starts the creation session of the project `new.name`, which is already recorded in `core`.
    fn start_creation_session(&mut self, _core: &mut Core, _new: &NewProject) -> Result<(), Refusal> {
        Err(Refusal::Unavailable("no live session host".to_string()))
    }
    /// The slow form of `start_creation_session`, asked once the events hold the recorded project; `None` leaves the start to it.
    fn creation_job(&mut self, _events: &[Recorded], _new: &NewProject) -> Option<Job<CreationEnd>> {
        None
    }
    /// Registers the project `folder` of `device` already holds, as `kapel register` does, and has it served.
    fn add_project(
        &mut self,
        _core: &mut Core,
        _folder: &str,
        _device: &str,
        _connection: &str,
        _system: &str,
    ) -> Result<u64, Refusal> {
        Err(Refusal::Unavailable("no live session host".to_string()))
    }
    /// Starts a session that creates a system (`None`) or changes the named one; answers the seq of the request event.
    fn start_system_session(
        &mut self,
        _core: &mut Core,
        _system: Option<&str>,
        _instruction: &str,
    ) -> Result<u64, Refusal> {
        Err(Refusal::Unavailable("no live session host".to_string()))
    }
    /// Continues the closed session of the project; answers the seq of the new `session_created` record.
    fn continue_session(
        &mut self,
        _core: &mut Core,
        _project: &str,
        _closed: SessionRecord,
        _message: &str,
    ) -> Result<u64, Refusal> {
        Err(Refusal::Unavailable("no live session host".to_string()))
    }
    /// The slow form of `continue_session`, asked after the same checks; `None` leaves the start to it.
    fn continuation_job(
        &mut self,
        _events: &[Recorded],
        _project: &str,
        _closed: &SessionRecord,
        _message: &str,
    ) -> Option<Job<SessionEnd>> {
        None
    }
    /// Starts a new session of the project with the checked parameters; answers the seq of its `session_created` record.
    fn start_session(
        &mut self,
        _core: &mut Core,
        _project: &str,
        _parameters: Parameters,
        _message: &str,
    ) -> Result<u64, Refusal> {
        Err(Refusal::Unavailable("no live session host".to_string()))
    }
    /// The slow form of `start_session`, asked after the same checks; `None` leaves the start to it.
    fn session_job(
        &mut self,
        _events: &[Recorded],
        _project: &str,
        _parameters: &Parameters,
        _message: &str,
    ) -> Option<Job<SessionEnd>> {
        None
    }
    /// Hands the owner's message to the running session (R-125).
    fn say(&mut self, _session: &str, _text: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable("no live session host".to_string()))
    }
    /// Interrupts the running turn of the session (R-125).
    fn interrupt(&mut self, _session: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable("no live session host".to_string()))
    }
    fn device_cards(&mut self, _events: &[Recorded]) -> Vec<kapel_device::DeviceCard> {
        Vec::new()
    }
    /// The sessions of the project started outside Kapel; the events tell which are Kapel's own (R-009, R-139).
    fn outside(&mut self, _events: &[Recorded], _project: &str) -> Vec<String> {
        Vec::new()
    }
    /// The slow form of `outside`; `None` leaves the query to `outside`.
    fn outside_job(&mut self, _events: &[Recorded], _project: &str) -> Option<Job<Vec<String>>> {
        None
    }
    /// The defaults of a new session of the project; `found` is what the journal gives (R-004).
    fn session_defaults(&mut self, _project: &str, found: kapel_link::SessionDefaults) -> kapel_link::SessionDefaults {
        found
    }
    /// The ids of the code rules of the project.
    fn rules(&mut self, _project: &str) -> Vec<String> {
        Vec::new()
    }
    /// The documents connected to the project.
    fn documents(&mut self, _project: &str) -> Vec<Document> {
        Vec::new()
    }
    /// All kept entries of the conversation of a session, with its present state (R-125).
    fn conversation(&mut self, _session: &str) -> Option<kapel_link::Conversation> {
        None
    }
    /// The project as written in .kapel/project.toml; `None` when it cannot be read.
    fn local_project(&mut self, _project: &str) -> Option<LocalProject> {
        None
    }
    /// The requirements text and the (path, text) files of the main branch (R-148, R-149).
    fn main_texts(&mut self, _project: &str) -> Option<(String, Vec<(String, String)>)> {
        None
    }
    /// The repository of the project.
    fn repository(&mut self, _project: &str) -> Option<String> {
        None
    }
    /// The run list of the running core, which an archive and a device withdraw act on; `None` leaves the list of the backend (R-134, R-137).
    fn runs(&mut self, _events: &[Recorded]) -> Option<RunList> {
        None
    }
    /// Stops the processes of the sessions an archive or the owner closed.
    fn close_sessions(&mut self, _numbers: &[String]) {}
    /// Units the archive took out of the merge queue unmerged; the driver must drop them from its queue.
    fn left_queue(&mut self, _project: &str, _units: &[String]) {}
    /// Called after the owner's yes or no on a version release is journaled, so the program can release or handle the no.
    fn version_answered(&mut self, _core: &mut Core, _project: &str, _version: &str) -> Result<(), Refusal> {
        Ok(())
    }
    /// Called after the owner's first answer on a missing tool is journaled; `install` is true when Kapel installs it.
    fn tool_answered(&mut self, _core: &mut Core, _project: &str, _tool: &str, _install: bool) -> Result<(), Refusal> {
        Ok(())
    }
    fn answer(&mut self, _session: &str, _reply: &kapel_sessions::openrequest::OwnerReply) -> Result<(), Refusal> {
        Err(Refusal::Unavailable("no live session host".to_string()))
    }
}

/// A core with no live facts.
pub struct NoLive;

impl Live for NoLive {}
