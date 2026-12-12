//! The live hook of the pages over the session host: owner answers and closes reach the sessions (R-125, R-139).

use crate::adoptfolder::adopt_unregistered;
use crate::devlist::DeviceList;
use crate::devload::MeasuredLoads;
use crate::host::{Host, Launching};
use crate::ownersession::{OwnerProject, continue_owner, launch_owner};
use crate::ownersessionssh::{
    Far, continuation_launching_ssh, continue_owner_ssh, launch_owner_ssh, owner_launching_ssh,
};
use crate::ownerstops::OwnerStops;
use crate::pagescreation::{
    CreationParts, continue_creation, continues_creation, launch_creation, launch_recorded, register_existing,
};
use crate::pagescreationssh::creation_launching_ssh;
use crate::pagesdevices;
use crate::pagesdocs;
use crate::pagesfolders;
use crate::pagesoutside::OutsideListing;
use crate::pagessshfolders;
use crate::projectfiles::{load_project, load_project_or, read_local};
use crate::runmirror::RunMirror;
use crate::systemsession::launch_system_session;
use crate::toolrun::{Ended, run_install, want_runner};
use crate::windowdevice::WindowDevices;
use crate::wire_rules::load_rules;
use crate::wire_versions::answer_version;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_device::{DeviceCard, Os, SshDevice};
use kapel_env::toolneed::install_command;
use kapel_journal::{Event, Recorded};
use kapel_link::{
    Ask, Conversation, DeviceCheck, DeviceDraft, Document, Folders, Machine, NewProject, SessionDefaults,
};
use kapel_pages::live::{CreationEnd, Job, Live, SessionEnd};
use kapel_pages::sessionactions::Parameters;
use kapel_plan::PlanFile;
use kapel_project::archive::archived;
use kapel_project::projectfolders::project_folders;
use kapel_runs::list::RunList;
use kapel_runs::local::Limiter;
use kapel_sessions::brief_of;
use kapel_sessions::{NewSession, OwnerReply, Registry, SessionRecord};
use kapel_wire::planrebuild::from_journal;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

/// A device that is not an ssh device of the local config has a folder browser only if it is this one.
fn this_device(device: &str) -> Result<(), Refusal> {
    if device == "local" {
        Ok(())
    } else {
        let why = format!("there is no folder browser for the device {device}");
        Err(Refusal::Unavailable(why))
    }
}

/// Journals the creation of `new` by the owner, which the start of its creation session reads (R-111).
fn record_created_project(core: &mut Core, new: &NewProject) -> Result<(), Refusal> {
    let created = json!({"seq": 0, "kind": "project_created", "project": new.name,
        "who": {"role": "owner"}, "data": new});
    let created = serde_json::from_value::<Event>(created).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    let recorded = core.record(created);
    recorded.map(drop).map_err(|e| Refusal::Unavailable(format!("{e:?}")))
}

/// The answer to an added project: a creation session that did not start is journaled and told.
fn added_with_session(core: &mut Core, project: &str, seq: u64, started: Result<(), Refusal>) -> Result<u64, Refusal> {
    let Err(refusal) = started else {
        return Ok(seq);
    };
    let (kind, reason): (fn(String) -> Refusal, String) = match refusal {
        Refusal::Refused(reason) => (Refusal::Refused, reason),
        Refusal::Unavailable(reason) => (Refusal::Unavailable, reason),
    };
    let failed = json!({"seq": 0, "kind": "creation_session_failed", "project": project,
        "who": {"role": "program"}, "data": {"reason": reason}});
    let failed = serde_json::from_value::<Event>(failed).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    // The project is added; a failed append sets the journal fault, which the core keeps.
    drop(core.record(failed));
    Err(kind(format!("added, but its session did not start: {reason}")))
}

/// The new session the owner's `parameters` ask for.
fn asked_session(parameters: Parameters) -> NewSession {
    NewSession {
        device: parameters.device,
        folder: parameters.folder,
        role: parameters.role,
        model: parameters.model,
        effort: parameters.effort,
        permissions: parameters.permissions,
        started_by: None,
    }
}

/// The seq of the `session_created` record of `record`.
fn created_seq(core: &Core, record: &SessionRecord) -> Result<u64, Refusal> {
    let mut newest = core.events_after(0).iter().rev().map(|r| r.event());
    let created =
        newest.find(|e| e.kind == "session_created" && e.who.session.as_deref() == Some(record.number.as_str()));
    created
        .map(|e| e.seq)
        .ok_or_else(|| Refusal::Refused(format!("session {} is not recorded", record.number)))
}

/// The end of a deferred owner session of `project`: it launches and records what the job has prepared.
fn owner_end(parts: Arc<CreationParts>, project: String, launching: Result<Launching, Refusal>) -> SessionEnd {
    Box::new(move |core: &mut Core| {
        // The project may have been archived while the job waited for the device.
        if archived(&project, core.events_after(0)) {
            return Err(Refusal::Unavailable("this core does not serve the project".to_string()));
        }
        let record = launch_recorded(&parts, core, &project, launching?).map_err(Refusal::Refused)?;
        created_seq(core, &record)
    })
}

/// What the pages need of the driver of a further project.
struct Further {
    host: Arc<Host>,
    served: Option<(String, PathBuf)>,
    creation: Option<Arc<CreationParts>>,
}

/// What the hook of a newly served project gives: its host, its name and folder, and its creation parts.
pub type Newly = (Arc<Host>, (String, PathBuf), Arc<CreationParts>);

/// Has a new project of this device served, or gives the reason it cannot be (R-060).
pub type Newcomer = Box<dyn FnMut(&mut Core, &NewProject) -> Result<Newly, String> + Send>;

/// The live facts the session hosts hold; all else keeps the defaults of [`Live`].
pub struct HostLive {
    host: Arc<Host>,
    /// The name and the folder of the served project.
    served: Option<(String, PathBuf)>,
    /// The further served projects, each with its own host (R-060).
    further: Vec<Further>,
    /// Serves a new project of this device before its creation session; without it the first parts start one.
    newcomer: Option<Newcomer>,
    /// The ssh devices of the local config.
    ssh_devices: Vec<SshDevice>,
    /// The device lists of the drivers this was built from; a device connected from the window joins each.
    driver_lists: Vec<DeviceList>,
    /// Where the feed of the run reads what to stop; without it the processes are closed at once.
    stops: Option<OwnerStops>,
    /// What a creation session starts with; without it a new project gets none.
    creation: Option<Arc<CreationParts>>,
    /// The harness listing of the outside sessions; without it none are known.
    outside: Option<Arc<OutsideListing>>,
    /// The loads the device desk measures; without them no device shows a load.
    loads: MeasuredLoads,
    /// The command `claude` and the config text the connect checks this device with; without them it is not checked.
    local_check: Option<(String, String)>,
    /// Where a device of the window form goes; without it none is checked or connected.
    pub window: Option<WindowDevices>,
    /// The run limiter of the local config, read at start; the release checks of a version answer go through it.
    limiter: Limiter,
    /// The installs started by tool answers; each gives the write of its end back to the core.
    installs: Vec<JoinHandle<Ended>>,
}

impl HostLive {
    pub fn new(host: Arc<Host>) -> HostLive {
        HostLive {
            host,
            served: None,
            further: Vec::new(),
            newcomer: None,
            ssh_devices: Vec::new(),
            driver_lists: Vec::new(),
            stops: None,
            creation: None,
            outside: None,
            loads: MeasuredLoads::default(),
            local_check: None,
            window: None,
            limiter: Limiter::default(),
            installs: Vec::new(),
        }
    }

    /// Has this device checked again on connect, as at the first start, with `claude` and `config_text` (R-062).
    pub fn with_local_check(mut self, claude: String, config_text: String) -> HostLive {
        self.local_check = Some((claude, config_text));
        self
    }

    /// Journals the end of every install whose thread has finished; the others stay for a later call.
    fn reap_installs(&mut self, core: &mut Core) {
        let (done, running) = std::mem::take(&mut self.installs)
            .into_iter()
            .partition(|install| install.is_finished());
        self.installs = running;
        for install in done {
            // A thread that panicked gives no end to journal.
            if let Ok(ended) = install.join() {
                ended(core);
            }
        }
    }

    /// Gives the run limiter the full runner is built with (R-152).
    pub fn with_limiter(mut self, limiter: Limiter) -> HostLive {
        self.limiter = limiter;
        self
    }

    /// Names the ssh devices of the local config, whose folders are browsed over ssh (R-142).
    pub fn with_ssh_devices(mut self, devices: Vec<SshDevice>) -> HostLive {
        self.ssh_devices = devices;
        self
    }

    /// Hands the sessions and units an archive stops to the feed of the run (R-134).
    /// Adds the device list of a running driver, which a device connected from the window joins.
    pub fn with_driver_list(mut self, list: DeviceList) -> HostLive {
        self.driver_lists.push(list);
        self
    }

    pub fn with_stops(mut self, stops: OwnerStops) -> HostLive {
        self.stops = Some(stops);
        self
    }

    /// Has a new project get its creation session (R-142).
    pub fn with_creation(mut self, parts: Arc<CreationParts>) -> HostLive {
        self.creation = Some(parts);
        self
    }

    /// Has a new project of this device served by `hook` before its creation session starts (R-142).
    pub fn with_newcomer(mut self, hook: Newcomer) -> HostLive {
        self.newcomer = Some(hook);
        self
    }

    /// Has the sessions outside Kapel listed by the program `claude` (R-009).
    pub fn with_outside(mut self, claude: PathBuf) -> HostLive {
        self.outside = Some(Arc::new(OutsideListing::new(claude)));
        self
    }

    /// Shows the measured loads of the devices on the processes page (R-120).
    pub fn with_loads(mut self, loads: MeasuredLoads) -> HostLive {
        self.loads = loads;
        self
    }

    fn ssh_device(&self, id: &str) -> Option<&SshDevice> {
        self.ssh_devices.iter().find(|device| device.id.as_str() == id)
    }

    /// The ssh device `id` of the local config, with the system its card names.
    fn far(&self, events: &[Recorded], id: &str) -> Option<Far> {
        let device = self.ssh_device(id)?.clone();
        let cards = pagesdevices::cards(events, self.served_name());
        let card = cards.iter().find(|card| card.id == device.id);
        let os = card.map_or(Os::Linux, |card| card.os);
        Some(Far { device, os })
    }

    /// The ssh device an owner session on `device` goes to.
    fn owner_far(&self, events: &[Recorded], device: &str) -> Option<Far> {
        // A session on this device never goes over ssh, even if the local config has an ssh device of that id.
        (device != "local").then(|| self.far(events, device)).flatten()
    }

    /// What a job of an owner session needs; without it the direct hook starts or refuses, with no wait.
    fn far_start(
        &self,
        events: &[Recorded],
        project: &str,
        device: &str,
    ) -> Option<(Arc<CreationParts>, Far, (String, String))> {
        let far = self.owner_far(events, device)?;
        let files = self.owner_files(events, project).ok()?;
        Some((self.creation_of(project)?.clone(), far, files))
    }

    /// The main branch and the plan's brief of the served `project`; refused when its files cannot be loaded (R-077).
    fn owner_files(&self, events: &[Recorded], project: &str) -> Result<(String, String), Refusal> {
        let Some(folder) = self.folder(project) else {
            return Err(Refusal::Unavailable("this core does not serve the project".to_string()));
        };
        let files = load_project_or(folder, |name| from_journal(events, name));
        let files = files.map_err(Refusal::Refused)?;
        Ok((files.file.main_branch, brief_of(&files.plan, None)))
    }

    /// The listing of the folders of `path` on `device`, owning all it needs.
    fn browse(&self, device: &str, path: &str) -> Job<Result<Folders, Refusal>> {
        let path = path.to_string();
        if let Some(far) = self.ssh_device(device).cloned() {
            return Box::new(move || pagessshfolders::list(&far, &path));
        }
        let here = this_device(device);
        Box::new(move || here.and_then(|()| pagesfolders::list(&path)))
    }

    /// The folders of `project` on ssh devices, each with whether the card of its device says windows.
    fn far_folders(&self, events: &[Recorded], project: &str) -> Vec<(SshDevice, bool, String)> {
        let cards = pagesdevices::cards(events, self.served_name());
        let folders = project_folders(project, events).into_iter();
        folders
            .flat_map(|folders| std::iter::once(folders.primary).chain(folders.others))
            .filter_map(|entry| {
                let device = self.ssh_device(&entry.device)?.clone();
                let windows = cards.iter().any(|card| card.id == device.id && card.os == Os::Windows);
                Some((device, windows, entry.folder))
            })
            .collect()
    }

    /// The listing of the outside sessions of `project`, filtered by the sessions of `events` as they are now.
    fn list_outside(&self, events: &[Recorded], project: &str) -> Job<Vec<String>> {
        let Some(listing) = self.outside.clone() else {
            return Box::new(Vec::new);
        };
        let folder = self.folder(project).map(Path::to_path_buf);
        let far = self.far_folders(events, project);
        let registry = Registry::from_events(events);
        Box::new(move || {
            let local = folder.map(|folder| listing.lines(&folder, &registry));
            let mut lines = local.unwrap_or_default();
            for (device, windows, folder) in far {
                lines.extend(listing.far_lines(&device, windows, &folder, &registry));
            }
            lines
        })
    }

    /// Names the project the core serves and its folder, read anew at each use (R-127).
    pub fn with_project(mut self, name: String, folder: PathBuf) -> HostLive {
        self.served = Some((name, folder));
        self
    }

    /// Adds the host of a further driver, with its project, folder and creation parts (R-060).
    pub fn with_further(
        mut self,
        host: Arc<Host>,
        served: Option<(String, PathBuf)>,
        creation: Option<Arc<CreationParts>>,
    ) -> HostLive {
        self.further.push(Further { host, served, creation });
        self
    }

    fn hosts(&self) -> impl Iterator<Item = &Arc<Host>> {
        std::iter::once(&self.host).chain(self.further.iter().map(|further| &further.host))
    }

    /// Gives `order` to the hosts in turn while they answer `unknown`: the first other answer is the holder's.
    fn at_holder(&self, unknown: &str, order: impl Fn(&Host) -> Result<(), String>) -> Result<(), String> {
        let mut outcome = order(&self.host);
        for further in &self.further {
            if outcome.as_ref().is_err_and(|why| why == unknown) {
                outcome = order(&further.host);
            }
        }
        outcome
    }

    /// What a session of `project` starts with: the parts of its own driver, else of the first.
    fn creation_of(&self, project: &str) -> Option<&Arc<CreationParts>> {
        let own = self.further.iter().find(|further| {
            let served = further.served.as_ref();
            served.is_some_and(|(name, _)| name == project)
        });
        own.map_or(self.creation.as_ref(), |further| further.creation.as_ref())
    }

    /// Whether the hook is to serve the project of `new` before its creation session starts.
    fn awaits_newcomer(&self, new: &NewProject) -> bool {
        let known = new.device == "local" || self.ssh_device(&new.device).is_some();
        self.newcomer.is_some() && known && self.folder(&new.name).is_none()
    }

    fn served_name(&self) -> Option<&str> {
        self.served.as_ref().map(|(name, _)| name.as_str())
    }

    /// The folder of `project`, if it is a served one.
    fn folder(&self, project: &str) -> Option<&Path> {
        let further = self.further.iter().filter_map(|further| further.served.as_ref());
        let mut served = self.served.iter().chain(further);
        let (_, folder) = served.find(|(name, _)| name == project)?;
        Some(folder.as_path())
    }

    /// Has `launching` start an owner session of the served `project`; answers the seq of its `session_created` record.
    fn owner_session(
        &self,
        core: &mut Core,
        project: &str,
        launching: impl FnOnce(&CreationParts, &mut Core, OwnerProject) -> Result<SessionRecord, Refusal>,
    ) -> Result<u64, Refusal> {
        let Some(parts) = self.creation_of(project) else {
            return Err(Refusal::Unavailable("no live session host".to_string()));
        };
        let (main_branch, plan) = &self.owner_files(core.events_after(0), project)?;
        let owned = OwnerProject {
            name: project,
            main_branch,
            plan,
        };
        let record = launching(parts, core, owned)?;
        created_seq(core, &record)
    }
}

impl Live for HostLive {
    fn check_device(&mut self, draft: &DeviceDraft) -> Result<DeviceCheck, Refusal> {
        match self.check_device_job(draft) {
            Some(job) => job(),
            None => Err(Refusal::Unavailable("no device probe here".to_string())),
        }
    }

    fn check_device_job(&mut self, draft: &DeviceDraft) -> Option<Job<Result<DeviceCheck, Refusal>>> {
        let (window, draft) = (self.window.clone()?, draft.clone());
        Some(Box::new(move || window.check(&draft).map_err(Refusal::Refused)))
    }

    fn connect_device(&mut self, core: &mut Core, draft: &DeviceDraft) -> Result<u64, Refusal> {
        let Some(window) = &self.window else {
            return Err(Refusal::Unavailable("no device connector here".to_string()));
        };
        let (seq, device) = window.connect(core, draft).map_err(Refusal::Refused)?;
        for list in &self.driver_lists {
            list.push(device.clone());
        }
        self.ssh_devices.push(device);
        Ok(seq)
    }

    fn admit_device(&mut self, core: &mut Core, device: &str, projects: &[String]) -> Result<(), Refusal> {
        let Some(window) = &self.window else {
            return Err(Refusal::Unavailable("no device connector here".to_string()));
        };
        let known = |name: &String| {
            core.events_after(0)
                .iter()
                .any(|r| r.event().kind == "project_registered" && r.event().project == *name)
        };
        if let Some(unknown) = projects.iter().find(|name| !known(name)) {
            return Err(Refusal::Refused(format!("project {unknown} is not registered")));
        }
        window
            .admit(core, &self.driver_lists, device, projects)
            .map(drop)
            .map_err(Refusal::Refused)
    }

    fn recheck_local(&mut self, core: &mut Core) {
        self.reap_installs(core);
        let Some((claude, config)) = &self.local_check else {
            return;
        };
        if let Err(error) = crate::localready::check(core, claude, config) {
            eprintln!("kapel serve: the local device is not checked: {error}");
        }
    }

    fn connection_dir_set(&mut self, connection: &str, dir: &str) {
        for host in self.hosts() {
            host.set_connection_dir(connection, dir);
        }
    }

    fn folder_fit(&mut self, new: &NewProject) -> Result<(), Refusal> {
        if new.device != "local" {
            return Ok(());
        }
        crate::seedfolder::fit(Path::new(&new.folder), &new.name)
            .map_err(|reason| Refusal::Refused(format!("the folder cannot be used: {reason}")))
    }

    fn plan(&mut self, project: &str) -> Option<PlanFile> {
        load_project(self.folder(project)?).ok().map(|files| files.plan)
    }

    fn outside(&mut self, events: &[Recorded], project: &str) -> Vec<String> {
        self.list_outside(events, project)()
    }

    fn outside_job(&mut self, events: &[Recorded], project: &str) -> Option<Job<Vec<String>>> {
        Some(self.list_outside(events, project))
    }

    /// The model and effort are the center settings of the served project (R-004, R-013).
    fn session_defaults(&mut self, project: &str, mut found: SessionDefaults) -> SessionDefaults {
        if let Some(parts) = &self.creation
            && self.served_name() == Some(project)
        {
            found.model.clone_from(&parts.model);
            if let Ok(serde_json::Value::String(effort)) = serde_json::to_value(parts.effort) {
                found.effort = effort;
            }
        }
        if let Some(folder) = self.folder(project)
            && found.folder.is_empty()
        {
            found.folder = folder.display().to_string();
        }
        found
    }

    fn rules(&mut self, project: &str) -> Vec<String> {
        let ids = || {
            let (repo, file) = read_local(self.folder(project)?).ok()?;
            let loaded = load_rules(&repo, &file).ok()?;
            Some(loaded.rules.rules().iter().map(|rule| rule.id.clone()).collect())
        };
        ids().unwrap_or_default()
    }

    fn documents(&mut self, project: &str) -> Vec<Document> {
        self.folder(project).map(pagesdocs::documents).unwrap_or_default()
    }

    fn local_project(&mut self, project: &str) -> Option<kapel_project::localproject::LocalProject> {
        read_local(self.folder(project)?).ok().map(|(_, file)| file)
    }

    fn main_texts(&mut self, project: &str) -> Option<(String, Vec<(String, String)>)> {
        let (repo, file) = read_local(self.folder(project)?).ok()?;
        let requirements = std::fs::read_to_string(repo.join(&file.requirements)).ok()?;
        let mut git = std::process::Command::new("git");
        let listed = git.args(["ls-files", "-z"]).current_dir(&repo).output().ok()?;
        if !listed.status.success() {
            return None;
        }
        let mut files = Vec::new();
        for path in listed.stdout.split(|byte| *byte == 0).filter(|path| !path.is_empty()) {
            let Ok(path) = std::str::from_utf8(path) else {
                continue;
            };
            let full = repo.join(path);
            // A link could lead out of the checkout and a submodule is a folder: neither is a text of it.
            let found = std::fs::symlink_metadata(&full).ok()?;
            if !found.is_file() || found.len() >= 200 * 1024 {
                continue;
            }
            if let Ok(text) = String::from_utf8(std::fs::read(&full).ok()?) {
                files.push((path.to_string(), text));
            }
        }
        Some((requirements, files))
    }

    fn repository(&mut self, project: &str) -> Option<String> {
        self.folder(project).and_then(pagesdocs::repository)
    }

    fn asks(&mut self, session: &str) -> Vec<Ask> {
        let mut asked = self.hosts().map(|host| host.asks(session));
        asked.find(|asks| !asks.is_empty()).unwrap_or_default()
    }

    fn conversation(&mut self, session: &str) -> Option<Conversation> {
        // A host that only keeps the file of a session of another host must not answer first.
        let holder = self.hosts().find(|host| host.runs(session));
        holder
            .and_then(|host| host.talk(session))
            .or_else(|| self.hosts().find_map(|host| host.talk(session)))
    }

    fn say(&mut self, session: &str, text: &str) -> Result<(), Refusal> {
        let unknown = format!("session {session} is finished");
        let said = self.at_holder(&unknown, |host| host.say(session, text));
        said.map_err(Refusal::Refused)
    }

    fn interrupt(&mut self, session: &str) -> Result<(), Refusal> {
        let unknown = format!("session {session} is finished");
        let interrupted = self.at_holder(&unknown, |host| host.interrupt(session));
        interrupted.map_err(Refusal::Refused)
    }

    fn machines(&mut self, events: &[Recorded]) -> Vec<Machine> {
        pagesdevices::machines(events, self.served_name(), &self.loads.snapshot())
    }

    fn runs(&mut self, events: &[Recorded]) -> Option<RunList> {
        Some(RunMirror::of_all_projects(events).list)
    }

    fn device_cards(&mut self, events: &[Recorded]) -> Vec<DeviceCard> {
        pagesdevices::cards(events, self.served_name())
    }

    fn folders(&mut self, device: &str, path: &str) -> Result<Folders, Refusal> {
        self.browse(device, path)()
    }

    fn folders_job(&mut self, device: &str, path: &str) -> Option<Job<Result<Folders, Refusal>>> {
        Some(self.browse(device, path))
    }

    fn create_folder(&mut self, device: &str, path: &str) -> Result<(), Refusal> {
        if let Some(far) = self.ssh_device(device) {
            return pagessshfolders::create(far, path);
        }
        this_device(device)?;
        pagesfolders::create(path)
    }

    fn create_folder_job(&mut self, device: &str, path: &str) -> Option<Job<Result<(), Refusal>>> {
        let far = self.ssh_device(device)?.clone();
        let path = path.to_string();
        Some(Box::new(move || pagessshfolders::create(&far, &path)))
    }

    fn add_project(
        &mut self,
        core: &mut Core,
        folder: &str,
        device: &str,
        connection: &str,
        system: &str,
    ) -> Result<u64, Refusal> {
        let far = self.ssh_device(device);
        if device != "local" && far.is_none() {
            return Err(Refusal::Refused(format!("the device {device} is unknown")));
        }
        let adopted = device == "local"
            && adopt_unregistered(Path::new(folder), core.events_after(0)).map_err(Refusal::Refused)?;
        let mut new = NewProject {
            name: String::new(),
            connection: connection.to_string(),
            device: device.to_string(),
            folder: folder.to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: system.to_string(),
            idea: String::new(),
        };
        let seq = register_existing(core, far, &mut new)?;
        if adopted {
            record_created_project(core, &new)?;
            // The start takes the newcomer hook itself.
            let started = self.start_creation_session(core, &new);
            return added_with_session(core, &new.name, seq, started);
        }
        if self.awaits_newcomer(&new)
            && let Some(hook) = &mut self.newcomer
        {
            let (host, served, parts) = hook(core, &new)
                .map_err(|why| Refusal::Refused(format!("the project is added, but not served: {why}")))?;
            self.further.push(Further {
                host,
                served: Some(served),
                creation: Some(parts),
            });
        }
        Ok(seq)
    }

    fn start_creation_session(&mut self, core: &mut Core, new: &NewProject) -> Result<(), Refusal> {
        if self.awaits_newcomer(new)
            && let Some(hook) = &mut self.newcomer
        {
            let (host, served, parts) = hook(core, new).map_err(Refusal::Refused)?;
            // It stays served if the launch fails: the hook has already taken it on.
            self.further.push(Further {
                host,
                served: Some(served),
                creation: Some(parts.clone()),
            });
            if new.device == "local" {
                return launch_creation(&parts, core, new).map(drop).map_err(Refusal::Refused);
            }
        }
        if let Some(job) = self.creation_job(core.events_after(0), new) {
            return job()(core);
        }
        let Some(parts) = &self.creation else {
            return Err(Refusal::Unavailable("no live session host".to_string()));
        };
        // It refuses every device but this one.
        launch_creation(parts, core, new).map(drop).map_err(Refusal::Refused)
    }

    /// Only an ssh device has a job: all that waits for the device is done in it, the end only launches and records.
    fn creation_job(&mut self, events: &[Recorded], new: &NewProject) -> Option<Job<CreationEnd>> {
        // The hook needs the core, even if the local config has an ssh device of the id local.
        if self.awaits_newcomer(new) {
            return None;
        }
        let parts = self.creation_of(&new.name).cloned()?;
        let Far { device, os } = self.far(events, &new.device)?;
        let (events, new) = (events.to_vec(), new.clone());
        Some(Box::new(move || {
            let launching = creation_launching_ssh(&parts, &events, &new, &device, os);
            Box::new(move |core: &mut Core| {
                let started = launch_recorded(&parts, core, &new.name, launching?);
                started.map(drop).map_err(Refusal::Refused)
            })
        }))
    }

    /// The session works in a folder of its own among the unit folders of the served project (R-011).
    fn start_system_session(
        &mut self,
        core: &mut Core,
        system: Option<&str>,
        instruction: &str,
    ) -> Result<u64, Refusal> {
        let (Some(parts), Some((_, folder))) = (&self.creation, &self.served) else {
            return Err(Refusal::Unavailable(
                "no live session host or served project".to_string(),
            ));
        };
        let files = load_project_or(folder, |name| from_journal(core.events_after(0), name));
        let files = files.map_err(Refusal::Refused)?;
        launch_system_session(parts, core, &files.units, system, instruction).map_err(Refusal::Refused)
    }

    fn start_session(
        &mut self,
        core: &mut Core,
        project: &str,
        parameters: Parameters,
        message: &str,
    ) -> Result<u64, Refusal> {
        let new = asked_session(parameters);
        let far = self.owner_far(core.events_after(0), &new.device);
        // Without an ssh device of that name the local launch refuses every device but this one.
        self.owner_session(core, project, |parts, core, project| match far {
            Some(far) => launch_owner_ssh(parts, core, project, new, message, &far),
            None => launch_owner(parts, core, project, new, message).map_err(Refusal::Refused),
        })
    }

    /// Only an ssh device has a job: all that waits for the device is done in it.
    fn session_job(
        &mut self,
        events: &[Recorded],
        project: &str,
        parameters: &Parameters,
        message: &str,
    ) -> Option<Job<SessionEnd>> {
        let new = asked_session(parameters.clone());
        let (parts, far, (main_branch, plan)) = self.far_start(events, project, &new.device)?;
        let (events, project, message) = (events.to_vec(), project.to_string(), message.to_string());
        Some(Box::new(move || {
            let owned = OwnerProject {
                name: &project,
                main_branch: &main_branch,
                plan: &plan,
            };
            let launching = owner_launching_ssh(&parts, &events, owned, new, &message, &far);
            owner_end(parts, project, launching)
        }))
    }

    /// As `session_job`, for the continuation of a session of an ssh device.
    fn continuation_job(
        &mut self,
        events: &[Recorded],
        project: &str,
        closed: &SessionRecord,
        message: &str,
    ) -> Option<Job<SessionEnd>> {
        let (parts, far, (main_branch, plan)) = self.far_start(events, project, &closed.device)?;
        let (events, project, message) = (events.to_vec(), project.to_string(), message.to_string());
        let closed = closed.clone();
        Some(Box::new(move || {
            let owned = OwnerProject {
                name: &project,
                main_branch: &main_branch,
                plan: &plan,
            };
            let launching = continuation_launching_ssh(&parts, &events, owned, closed, &message, &far);
            owner_end(parts, project, launching)
        }))
    }

    fn continue_session(
        &mut self,
        core: &mut Core,
        project: &str,
        closed: SessionRecord,
        message: &str,
    ) -> Result<u64, Refusal> {
        // It needs no loaded project files: a new project may have none yet.
        if continues_creation(&closed) {
            let Some(parts) = self.creation_of(project) else {
                return Err(Refusal::Unavailable("no live session host".to_string()));
            };
            let record = continue_creation(parts, core, project, closed, message).map_err(Refusal::Refused)?;
            return created_seq(core, &record);
        }
        let far = self.owner_far(core.events_after(0), &closed.device);
        self.owner_session(core, project, |parts, core, project| match far {
            Some(far) => continue_owner_ssh(parts, core, project, closed, message, &far),
            None => continue_owner(parts, core, project, closed, message).map_err(Refusal::Refused),
        })
    }

    fn version_answered(&mut self, core: &mut Core, project: &str, version: &str) -> Result<(), Refusal> {
        self.reap_installs(core);
        let Some(folder) = self.folder(project) else {
            return Err(Refusal::Unavailable("this core does not serve the project".to_string()));
        };
        // A yes is carried out by the feed of the project (releasejob): the release checks may take long.
        let yes = version.parse().ok();
        let yes = yes.and_then(|v| kapel_reqs::releaselog::latest_version_word(core.events_after(0), project, v));
        if yes.is_some_and(|w| w.verdict == Some(kapel_word::Verdict::Yes)) {
            return Ok(());
        }
        let files = load_project_or(folder, |name| from_journal(core.events_after(0), name));
        let files = files.map_err(Refusal::Refused)?;
        answer_version(core, &files.file, &files.repo, version, &self.limiter).map_err(Refusal::Refused)?;
        Ok(())
    }

    fn tool_answered(&mut self, core: &mut Core, project: &str, tool: &str, install: bool) -> Result<(), Refusal> {
        self.reap_installs(core);
        if self.folder(project).is_none() {
            return Err(Refusal::Unavailable("this core does not serve the project".to_string()));
        }
        if let (true, Some([])) = (install, install_command(tool)) {
            // No command: the runner joins the gate environment, and the gate is queued again as for any install.
            let data_home = kapel_runs::sandbox::Sandbox::default().host.data_home;
            want_runner(core, &data_home, project, tool);
        } else if let (true, Some(command)) = (install, install_command(tool)) {
            // The install ends in its thread; the feed of the stops, or a later hook, journals its end.
            let install = run_install(core, project, tool, command, &self.limiter);
            match &self.stops {
                Some(stops) => stops.hand_installs(vec![install]),
                None => self.installs.push(install),
            }
        }
        Ok(())
    }

    fn answer(&mut self, session: &str, reply: &OwnerReply) -> Result<(), Refusal> {
        // The host tells a missing session apart only by this text.
        let unknown = format!("there is no live session {session}");
        let answered = self.at_holder(&unknown, |host| host.answer(session, reply.clone()));
        answered.map_err(|why| {
            if why == unknown {
                Refusal::Unavailable(why)
            } else {
                Refusal::Refused(why)
            }
        })
    }

    fn close_sessions(&mut self, numbers: &[String]) {
        if let Some(stops) = &self.stops {
            // The feed closes them, so that it does not take their end for a lost session.
            stops.close_sessions(numbers);
            return;
        }
        // A host passes over a number it does not hold.
        for host in self.hosts() {
            numbers.iter().for_each(|number| host.close(number));
        }
    }

    fn left_queue(&mut self, project: &str, units: &[String]) {
        if let Some(stops) = &self.stops {
            let left = units.iter().map(|unit| (project.to_owned(), unit.clone()));
            stops.left_queue(&left.collect::<Vec<_>>());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Seen;
    use crate::pagescreation::creation_start;
    use crate::remoteclone::core_git;
    #[cfg(unix)]
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use crate::seedfolder::AS_KAPEL;
    use crate::serve::tests::sample;
    use crate::sessiontask::tests::launching_script;
    use crate::wire_register::register_event;
    use kapel_claude::Incoming;
    use kapel_core::pages::Pages;
    #[cfg(unix)]
    use kapel_journal::Who;
    #[cfg(unix)]
    use kapel_model::Role;
    use kapel_pages::backend::Backend;
    #[cfg(unix)]
    use kapel_project::archive::archive_project;
    use kapel_project::card::ProjectKind;
    use kapel_runs::run::{Requirements, RunId, RunKind};
    use kapel_sessions::Effort;
    #[cfg(unix)]
    use kapel_sessions::Permissions;
    use kapel_sessions::created_event;
    use kapel_system::connection::{Connection, added_event};
    use kapel_system::shipped::DEFAULT_SYSTEM;
    use kapel_wire::planjournal::record_plan_file;
    use kapel_wire::runevents::record_run_queued_with;
    use std::time::{Duration, Instant};
    #[cfg(target_os = "linux")]
    use {
        crate::wire_versions::tests::with_system,
        kapel_wire::versions::publish_version_noted,
        kapel_wire::word::record_word,
        kapel_word::{OwnerWord, Subject, Verdict, WordKind},
    };

    /// A stand-in script that asks a question on a user message and answers each reply with an echo.
    const ASKING: &str = concat!(
        "serve\n",
        "on\t\"type\":\"user\"\tprint\t{\"type\":\"control_request\",\"request_id\":\"q1\",",
        "\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"AskUserQuestion\",\"input\":{\"questions\":",
        "[{\"question\":\"a?\",\"options\":[{\"label\":\"Blue\"},{\"label\":\"Red\"}],\"multiSelect\":true}]}}}\n",
        "on\t\"answers\":{\"a?\":\"Blue\"}\tprint\t{\"type\":\"echo\",\"got\":\"Blue\"}\n",
    );

    /// Polls the host until it has shown `count` events.
    fn polled(host: &Host, count: usize) -> Vec<Seen> {
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut seen = Vec::new();
        while seen.len() < count && Instant::now() < deadline {
            seen.extend(host.drain().into_iter().map(|event| event.seen));
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    #[test]
    fn answers_and_closes_reach_the_hosted_session() -> Result<(), Box<dyn std::error::Error>> {
        let host = Arc::new(Host::new()?);
        host.launch(launching_script(ASKING)?)?;
        let asked = polled(&host, 1);
        assert!(matches!(asked.as_slice(), [Seen::Line(Incoming::CanUseTool { .. })]));
        let mut live = HostLive::new(host.clone());
        let question = Ask {
            question: "a?".into(),
            options: vec!["Blue".into(), "Red".into()],
            multi: true,
            descriptions: Vec::new(),
        };
        assert_eq!(live.asks("7"), [question]);
        let unknown = live.answer("8", &OwnerReply::Allow);
        assert_eq!(unknown, Err(Refusal::Unavailable("there is no live session 8".into())));
        let refused = live.answer("7", &OwnerReply::Allow);
        assert_eq!(refused, Err(Refusal::Refused("a question needs a text answer".into())));
        assert_eq!(live.answer("7", &OwnerReply::Text("Blue".into())), Ok(()));
        assert_eq!(live.asks("7"), []);
        let seen = polled(&host, 2);
        assert!(matches!(
            seen.as_slice(),
            [Seen::Answered, Seen::Line(Incoming::Other(echo))] if echo.to_string().contains("Blue")
        ));
        live.close_sessions(&["7".into()]);
        assert!(matches!(polled(&host, 1).as_slice(), [Seen::Closed(None)]));
        Ok(())
    }

    #[test]
    fn a_session_of_the_second_host_is_open_though_the_first_keeps_its_file() -> Result<(), Box<dyn std::error::Error>>
    {
        let (dir, repo) = sample("pageskeptsecond")?;
        let kept = dir.0.join("transcripts");
        let second = Arc::new(Host::with_transcript_folder(&kept)?);
        let mut l = launching_script(ASKING)?;
        l.tag.record.number = "creation-7".into();
        l.tag.unit = String::new();
        second.launch(l)?;
        assert_eq!(polled(&second, 1).len(), 1);
        let served = Some(("other".to_string(), repo));
        let first = Arc::new(Host::with_transcript_folder(&kept)?);
        let mut live = HostLive::new(first.clone()).with_further(second.clone(), served, None);
        assert!(first.talk("creation-7").is_some_and(|talk| !talk.open));
        assert!(live.conversation("creation-7").is_some_and(|talk| talk.open));
        live.close_sessions(&["creation-7".into()]);
        assert!(matches!(polled(&second, 1).as_slice(), [Seen::Closed(None)]));
        Ok(())
    }

    #[test]
    fn an_interrupt_reaches_the_holding_host_and_an_unknown_session_is_refused()
    -> Result<(), Box<dyn std::error::Error>> {
        let second = Arc::new(Host::new()?);
        let script = concat!(
            "serve\n",
            "on\t\"subtype\":\"interrupt\"\tprint\t{\"type\":\"echo\",\"got\":\"interrupt\"}\n",
        );
        second.launch(launching_script(script)?)?;
        let mut live = HostLive::new(Arc::new(Host::new()?)).with_further(second.clone(), None, None);
        let unknown = Refusal::Refused("session 8 is finished".into());
        assert_eq!(live.interrupt("8"), Err(unknown));
        assert_eq!(live.interrupt("7"), Ok(()));
        let seen = polled(&second, 1);
        assert!(matches!(
            seen.as_slice(),
            [Seen::Line(Incoming::Other(echo))] if echo["got"] == "interrupt"
        ));
        Ok(())
    }

    #[test]
    fn a_login_folder_of_the_owner_reaches_every_host() -> Result<(), Box<dyn std::error::Error>> {
        let second = Arc::new(Host::new()?);
        let mut live = HostLive::new(Arc::new(Host::new()?)).with_further(second.clone(), None, None);
        live.connection_dir_set("work", "/login/work");
        assert_eq!(second.connection_dir(Some("work")).as_deref(), Some("/login/work"));
        assert_eq!(live.host.connection_dir(Some("work")).as_deref(), Some("/login/work"));
        Ok(())
    }

    #[test]
    fn an_ask_of_a_session_of_the_second_project_is_listed_and_answered() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, repo) = sample("pagessecond")?;
        let second = Arc::new(Host::new()?);
        second.launch(launching_script(ASKING)?)?;
        assert_eq!(polled(&second, 1).len(), 1);
        let served = Some(("other".to_string(), repo));
        let mut live = HostLive::new(Arc::new(Host::new()?)).with_further(second.clone(), served, None);
        let units = live.plan("other").map(|plan| plan.units.len());
        assert_eq!(units, Some(1));
        let asked: Vec<_> = live.asks("7").into_iter().map(|ask| ask.question).collect();
        assert_eq!(asked, ["a?"]);
        assert!(live.conversation("7").is_some());
        assert_eq!(live.answer("7", &OwnerReply::Text("Blue".into())), Ok(()));
        assert_eq!(live.asks("7"), []);
        assert_eq!(polled(&second, 2).len(), 2);
        let unknown = live.answer("8", &OwnerReply::Allow);
        assert_eq!(unknown, Err(Refusal::Unavailable("there is no live session 8".into())));
        live.close_sessions(&["7".into()]);
        assert!(matches!(polled(&second, 1).as_slice(), [Seen::Closed(None)]));
        Ok(())
    }

    #[test]
    fn a_folder_inside_another_repository_is_refused_and_nothing_is_recorded() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = crate::testdir::TestDir::new("kapel-pageslive", "fit")?;
        let git = std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .current_dir(&*dir)
            .status()?;
        assert!(git.success());
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let inside = dir.join("sub");
        let new = NewProject {
            name: "p".into(),
            connection: "c".into(),
            device: "local".into(),
            folder: inside.to_string_lossy().into_owned(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let before = core.events_after(0).len();
        let mut live = HostLive::new(Arc::new(Host::new()?));
        let done = kapel_pages::create::create(&mut core, &mut live, &new);
        assert!(matches!(&done, Err(Refusal::Refused(why))
            if why.starts_with("the folder cannot be used: the folder is inside another git repository")));
        assert_eq!(core.events_after(0).len(), before);
        let far = NewProject {
            device: "d1".into(),
            ..new
        };
        assert_eq!(live.folder_fit(&far), Ok(()));
        Ok(())
    }

    #[test]
    fn an_added_ordinary_repository_is_created_and_gets_a_creation_session() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::testdir::TestDir::new("kapel-pageslive", "adopted")?;
        let repo = dir.join("ordinary");
        std::fs::create_dir_all(&repo)?;
        core_git(&repo, &["init", "-q", "-b", "main"])?;
        let commit = ["commit", "-q", "--allow-empty", "-m", "x"];
        core_git(&repo, &[&AS_KAPEL[..], &commit].concat())?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        core.record(added_event(&Connection {
            name: "conn-a".into(),
            harness: "claude_code".into(),
            login: "work".into(),
            device: "local".into(),
        }))?;
        let claude = crate::standin::install(&dir, "claude", "read\nread\n")?;
        let host = Arc::new(Host::with_transcript_folder(dir.join("transcripts"))?);
        let parts = Arc::new(CreationParts {
            host: host.clone(),
            claude: claude.to_string_lossy().into_owned(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        });
        let mut live = HostLive::new(host.clone()).with_creation(parts);
        let folder = repo.to_string_lossy();
        let added = live.add_project(&mut core, &folder, "local", "conn-a", DEFAULT_SYSTEM);
        let seq = added.map_err(|e| format!("{e:?}"))?;
        let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
        let of = |kind: &str| events.iter().find(|e| e.kind == kind && e.project == "ordinary");
        assert_eq!(of("project_registered").map(|e| e.seq), Some(seq));
        let created = of("project_created").ok_or("not created")?;
        let data: NewProject = serde_json::from_value(created.data.clone().ok_or("no data")?)?;
        assert_eq!((data.name.as_str(), data.system.as_str()), ("ordinary", DEFAULT_SYSTEM));
        assert!(!polled(&host, 1).is_empty());
        assert!(of("session_created").is_some());
        Ok(())
    }

    #[test]
    fn an_admitted_project_shows_on_the_pool_card_and_an_unknown_one_is_refused()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::devjournal::card_data;
        use crate::windowdevice::{WindowDevices, write_device};
        use kapel_device::{Kind, Probed, card_from_probe, fit::admits, parse_ssh_devices};
        use kapel_link::DeviceDraft;
        use kapel_wire::device::device_event;

        let dir = crate::testdir::TestDir::new("kapel-pageslive", "admit")?;
        let file = dir.join("config.toml");
        let draft = DeviceDraft {
            name: "dev-a".into(),
            address: "host.example".into(),
            user: "builder".into(),
            key_path: "~/test-key".into(),
            work_folder: "/work".into(),
        };
        write_device(&file, &draft, &dir)?;
        let list = DeviceList::from(parse_ssh_devices(&std::fs::read_to_string(&file)?)?);
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "proj-a", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let probed = Probed {
            os: Os::Linux,
            os_version: "6.1".into(),
            memory_mib: 8192,
            cores: 4,
            cpu_model: "cpu-x".into(),
            programs: Default::default(),
            claude_version: None,
        };
        let id = list.find("dev-a").ok_or("no device")?.id;
        let card = card_from_probe(id, &probed, "1", &[], Kind::Own);
        core.record(device_event("device_added", &card.id, card_data(&card)))?;
        let mut live = HostLive::new(Arc::new(Host::new()?)).with_driver_list(list);
        let one = ["proj-a".to_string()];
        let without = live.admit_device(&mut core, "dev-a", &one);
        assert!(matches!(without, Err(Refusal::Unavailable(_))));
        live.window = Some(WindowDevices {
            file,
            home: dir.to_path_buf(),
            ssh: None,
        });
        let unknown = live.admit_device(&mut core, "dev-a", &["proj-x".to_string()]);
        assert!(matches!(unknown, Err(Refusal::Refused(_))));
        assert!(
            !live
                .device_cards(core.events_after(0))
                .iter()
                .any(|c| admits(c, "proj-a"))
        );
        live.admit_device(&mut core, "dev-a", &one)
            .map_err(|e| format!("{e:?}"))?;
        assert!(
            live.device_cards(core.events_after(0))
                .iter()
                .any(|c| admits(c, "proj-a"))
        );
        Ok(())
    }

    #[test]
    fn main_texts_gives_the_requirements_and_the_tracked_text_files() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, repo) = sample("pagesmaintexts")?;
        let marked = "// R-001\n#[test]\nfn one() {}\n";
        std::fs::write(repo.join("test.rs"), marked)?;
        std::fs::write(repo.join("binary"), [0xff, 0xfe])?;
        std::fs::write(repo.join("large"), "a".repeat(200 * 1024))?;
        let git = std::process::Command::new("git")
            .args(["add", "requirements.md", "test.rs", "binary", "large"])
            .current_dir(&repo)
            .status()?;
        assert!(git.success());
        let served = Some(("other".to_string(), repo));
        let host = Arc::new(Host::new()?);
        let mut live = HostLive::new(host.clone()).with_further(host, served, None);
        let (requirements, files) = live.main_texts("other").ok_or("no texts")?;
        assert_eq!(requirements, "### R-001 One\n");
        let expected = [("requirements.md", "### R-001 One\n"), ("test.rs", marked)];
        assert_eq!(files, expected.map(|(path, text)| (path.to_string(), text.to_string())));
        assert_eq!(live.main_texts("unknown"), None);
        Ok(())
    }

    #[test]
    fn with_stops_an_archive_lands_in_the_stops() -> Result<(), Box<dyn std::error::Error>> {
        let stops = OwnerStops::default();
        let mut live = HostLive::new(Arc::new(Host::new()?)).with_stops(stops.clone());
        live.close_sessions(&["7".into()]);
        live.left_queue("demo", &["U-001".into()]);
        let left = ("demo".to_string(), "U-001".to_string());
        assert_eq!(stops.take(), (vec!["7".to_string()], vec![left]));
        Ok(())
    }

    #[test]
    fn only_the_served_project_has_a_plan_and_takes_a_version_answer() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, repo) = sample("pageslive")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let host = Arc::new(Host::new()?);
        assert_eq!(HostLive::new(host.clone()).plan("demo"), None);
        let mut live = HostLive::new(host).with_project("demo".into(), repo.clone());
        assert_eq!(live.plan("other"), None);
        let units = live.plan("demo").map(|plan| plan.units.len());
        assert_eq!(units, Some(1));
        let unserved = live.version_answered(&mut core, "other", "1.0.0");
        let why = "this core does not serve the project";
        assert_eq!(unserved, Err(Refusal::Unavailable(why.into())));
        let malformed = live.version_answered(&mut core, "demo", "x");
        assert!(matches!(&malformed, Err(Refusal::Refused(text)) if text.contains("not a version number")));
        std::fs::remove_file(repo.join("plan.toml"))?;
        assert_eq!(live.plan("demo"), None);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_yes_on_a_version_answer_returns_at_once_and_releases_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, repo) = sample("pagesbusy")?;
        let git = "git init -q -b main && git -c user.name=t -c user.email=t@localhost \
            -c commit.gpgsign=false commit -qm work --allow-empty && git rev-parse HEAD";
        let made = std::process::Command::new("sh")
            .current_dir(&repo)
            .args(["-c", git])
            .output()?;
        assert!(made.status.success(), "{made:?}");
        let commit = String::from_utf8(made.stdout)?.trim().to_owned();
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        with_system(&mut core, "demo", "stable", "#kapel step: release\ntrue")?;
        let version = publish_version_noted(&mut core, "demo", &commit, &[], &[])?;
        let subject = Subject {
            project: "demo".into(),
            target: version.to_string(),
        };
        let yes = Some(Verdict::Yes);
        let word = OwnerWord::new(WordKind::Version, "yes".into(), subject, 1, yes, None, None);
        record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
        let busy = Limiter {
            prefix: ["sh", "-c", "exit 78"].map(str::to_owned).to_vec(),
            ..Limiter::default()
        };
        let mut live = HostLive::new(Arc::new(Host::new()?))
            .with_project("demo".into(), repo)
            .with_limiter(busy);
        let before = core.events_after(0).len();
        let answered = live.version_answered(&mut core, "demo", &version.to_string());
        assert_eq!(answered, Ok(()));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_tool_answer_installs_only_when_asked_to() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, repo) = sample("pagestool")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let harmless = Limiter {
            prefix: vec!["true".to_owned()],
            ..Limiter::default()
        };
        let mut live = HostLive::new(Arc::new(Host::new()?))
            .with_project("demo".into(), repo)
            .with_limiter(harmless);
        let started = |core: &Core| {
            let events = core.events_after(0);
            events
                .iter()
                .filter(|r| r.event().kind == "tool_install_started")
                .count()
        };
        assert_eq!(live.tool_answered(&mut core, "demo", "cargo-mutants", false), Ok(()));
        assert_eq!(started(&core), 0);
        assert_eq!(live.tool_answered(&mut core, "demo", "cargo-mutants", true), Ok(()));
        assert_eq!(started(&core), 1);
        let unserved = live.tool_answered(&mut core, "other", "cargo-mutants", true);
        assert!(matches!(unserved, Err(Refusal::Unavailable(_))));
        while !live.installs.iter().all(|install| install.is_finished()) {
            std::thread::yield_now();
        }
        assert_eq!(live.tool_answered(&mut core, "demo", "cargo-mutants", false), Ok(()));
        let ended = |core: &Core| {
            let events = core.events_after(0);
            events.iter().filter(|r| r.event().kind == "tool_install_ended").count()
        };
        assert_eq!(ended(&core), 1);
        assert!(live.installs.is_empty());
        Ok(())
    }

    #[test]
    fn without_the_plan_file_rules_are_listed_and_a_version_answer_loads() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, repo) = sample("pagesnoplan")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let plan = load_project(&repo)?.plan;
        record_plan_file(&mut core, "demo", &plan)?;
        std::fs::remove_file(repo.join("plan.toml"))?;
        let mut live = HostLive::new(Arc::new(Host::new()?)).with_project("demo".into(), repo);
        assert!(!live.rules("demo").is_empty());
        let answered = live.version_answered(&mut core, "demo", "x");
        assert!(matches!(&answered, Err(Refusal::Refused(text)) if text.contains("not a version number")));
        Ok(())
    }

    #[test]
    fn without_the_plan_file_a_system_session_start_loads_the_project() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, repo) = sample("pagessystemnoplan")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let plan = load_project(&repo)?.plan;
        record_plan_file(&mut core, "demo", &plan)?;
        std::fs::remove_file(repo.join("plan.toml"))?;
        let host = Arc::new(Host::new()?);
        let parts = CreationParts {
            host: host.clone(),
            claude: "claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let mut live = HostLive::new(host)
            .with_project("demo".into(), repo)
            .with_creation(Arc::new(parts));
        // An unknown system is refused only after the project is loaded, and nothing is launched.
        let started = live.start_system_session(&mut core, Some("web"), "test first");
        assert_eq!(started, Err(Refusal::Refused("there is no system web".into())));
        Ok(())
    }

    #[test]
    fn only_the_served_project_gets_the_served_model_and_effort() -> Result<(), Box<dyn std::error::Error>> {
        let host = Arc::new(Host::new()?);
        let parts = CreationParts {
            host: host.clone(),
            claude: "claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let mut live = HostLive::new(host)
            .with_project("demo".into(), PathBuf::from("served"))
            .with_creation(Arc::new(parts));
        let found = SessionDefaults {
            device: "local".into(),
            folder: "kept".into(),
            role: "executor".into(),
            model: "model-o".into(),
            effort: "high".into(),
            permissions: "plan".into(),
        };
        assert_eq!(live.session_defaults("other", found.clone()), found);
        let served = SessionDefaults {
            model: "model-c".into(),
            effort: "low".into(),
            ..found.clone()
        };
        assert_eq!(live.session_defaults("demo", found), served);
        Ok(())
    }

    #[test]
    fn without_the_parts_a_creation_start_is_unavailable() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, _repo) = sample("pagesnocreation")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let new = NewProject {
            name: "demo".into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: dir.0.display().to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let started = HostLive::new(Arc::new(Host::new()?)).start_creation_session(&mut core, &new);
        assert_eq!(started, Err(Refusal::Unavailable("no live session host".into())));
        Ok(())
    }

    #[test]
    fn a_new_project_of_this_device_is_served_before_its_creation_session() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("pagesnewcomer")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let created =
            serde_json::json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let claude = crate::standin::install(&dir.0, "claude", "read\nread\n")?;
        let fresh = Arc::new(Host::with_transcript_folder(dir.0.join("transcripts"))?);
        let parts = Arc::new(CreationParts {
            host: fresh.clone(),
            claude: claude.to_string_lossy().into_owned(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        });
        let new = NewProject {
            name: "demo".into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: folder.display().to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let kept = dir.0.join("transcripts");
        let first = Arc::new(Host::with_transcript_folder(&kept)?);
        let refusing: Newcomer = Box::new(|_, _| Err("no driver".into()));
        let mut live = HostLive::new(first.clone()).with_newcomer(refusing);
        let refused = live.start_creation_session(&mut core, &new);
        assert_eq!(refused, Err(Refusal::Refused("no driver".into())));
        assert_eq!(live.plan("demo"), None);

        let served = ("demo".to_string(), folder);
        let given: Newly = (fresh.clone(), served, parts);
        let mut live = HostLive::new(first.clone()).with_newcomer(Box::new(move |_, _| Ok(given.clone())));
        assert!(live.creation_job(core.events_after(0), &new).is_none());
        assert_eq!(live.start_creation_session(&mut core, &new), Ok(()));
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let session = events.find(|e| e.kind == "session_created");
        let number = session.and_then(|e| e.who.session.clone()).ok_or("not journaled")?;
        assert!(!polled(&fresh, 1).is_empty());
        assert!(first.talk(&number).is_some_and(|talk| !talk.open));
        assert!(live.conversation(&number).is_some());
        assert_eq!(live.plan("demo").map(|plan| plan.units.len()), Some(1));
        // Once served, the hook is not asked again: this live has no parts of a first driver.
        let again = live.start_creation_session(&mut core, &new);
        assert_eq!(again, Err(Refusal::Unavailable("no live session host".into())));
        Ok(())
    }

    #[test]
    fn a_continued_creation_session_is_a_creation_session_again() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("pagescontinued")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let created =
            serde_json::json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        // It keeps its arguments and each user message, and ends a turn on each.
        let messages = dir.0.join("messages");
        let script = format!(
            "note-args\nserve\non\t\"type\":\"user\"\tsave-line\t{}\nthen\tprint\t{}\n",
            messages.display(),
            r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}"#
        );
        let claude = crate::standin::install(&dir.0, "claude", &script)?;
        let host = Arc::new(Host::new()?);
        let parts = CreationParts {
            host: host.clone(),
            claude: claude.to_string_lossy().into_owned(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let new = NewProject {
            name: "demo".into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: folder.display().to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let closed = creation_start(&parts, core.events_after(0), &new)?.record;
        let mut init = created_event(&closed, "demo");
        init.kind = "session_init".into();
        init.data = serde_json::json!({"harness_session": "h-1"});
        let seq = core.next_seq()?;
        core.record(init.into_event(seq))?;
        let mut live = HostLive::new(host.clone()).with_creation(Arc::new(parts));
        let continued = live.continue_session(&mut core, "demo", closed.clone(), "go on");
        let seq = continued.map_err(|e| format!("{e:?}"))?;
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let event = events.find(|e| e.seq == seq && e.kind == "session_created");
        let data = event.and_then(|e| e.data.clone()).ok_or("not journaled")?;
        let next: SessionRecord = serde_json::from_value(data)?;
        assert!(next.number.starts_with("creation-"), "{}", next.number);
        assert_ne!(next.number, closed.number);
        assert_eq!(next, SessionRecord::resume(&closed, next.number.clone()));
        assert!(matches!(
            polled(&host, 1).as_slice(),
            [Seen::Line(Incoming::Result { .. })]
        ));
        let args = std::fs::read_to_string(format!("{}.seen", claude.display()))?;
        let args: Vec<&str> = args.lines().collect();
        assert!(args.windows(2).any(|pair| pair == ["--resume", "h-1"]), "{args:?}");
        assert!(live.conversation(&next.number).is_some_and(|talk| talk.open));
        assert_eq!(live.say(&next.number, "and then"), Ok(()));
        assert!(matches!(
            polled(&host, 1).as_slice(),
            [Seen::Line(Incoming::Result { .. })]
        ));
        let seen = std::fs::read_to_string(messages)?;
        for part in ["go on", "current template step", "and then"] {
            assert!(seen.contains(part), "{part}: {seen}");
        }
        Ok(())
    }

    // Unix-only: needs a shell or the ssh stand-in.
    #[cfg(unix)]
    #[test]
    fn the_owner_hooks_journal_the_session_of_the_served_project() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("pagesowner")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let host = Arc::new(Host::new()?);
        let claude = dir.0.join("claude");
        // It ends after both lines of the start are read: `initialize` and the first prompt.
        let script = "#!/bin/sh\nread -r line; read -r line\n";
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", write, "sh", script]).arg(&claude);
        assert!(sh.status()?.success());
        let parts = CreationParts {
            host: host.clone(),
            claude: claude.to_string_lossy().into_owned(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let asked = Parameters {
            device: "local".into(),
            folder: folder.display().to_string(),
            role: Role::Executor,
            model: "model-o".into(),
            effort: Effort::High,
            permissions: Permissions::Plan,
        };
        let without = HostLive::new(host.clone())
            .with_project("demo".into(), folder.clone())
            .start_session(&mut core, "demo", asked.clone(), "look");
        assert_eq!(without, Err(Refusal::Unavailable("no live session host".into())));
        let mut live = HostLive::new(host)
            .with_project("demo".into(), folder)
            .with_creation(Arc::new(parts));
        let unserved = live.start_session(&mut core, "other", asked.clone(), "look");
        let why = "this core does not serve the project";
        assert_eq!(unserved, Err(Refusal::Unavailable(why.into())));
        let started = live.start_session(&mut core, "demo", asked.clone(), "look");
        let created = |core: &Core, seq: u64| -> Option<SessionRecord> {
            let mut events = core.events_after(0).iter().map(|r| r.event());
            let event = events.find(|e| e.seq == seq && e.kind == "session_created")?;
            serde_json::from_value(event.data.clone()?).ok()
        };
        let first = created(&core, started.map_err(|e| format!("{e:?}"))?).ok_or("not journaled")?;
        assert_eq!(first.model, "model-o");
        let mut init = created_event(&first, "demo");
        init.kind = "session_init".into();
        init.data = serde_json::json!({"harness_session": "h-1"});
        let seq = core.next_seq()?;
        core.record(init.into_event(seq))?;
        let continued = live.continue_session(&mut core, "demo", first.clone(), "go on");
        let next = created(&core, continued.map_err(|e| format!("{e:?}"))?).ok_or("not journaled")?;
        assert_eq!(next, SessionRecord::resume(&first, next.number.clone()));

        // The stand-in ssh runs the folder check and the session's command here.
        let fixture = Fixture::new("pages-route", LOCAL_SH);
        let mut live = live.with_ssh_devices(vec![fixture.remote().device]);
        let far = Parameters {
            device: "dev-a".into(),
            ..asked.clone()
        };
        let started = live.start_session(&mut core, "demo", far.clone(), "look");
        let first = created(&core, started.map_err(|e| format!("{e:?}"))?).ok_or("not journaled")?;
        assert_eq!(first.device, "dev-a");
        let mut init = created_event(&first, "demo");
        init.kind = "session_init".into();
        init.data = serde_json::json!({"harness_session": "h-2"});
        let seq = core.next_seq()?;
        core.record(init.into_event(seq))?;
        let continued = live.continue_session(&mut core, "demo", first.clone(), "go on");
        let next = created(&core, continued.map_err(|e| format!("{e:?}"))?).ok_or("not journaled")?;
        assert_eq!(next, SessionRecord::resume(&first, next.number.clone()));

        // Only an ssh device of a served project has a job.
        let events = core.events_after(0).to_vec();
        assert!(live.session_job(&events, "demo", &asked, "look").is_none());
        assert!(live.session_job(&events, "other", &far, "look").is_none());
        assert!(live.continuation_job(&events, "demo", &next, "go on").is_some());
        let here = SessionRecord {
            device: "local".into(),
            ..next
        };
        assert!(live.continuation_job(&events, "demo", &here, "go on").is_none());
        let there = dir.0.join("there");
        let later = Parameters {
            folder: there.display().to_string(),
            ..far
        };
        let missing = live.session_job(&events, "demo", &later, "look").ok_or("no job")?;
        let refused = missing()(&mut core);
        assert_eq!(refused, Err(Refusal::Refused("the folder does not exist".into())));
        let job = live.session_job(&events, "demo", &later, "look").ok_or("no job")?;
        // The folder is made after the hook has answered: it is the job that asks the device.
        std::fs::create_dir(&there)?;
        let end = job();
        assert_eq!(core.events_after(0), events);
        let started = end(&mut core);
        let first = created(&core, started.map_err(|e| format!("{e:?}"))?).ok_or("not journaled")?;
        assert_eq!((first.device.as_str(), &first.folder), ("dev-a", &later.folder));
        let mut init = created_event(&first, "demo");
        init.kind = "session_init".into();
        init.data = serde_json::json!({"harness_session": "h-3"});
        let seq = core.next_seq()?;
        core.record(init.into_event(seq))?;
        let events = core.events_after(0).to_vec();
        let job = live
            .continuation_job(&events, "demo", &first, "go on")
            .ok_or("no job")?;
        let end = job();
        assert_eq!(core.events_after(0), events);
        let continued = end(&mut core);
        let next = created(&core, continued.map_err(|e| format!("{e:?}"))?).ok_or("not journaled")?;
        assert_eq!(next, SessionRecord::resume(&first, next.number.clone()));

        // An ssh device of the id local, whose stand-in ssh only fails: the session starts here.
        let failing = Fixture::new("pages-here", "exit 255");
        let mut device = failing.remote().device;
        device.id = "local".to_string().try_into().map_err(|e| format!("{e:?}"))?;
        let mut live = live.with_ssh_devices(vec![device, fixture.remote().device]);
        let started = live.start_session(&mut core, "demo", asked.clone(), "look");
        let here = created(&core, started.map_err(|e| format!("{e:?}"))?).ok_or("not journaled")?;
        assert_eq!(here.device, "local");

        let other = Parameters {
            device: "other".into(),
            ..asked
        };
        let closed = SessionRecord {
            device: "other".into(),
            ..first.clone()
        };
        let before = core.events_after(0).to_vec();
        let refused = Err(Refusal::Refused("a session starts only on local, not on other".into()));
        assert_eq!(live.start_session(&mut core, "demo", other, "look"), refused);
        // It keeps the number of the ssh session, whose harness id is journaled.
        assert_eq!(live.continue_session(&mut core, "demo", closed, "go on"), refused);
        assert_eq!(core.events_after(0), before);

        // An archived project is no longer served: the end of a job refuses and records nothing.
        let owner: Who = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let archive = archive_project("demo", &before, owner).map_err(|e| format!("{e:?}"))?;
        let seq = core.next_seq()?;
        core.record(Event { seq, ..archive })?;
        let after = core.events_after(0).to_vec();
        let job = live.continuation_job(&after, "demo", &first, "go on").ok_or("no job")?;
        assert!(matches!(job()(&mut core), Err(Refusal::Unavailable(_))));
        let job = live.session_job(&after, "demo", &later, "look").ok_or("no job")?;
        assert!(matches!(job()(&mut core), Err(Refusal::Unavailable(_))));
        assert_eq!(core.events_after(0), after);
        Ok(())
    }

    // Unix-only: needs a shell or the ssh stand-in.
    #[cfg(unix)]
    #[test]
    fn an_owner_start_is_refused_when_the_project_files_cannot_be_loaded() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("pagesunloadable")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let host = Arc::new(Host::new()?);
        let parts = CreationParts {
            host: host.clone(),
            claude: "stand-claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let fixture = Fixture::new("pages-unloadable", LOCAL_SH);
        let mut live = HostLive::new(host)
            .with_project("demo".into(), folder.clone())
            .with_creation(Arc::new(parts))
            .with_ssh_devices(vec![fixture.remote().device]);
        let here = Parameters {
            device: "local".into(),
            folder: folder.display().to_string(),
            role: Role::Executor,
            model: "model-o".into(),
            effort: Effort::High,
            permissions: Permissions::Plan,
        };
        let far = Parameters {
            device: "dev-a".into(),
            ..here.clone()
        };
        let events = core.events_after(0).to_vec();
        assert!(live.session_job(&events, "demo", &far, "look").is_some());
        // The journal holds no copy of the plan that would replace the file.
        std::fs::remove_file(folder.join("plan.toml"))?;
        let refused = live.start_session(&mut core, "demo", here, "look");
        assert!(
            matches!(&refused, Err(Refusal::Refused(why)) if why.contains("plan.toml")),
            "{refused:?}"
        );
        assert!(live.session_job(&events, "demo", &far, "look").is_none());
        // No record at all, so no session_created.
        assert_eq!(core.events_after(0), events);
        Ok(())
    }

    #[test]
    fn folders_are_listed_and_created_on_this_device_only() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, _repo) = sample("pagesfolders")?;
        let root = dir.0.join("browsed");
        std::fs::create_dir(&root)?;
        let path = root.display().to_string();
        let made = root.join("new").display().to_string();
        let mut live = HostLive::new(Arc::new(Host::new()?));
        assert_eq!(live.create_folder("local", &made), Ok(()));
        let listed = Folders {
            path: path.clone(),
            entries: vec!["new".into()],
        };
        assert_eq!(live.folders("local", &path), Ok(listed));
        let home = live.folders("local", "").map(|folders| folders.path);
        let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        assert_eq!(home.ok(), std::env::var(var).ok());
        let taken = live.create_folder("local", &made);
        assert_eq!(taken, Err(Refusal::Refused("the name is already taken".into())));
        let other = Refusal::Unavailable("there is no folder browser for the device far".into());
        assert_eq!(live.folders("far", &path), Err(other.clone()));
        assert_eq!(live.create_folder("far", &made), Err(other));
        Ok(())
    }

    /// A journal with the project `demo` and one waiting run of it, pinned to `device` when it is given.
    fn waiting(
        name: &str,
        device: Option<&str>,
    ) -> Result<(crate::testdir::TestDir, Core), Box<dyn std::error::Error>> {
        let dir = crate::testdir::TestDir::new("kapel-pageslive", name)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let who = serde_json::from_value(serde_json::json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        if let Some(id) = device {
            let data = serde_json::json!({"os": "linux", "os_version": "1", "memory_mib": 1024, "cores": 2, "cpu_model": "x",
                "programs": {}, "env_version": "1", "projects": ["demo"], "kind": "own"});
            let added = serde_json::json!({"seq": 0, "kind": "device_added", "project": "demo", "device": id, "data": data, "who": {"role": "program"}});
            core.record(serde_json::from_value(added)?)?;
        }
        let needs = Requirements {
            device: device.map(str::to_owned),
            ..Requirements::default()
        };
        record_run_queued_with(&mut core, "demo", RunId(1), "U-1", RunKind::Short, &needs)?;
        Ok((dir, core))
    }

    fn recorded(core: &Core, kind: &str) -> bool {
        core.events_after(0).iter().any(|r| r.event().kind == kind)
    }

    #[test]
    fn an_archive_cancels_the_waiting_run_of_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = waiting("archive-run", None)?;
        let mut backend = Backend::new(HostLive::new(Arc::new(Host::new()?)));
        let action = kapel_link::Action::ArchiveProject { project: "demo".into() };
        backend.act(&mut core, &action).map_err(|e| format!("{e:?}"))?;
        assert!(recorded(&core, "run_cancelled"));
        Ok(())
    }

    #[test]
    fn a_withdraw_unpins_the_waiting_run_of_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = waiting("withdraw-run", Some("d1"))?;
        let mut backend = Backend::new(HostLive::new(Arc::new(Host::new()?)));
        let action = kapel_link::Action::WithdrawDevice { device: "d1".into() };
        backend.act(&mut core, &action).map_err(|e| format!("{e:?}"))?;
        assert!(recorded(&core, "run_unpinned"));
        Ok(())
    }

    /// A stand-in that asks the three-part question of the creation session of the live check.
    const THREE: &str = concat!(
        "serve\n",
        "on\t\"type\":\"user\"\tprint\t",
        r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which NAMEs are valid?","header":"Names","multiSelect":false,"options":[{"label":"Any","description":"all"},{"label":"Letters","description":"a-z"}]},{"question":"What if NAME is missing?","header":"Missing","multiSelect":false,"options":[{"label":"Error","description":"fail"},{"label":"World","description":"default"}]},{"question":"Which output?","header":"Output","multiSelect":true,"options":[{"label":"Plain","description":"text"},{"label":"Loud","description":"caps"}]}]}}}"#,
        "\non\t\"Which output?\":[\"Plain\"]\tprint\t",
        r#"{"type":"echo","got":"Plain"}"#,
        "\n",
    );

    #[test]
    fn a_three_part_question_of_a_center_is_answered_through_the_page_notification()
    -> Result<(), Box<dyn std::error::Error>> {
        let (dir, _folder) = sample("pagesthree")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let host = Arc::new(Host::new()?);
        host.launch(launching_script(THREE)?)?;
        polled(&host, 1);
        let record = serde_json::json!({
            "number": "7", "device": "d", "folder": "f", "role": "center", "model": "m", "effort": "low",
            "permissions": "default", "variant": "orchestrator", "system": {"name": "web", "package_version": "1"},
            "started_by": null,
        });
        let who = serde_json::json!({"role": "center", "session": "7"});
        for (kind, data) in [
            ("session_created", record.clone()),
            ("session_init", record),
            (
                "owner_request",
                serde_json::json!({"class": "question", "tool": "AskUserQuestion"}),
            ),
            ("permission_request", serde_json::json!({"tool": "AskUserQuestion"})),
        ] {
            let event = serde_json::json!({"seq": 0, "kind": kind, "project": "p", "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
        }
        let mut live = HostLive::new(host.clone());
        let mut backend = Backend::new(HostLive::new(host.clone()));
        let listed = backend.page_at(&core, &kapel_link::Query::Notifications, 0);
        let Ok(kapel_link::Page::Notifications(items)) = listed else {
            return Err("no notifications".into());
        };
        let held: Vec<_> = items.iter().filter(|item| item.id == "session/7").collect();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].questions.len(), 3);
        assert_eq!(held[0].questions[2].options, ["Plain", "Loud"]);
        let asks = live.asks("7");
        assert_eq!(asks.len(), 3);
        let answers = asks
            .iter()
            .map(|ask| (ask.question.clone(), vec![ask.options[0].clone()]))
            .collect();
        let reply = kapel_link::Reply::Answers { answers };
        let done = kapel_pages::answer::answer(&mut core, &mut live, "session/7", &reply, 9);
        done.map_err(|e| format!("{e:?}"))?;
        assert_eq!(live.asks("7"), []);
        let seen = polled(&host, 2);
        assert!(
            matches!(seen.as_slice(), [Seen::Answered, Seen::Line(Incoming::Other(echo))]
            if echo.to_string().contains("Plain"))
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_device_connected_from_the_window_joins_the_list_of_a_driver() -> Result<(), Box<dyn std::error::Error>> {
        use crate::remoteconnect::tests::{CLAUDE_LINE, Stand};
        use crate::windowdevice::WindowDevices;

        let host = Arc::new(Host::new()?);
        let (done, waited) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let stand = Stand::new("pageswindow", CLAUDE_LINE);
            let mut core = stand.journal();
            let list = DeviceList::default();
            let mut live = HostLive::new(host).with_driver_list(list.clone());
            live.window = Some(WindowDevices {
                file: stand.0.join("config.toml"),
                home: stand.0.to_path_buf(),
                ssh: stand.0.join("ssh").to_str().map(String::from),
            });
            let draft = DeviceDraft {
                name: "dev-a".into(),
                address: "host.example".into(),
                user: "builder".into(),
                key_path: "~/test-key".into(),
                work_folder: "/work".into(),
            };
            let connected = live.connect_device(&mut core, &draft);
            drop(done.send((connected, list.find("dev-a").is_some(), live.ssh_devices.len())));
        });
        let (connected, in_driver, own) = waited.recv_timeout(Duration::from_secs(120))?;
        assert!(connected.is_ok(), "{connected:?}");
        assert!(in_driver && own == 1);
        Ok(())
    }
}
