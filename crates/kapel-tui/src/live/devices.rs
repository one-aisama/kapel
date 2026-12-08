//! The live devices and Processes page: the devices and machines of the link, its jobs and their journal (R-120).

mod attempt;
mod journal;
mod run;

use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local};
use kapel_link::{Action, DeviceRow, FinishedJob, JobKind, JobOutcome, LinkError, Page, Query};

use super::Live;
use crate::data::Refusal;
use crate::data::devices::{DeviceCheck, DeviceDraft, DeviceInfo, DeviceSource, Presence};
use crate::data::processes::attempt::AttemptDetails;
use crate::data::processes::journal::UnitJournal;
use crate::data::processes::run::RunDetails;
use crate::data::processes::{Job, JobState, Machine, ProcessSource};
use crate::text::{fill, t};

/// The state of the link under which a device is withdrawn.
const WITHDRAWN: &str = "retired";

/// Where the state of the link puts a device that is not withdrawn.
fn presence(state: &str) -> Presence {
    match state {
        "in_pool" => Presence::Online,
        "checking" => Presence::Checking,
        "vanished" => Presence::Vanished,
        _ => Presence::Unknown,
    }
}

/// A machine of the link; a figure it does not carry stays absent.
fn machine(row: kapel_link::Machine) -> Machine {
    let count = |figure: Option<u32>| figure.map(|n| n as usize);
    // Rounded up: a part of a gigabyte is not shown as none.
    let gigabytes = |mb: Option<u64>| mb.and_then(|mb| u32::try_from(mb.div_ceil(1024)).ok());
    Machine {
        withdrawn: row.state == WITHDRAWN,
        name: row.name,
        busy: count(row.busy),
        slots: count(row.places),
        mem_used_gb: gigabytes(row.memory_used_mb),
        mem_total_gb: gigabytes(row.memory_total_mb),
        cpu_percent: row.cpu_percent,
    }
}

/// A device of the link; the figures and the address it does not carry stay empty.
fn device(row: DeviceRow) -> DeviceInfo {
    // Rounded up; a device that reports no memory has none shown.
    let memory = u32::try_from(row.memory_mib.div_ceil(1024)).ok().filter(|gb| *gb > 0);
    DeviceInfo {
        cloud: row.kind == "cloud",
        withdrawn: row.state == WITHDRAWN,
        presence: presence(&row.state),
        name: row.id,
        os: format!("{} {}", row.os, row.os_version).trim().to_owned(),
        address: String::new(),
        user: String::new(),
        key_path: String::new(),
        busy: None,
        slots: None,
        mem_used_gb: None,
        mem_total_gb: memory,
        cpu_percent: None,
        programs: row.programs,
        projects: row.projects,
    }
}

/// A drafted device as the link takes it.
fn linked(draft: &DeviceDraft) -> kapel_link::DeviceDraft {
    kapel_link::DeviceDraft {
        name: draft.name.clone(),
        address: draft.address.clone(),
        user: draft.user.clone(),
        key_path: draft.key.clone(),
        work_folder: draft.work_folder.clone(),
    }
}

/// What the probe found; the link names only the programs that are there.
fn checked(found: kapel_link::DeviceCheck) -> DeviceCheck {
    // Rounded up, as the memory of a listed device is.
    let total = found.memory_mib.div_ceil(1024).to_string();
    DeviceCheck {
        os: found.os,
        memory: fill("connect.memory_total", &[("total", &total)]),
        processor: found.processor,
        programs: found.programs.into_iter().map(|name| (name, true)).collect(),
    }
}

/// The time passed between two moments in its largest whole unit: minutes, hours or days.
fn elapsed(since_ms: u64, now_ms: u64) -> Option<String> {
    let minutes = now_ms.checked_sub(since_ms)? / 60_000;
    let (key, count) = match minutes {
        0..60 => ("sessions.age_minutes", minutes),
        60..1440 => ("sessions.age_hours", minutes / 60),
        _ => ("sessions.age_days", minutes / 1440),
    };
    Some(fill(key, &[("count", &count.to_string())]))
}

/// A time since the Unix epoch moved by an offset from UTC in seconds.
fn shifted(at_ms: u64, offset_s: i32) -> u64 {
    at_ms.saturating_add_signed(i64::from(offset_s) * 1000)
}

/// A time since the Unix epoch as the local time of the device that runs the window.
/// Tests take no offset, so they do not depend on the time zone of the machine.
pub(super) fn local(at_ms: u64) -> u64 {
    if cfg!(test) {
        return at_ms;
    }
    // The offset is that of the moment itself, so summer time is counted.
    let at = i64::try_from(at_ms).ok().and_then(DateTime::from_timestamp_millis);
    let offset = at.map(|at| at.with_timezone(&Local).offset().local_minus_utc());
    shifted(at_ms, offset.unwrap_or(0))
}

/// Hours and minutes of a time since the Unix epoch, in local time.
pub(super) fn clock(at_ms: u64) -> String {
    let minutes = local(at_ms) / 60_000 % 1440;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// A running or waiting job; its time is counted from the moment the link gives.
fn active(row: kapel_link::Job, now_ms: Option<u64>) -> Job {
    let state = match row.state {
        kapel_link::JobState::Running => JobState::Active,
        kapel_link::JobState::Waiting => JobState::Queued,
    };
    let mut what = row.unit.unwrap_or_default();
    if row.under.is_some() {
        what = format!("└ {what}");
    }
    if let Some(session) = &row.session {
        what = format!("{what} · {} {session}", t("sessions.col_session"));
    }
    Job {
        id: row.id,
        project: row.project,
        what,
        device: row.device.unwrap_or_default(),
        state,
        time: now_ms.and_then(|now| elapsed(row.since_ms, now)).unwrap_or_default(),
        session: row.session,
        merge: row.kind == JobKind::Merge,
        waits: row.waits,
    }
}

/// An entry of the journal; the link carries no machine of it.
fn finished(row: FinishedJob) -> Job {
    let state = match row.outcome {
        JobOutcome::Done => JobState::Done,
        // A run without a result did not succeed.
        JobOutcome::Failed | JobOutcome::NoResult => JobState::Failed,
    };
    Job {
        id: row.id,
        project: row.project,
        what: row.unit.unwrap_or_default(),
        device: String::new(),
        state,
        time: clock(row.at_ms),
        session: None,
        merge: row.kind == JobKind::Merge,
        waits: None,
    }
}

impl ProcessSource for Live {
    fn machines(&self) -> Vec<Machine> {
        match self.page(&Query::Processes) {
            Some(Page::Processes(page)) => page.machines.into_iter().map(machine).collect(),
            _ => Vec::new(),
        }
    }

    fn jobs(&self) -> Vec<Job> {
        let Some(Page::Processes(page)) = self.page(&Query::Processes) else {
            return Vec::new();
        };
        let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).ok();
        let now_ms = since_epoch.and_then(|passed| u64::try_from(passed.as_millis()).ok());
        let running = page.active.into_iter().map(|row| active(row, now_ms));
        running.chain(page.journal.into_iter().map(finished)).collect()
    }

    fn run_details(&self, project: &str, run: &str) -> Option<RunDetails> {
        let query = Query::ProjectRun {
            project: project.to_owned(),
            run: run.to_owned(),
        };
        match self.page(&query) {
            Some(Page::ProjectRun(page)) => Some(run::details(page)),
            _ => None,
        }
    }

    fn attempt(&self, project: &str, unit: &str) -> Option<AttemptDetails> {
        let query = Query::ProjectAttempt {
            project: project.to_owned(),
            unit: unit.to_owned(),
        };
        match self.page(&query) {
            Some(Page::ProjectAttempt(page)) => Some(attempt::details(page)),
            _ => None,
        }
    }

    fn unit_journal(&self, project: &str, unit: &str) -> Option<UnitJournal> {
        let query = Query::Journal {
            project: Some(project.to_owned()),
            unit: Some(unit.to_owned()),
            before_seq: None,
        };
        match self.page(&query) {
            Some(Page::Journal(page)) => Some(journal::unit_journal(page)),
            _ => None,
        }
    }
}

impl DeviceSource for Live {
    fn devices(&self) -> Vec<DeviceInfo> {
        match self.page(&Query::Devices) {
            Some(Page::Devices(rows)) => rows.into_iter().map(device).collect(),
            _ => Vec::new(),
        }
    }

    fn withdraw_device(&mut self, name: &str) -> Result<Option<usize>, Refusal> {
        let device = name.to_owned();
        // The link does not carry the number of jobs moved off the device.
        self.act(&Action::WithdrawDevice { device }).map(|()| None)
    }

    fn reconnect_device(&mut self, name: &str) -> Result<(), Refusal> {
        let device = name.to_owned();
        self.act(&Action::ReconnectDevice { device })
    }

    fn set_places(&mut self, name: &str, places: usize) -> Result<(), Refusal> {
        let device = name.to_owned();
        let places = u32::try_from(places).map_err(|_| Refusal::Unavailable)?;
        self.act(&Action::SetDevicePlaces { device, places })
    }

    fn admit_device(&mut self, name: &str, projects: &[String]) -> Result<(), Refusal> {
        let device = name.to_owned();
        let projects = projects.to_vec();
        self.act(&Action::AdmitDevice { device, projects })
    }

    fn check_device(&self, draft: &DeviceDraft) -> Result<DeviceCheck, Refusal> {
        let query = Query::CheckDevice { draft: linked(draft) };
        match self.link.borrow_mut().page(&query) {
            Ok(Page::DeviceCheck(found)) => Ok(checked(found)),
            Err(LinkError::Refused { reason }) => Err(Refusal::Said(reason)),
            Err(LinkError::Unavailable { reason }) if !reason.is_empty() => Err(Refusal::Said(reason)),
            _ => Err(Refusal::Unavailable),
        }
    }

    fn connect_device(&mut self, draft: &DeviceDraft) -> Result<(), Refusal> {
        self.act_saying(&Action::ConnectDevice { draft: linked(draft) })
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, Processes};

    use super::super::card::date;
    use super::super::tests::live;
    use super::*;
    use crate::app::App;
    use crate::shot::press;
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn jobs_and_the_journal_are_mapped() {
        let running = kapel_link::Job {
            project: "p".to_owned(),
            id: "1".to_owned(),
            unit: Some("u".to_owned()),
            kind: JobKind::Run,
            state: kapel_link::JobState::Running,
            device: Some("d".to_owned()),
            since_ms: 0,
            waits: None,
            session: Some("2".to_owned()),
            under: Some("merge/u".to_owned()),
        };
        let waiting = kapel_link::Job {
            id: "2".to_owned(),
            unit: None,
            kind: JobKind::Merge,
            state: kapel_link::JobState::Waiting,
            device: None,
            since_ms: u64::MAX,
            waits: Some("busy".to_owned()),
            session: None,
            under: None,
            ..running.clone()
        };
        let entry = |id: &str, outcome| FinishedJob {
            project: "p".to_owned(),
            id: id.to_owned(),
            unit: None,
            kind: JobKind::Run,
            outcome,
            // 12:05 of the second day.
            at_ms: 129_900_000,
        };
        let page = Page::Processes(Processes {
            machines: Vec::new(),
            active: vec![running, waiting],
            journal: vec![entry("3", JobOutcome::Done), entry("4", JobOutcome::NoResult)],
        });
        let jobs = live(Ok(page), Ok(Done { seq: None })).0.jobs();
        let shown: Vec<_> = jobs
            .iter()
            .map(|j| (j.id.as_str(), j.what.as_str(), j.device.as_str(), j.state, j.merge))
            .collect();
        let named = format!("└ u · {} 2", crate::text::t("sessions.col_session"));
        let expected = [
            ("1", named.as_str(), "d", JobState::Active, false),
            ("2", "", "", JobState::Queued, true),
            ("3", "", "", JobState::Done, false),
            ("4", "", "", JobState::Failed, false),
        ];
        assert_eq!(shown, expected);
        assert!(jobs.iter().all(|j| j.project == "p"));
        let sessions: Vec<_> = jobs.iter().map(|j| j.session.as_deref()).collect();
        assert_eq!(sessions, [Some("2"), None, None, None]);
        assert_eq!(jobs[1].waits.as_deref(), Some("busy"));
        // A start ahead of the clock gives no time.
        assert!(!jobs[0].time.is_empty() && jobs[1].time.is_empty());
        assert_eq!((jobs[2].time.as_str(), jobs[3].time.as_str()), ("12:05", "12:05"));
        let ages = [5, 120, 2880].map(|minutes| elapsed(0, minutes * 60_000));
        let keys = [("minutes", "5"), ("hours", "2"), ("days", "2")];
        assert_eq!(
            ages,
            keys.map(|(unit, n)| Some(fill(&format!("sessions.age_{unit}"), &[("count", n)])))
        );
    }

    #[test]
    fn an_offset_moves_the_time_and_the_date_across_a_day_boundary() {
        let shown = |at_ms, offset_s| {
            let at_ms = shifted(at_ms, offset_s);
            (date(at_ms), clock(at_ms))
        };
        let pair = |day: &str, time: &str| (day.to_owned(), time.to_owned());
        // 22:41 of the first of January, five hours ahead of UTC.
        assert_eq!(shown(81_660_000, 18_000), pair("02.01", "03:41"));
        // 03:41 of the second of January, five hours behind UTC.
        assert_eq!(shown(99_660_000, -18_000), pair("01.01", "22:41"));
    }

    #[test]
    fn machines_are_mapped_and_a_failed_query_gives_none() {
        let linked = kapel_link::Machine {
            name: "m".to_owned(),
            state: WITHDRAWN.to_owned(),
            busy: Some(1),
            places: Some(4),
            memory_used_mb: Some(512),
            memory_total_mb: None,
            cpu_percent: None,
        };
        let page = Page::Processes(Processes {
            machines: vec![linked],
            active: Vec::new(),
            journal: Vec::new(),
        });
        let (source, _) = live(Ok(page), Ok(Done { seq: None }));
        let expected = Machine {
            name: "m".to_owned(),
            busy: Some(1),
            slots: Some(4),
            mem_used_gb: Some(1),
            mem_total_gb: None,
            cpu_percent: None,
            withdrawn: true,
        };
        assert_eq!(source.machines(), [expected]);
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert!(source.machines().is_empty() && source.jobs().is_empty());
    }

    #[test]
    fn devices_are_mapped_and_a_withdrawal_is_sent() {
        let row = |id: &str, state: &str| DeviceRow {
            id: id.to_owned(),
            state: state.to_owned(),
            ..DeviceRow::default()
        };
        let page = Page::Devices(vec![row("a", "in_pool"), row("b", WITHDRAWN)]);
        let (mut source, sent) = live(Ok(page), Ok(Done { seq: None }));
        let devices = source.devices();
        let shown: Vec<_> = devices.iter().map(|d| (d.name.as_str(), d.withdrawn)).collect();
        assert_eq!(shown, [("a", false), ("b", true)]);
        assert!(devices.iter().all(|d| d.os.is_empty() && d.busy.or(d.slots).is_none()));
        let memory = |d: &DeviceInfo| d.mem_used_gb.or(d.mem_total_gb).or(d.cpu_percent);
        assert!(devices.iter().all(|d| memory(d).is_none()));
        assert_eq!(source.withdraw_device("a"), Ok(None));
        let device = "a".to_owned();
        assert_eq!(*sent.borrow(), [Action::WithdrawDevice { device }]);
        assert_eq!(source.set_places("a", 4), Ok(()));
        let device = "a".to_owned();
        assert_eq!(sent.borrow()[1], Action::SetDevicePlaces { device, places: 4 });
    }

    #[test]
    fn a_filled_row_gives_a_filled_device() {
        let row = DeviceRow {
            id: "a".to_owned(),
            state: "in_pool".to_owned(),
            os: "Linux".to_owned(),
            os_version: "6.1".to_owned(),
            memory_mib: 16_000,
            programs: vec!["git".to_owned()],
            projects: vec!["p".to_owned()],
            kind: "cloud".to_owned(),
        };
        let page = Page::Devices(vec![row]);
        let device = live(Ok(page), Ok(Done { seq: None })).0.devices().remove(0);
        assert_eq!(
            (device.os.as_str(), device.mem_total_gb, device.cloud),
            ("Linux 6.1", Some(16), true)
        );
        assert_eq!(
            (&device.programs, &device.projects),
            (&vec!["git".to_owned()], &vec!["p".to_owned()])
        );
        let rows = crate::pages::device::detail_rows(&device);
        let shown: Vec<_> = [4, 6, 8, 9, 10].map(|i| rows[i].cells[1].text.clone()).into();
        let memory = fill("connect.memory_total", &[("total", "16")]);
        let kind = crate::text::t("connect.kind_cloud");
        assert_eq!(shown, ["Linux 6.1", &memory, "git", "p", &kind]);
    }

    #[test]
    fn only_a_device_in_the_pool_is_online() {
        let states = ["in_pool", "checking", "vanished", "new_state"];
        let rows = states.map(|state| DeviceRow {
            id: state.to_owned(),
            state: state.to_owned(),
            ..DeviceRow::default()
        });
        let page = Page::Devices(rows.to_vec());
        let devices = live(Ok(page), Ok(Done { seq: None })).0.devices();
        let shown: Vec<_> = devices.iter().map(|d| d.presence).collect();
        let expected = [
            Presence::Online,
            Presence::Checking,
            Presence::Vanished,
            Presence::Unknown,
        ];
        assert_eq!(shown, expected);
        assert!(devices.iter().all(|d| !d.withdrawn));
    }

    #[test]
    fn a_reconnection_is_sent() {
        let (mut source, sent) = live(Ok(Page::Devices(Vec::new())), Ok(Done { seq: None }));
        assert_eq!(source.reconnect_device("a"), Ok(()));
        let device = "a".to_owned();
        assert_eq!(*sent.borrow(), [Action::ReconnectDevice { device }]);
    }

    #[test]
    fn an_admission_is_sent() {
        let (mut source, sent) = live(Ok(Page::Devices(Vec::new())), Ok(Done { seq: None }));
        let projects = vec!["p".to_owned()];
        assert_eq!(source.admit_device("a", &projects), Ok(()));
        let device = "a".to_owned();
        assert_eq!(*sent.borrow(), [Action::AdmitDevice { device, projects }]);
    }

    #[test]
    fn a_refused_reconnection_gives_a_refusal() {
        let reason = "no".to_owned();
        let refused = Err(LinkError::Refused { reason });
        let (mut source, _) = live(Ok(Page::Devices(Vec::new())), refused);
        assert_eq!(source.reconnect_device("a"), Err(Refusal::Invalid));
    }

    #[test]
    fn a_failed_link_gives_no_devices_and_refuses_the_withdrawal() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Err(error.clone()), Err(error));
        assert!(source.devices().is_empty());
        assert_eq!(source.withdraw_device("a"), Err(Refusal::Unavailable));
    }

    #[test]
    fn a_draft_is_checked_and_connected() {
        let found = kapel_link::DeviceCheck {
            os: "Linux".to_owned(),
            memory_mib: 16_000,
            processor: "cpu".to_owned(),
            programs: vec!["git".to_owned()],
        };
        let (mut source, sent) = live(Ok(Page::DeviceCheck(found)), Ok(Done { seq: Some(1) }));
        let draft = DeviceDraft {
            key: "k".to_owned(),
            ..DeviceDraft::default()
        };
        let check = source.check_device(&draft).map(|c| (c.os, c.memory, c.programs));
        let memory = fill("connect.memory_total", &[("total", "16")]);
        let programs = vec![("git".to_owned(), true)];
        assert_eq!(check, Ok(("Linux".to_owned(), memory, programs)));
        assert_eq!(source.connect_device(&draft), Ok(()));
        let draft = linked(&draft);
        assert_eq!(draft.key_path, "k");
        assert_eq!(*sent.borrow(), [Action::ConnectDevice { draft }]);
    }

    #[test]
    fn the_form_shows_the_words_of_a_refusal() {
        let reason = "no route".to_owned();
        let refused = LinkError::Refused { reason };
        let (source, _) = live(Err(refused.clone()), Err(refused));
        let mut app = App::new(Box::new(source));
        app.go(crate::pages::Page::DeviceNew);
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        let said = |key| Some(fill(key, &[("reason", "no route")]));
        assert_eq!(app.toast, said("connect.check_refused_why"));
        app.pages.device_form.checked = Some(checked(kapel_link::DeviceCheck {
            os: String::new(),
            memory_mib: 0,
            processor: String::new(),
            programs: Vec::new(),
        }));
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert_eq!(app.toast, said("connect.connect_refused_why"));
    }
}
