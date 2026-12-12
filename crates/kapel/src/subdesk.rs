//! The sub-center desk: starts sub-centers from the queue of scopes, sends them their cases and stops the ended ones (R-016, R-039).

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kapel_core::core::Core;
use kapel_plan::{PlanFile, UsageDecision, UsageReading, decide};
use kapel_project::localproject::LocalProject;
use kapel_sessions::{SessionState, created_event};
use kapel_wire::buildloop::Signal;
use kapel_wire::centercase::{Case, open_cases};
use kapel_wire::scopequeue::{live_subcenters, live_subcenters_in, next_scope};
use kapel_wire::session::registry_of;
use kapel_wire::settingslog::{settings_from_events, settings_from_iter};
use kapel_wire::subcentercase::{case_owner, handle_subcenter_answer};
use kapel_wire::subcenterreport::{EndReason, ended, record_reports};
use serde_json::json;

use crate::centerdesk::CenterDesk;
use crate::host::Host;
use crate::idlesessions::{ON_CHANGE, rested_items};
use crate::quiet::Quiet;

/// The cases in work at the sub-centers: each live sub-center gets one at a time (R-016).
#[derive(Default)]
pub struct SubDesk {
    /// The sub-centers whose latest turn has ended: only they can be sent a message. The value is when their wait
    /// for a case was first seen (R-091).
    ready: HashMap<String, Option<u64>>,
    open: HashMap<String, Case>,
    quiet: Quiet,
    /// The same for `advance`, keyed by the number of ready sub-centers.
    advance_quiet: Quiet,
    /// The same for `next_start`, keyed by the reading and the plan's unit count.
    start_quiet: Quiet,
}

impl SubDesk {
    /// Sends every waiting sub-center the task text of the first open case that is its own; wakes or ends those
    /// that have none before their cache expires.
    pub fn advance(&mut self, core: &mut Core, desk: &CenterDesk, host: &Host) {
        if self.ready.is_empty() {
            return;
        }
        self.advance_within(core, desk, host, Duration::from_secs(30));
    }

    /// `advance` that runs again at the latest after `cap` on a quiet journal.
    fn advance_within(&mut self, core: &mut Core, desk: &CenterDesk, host: &Host, cap: Duration) {
        let key = self.ready.len() as u64;
        if !self.advance_quiet.due(core, key, cap) {
            return;
        }
        let (project, plan) = desk.scope();
        let mut sent = false;
        for number in live_subcenters(core, project) {
            if !self.ready.contains_key(&number) {
                continue;
            }
            let events = core.events_after(0);
            let mut cases = open_cases(events, project, plan).into_iter();
            let own = |case: &Case| case_owner(core, project, plan, case).as_ref() == Some(&number);
            let Some(case) = cases.find(own) else { continue };
            host.send(&number, &desk.case_text(events, &case));
            record_sent(core, project, &number);
            sent = true;
            self.ready.remove(&number);
            self.open.insert(number, case);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut woken = Vec::new();
        let send = |number: &str, text: &str| {
            host.send(number, text);
            woken.push(number.to_owned());
        };
        if let Err(e) = crate::subwake::sweep(core, project, plan, &mut self.ready, now, send) {
            eprintln!("kapel: the waiting sub-centers are not woken: {e}");
        }
        if sent || !woken.is_empty() {
            self.advance_quiet.reset();
        } else {
            self.advance_quiet.done(core, self.ready.len() as u64);
        }
        for number in woken {
            record_sent(core, project, &number);
        }
    }

    /// Forgets a sub-center that was reported idle: it gets no further case and no keep-alive.
    pub fn rest(&mut self, number: &str) {
        self.ready.remove(number);
    }

    /// The start of the next sub-center (see `next_start`), skipped while the journal, the reading and the plan's
    /// unit count are as they were when a pass last gave none.
    pub fn next_start(
        &mut self,
        core: &Core,
        project: &LocalProject,
        plan: &PlanFile,
        reading: UsageReading,
    ) -> Option<Signal> {
        let key = u64::from(reading.percent) << 32 | plan.units.len() as u64;
        if !self.start_quiet.due(core, key, ON_CHANGE) {
            return None;
        }
        let signal = next_start(core, project, plan, reading);
        match signal {
            None => self.start_quiet.done(core, key),
            Some(_) => self.start_quiet.reset(),
        }
        signal
    }

    /// Runs `stop_ended` only when the journal or the usage reading moved since the last pass that stopped
    /// nothing; true when the pass ran.
    pub fn stop_ended(
        &mut self,
        core: &mut Core,
        project: &str,
        plan: &PlanFile,
        host: &Host,
        reading: UsageReading,
        finished: &mut HashSet<String>,
    ) -> Result<bool, String> {
        let key = u64::from(reading.percent);
        if !self.quiet.due(core, key, ON_CHANGE) {
            return Ok(false);
        }
        let stopped = stop_ended(core, project, plan, host, reading, finished);
        match stopped {
            Ok(false) => self.quiet.done(core, key),
            _ => self.quiet.reset(),
        }
        stopped.map(|_| true)
    }

    /// Takes the end of a sub-center's turn: the answer to its case, if one is in work, is applied or escalated.
    pub fn turn_ended(
        &mut self,
        core: &mut Core,
        desk: &CenterDesk,
        number: &str,
        is_error: bool,
        text: &str,
    ) -> Vec<Signal> {
        self.ready.insert(number.into(), None);
        self.advance_quiet.reset();
        let Some(case) = self.open.remove(number) else {
            return Vec::new();
        };
        let (project, plan) = desk.scope();
        handle_subcenter_answer(core, project, plan, number, &case, is_error, text).unwrap_or_else(|e| {
            eprintln!("kapel: cannot record the answer of the sub-center {number}: {e}");
            Vec::new()
        })
    }
}

/// Records that the sub-center was sent a message: its silence is measured from here (R-101).
fn record_sent(core: &mut Core, project: &str, number: &str) {
    let mut event = crate::recover::program_event(project, "subcenter_sent", None);
    event.who.session = Some(number.into());
    event.data = Some(json!({"session": number}));
    if let Err(e) = core.record(event) {
        eprintln!("kapel: the message to the sub-center {number} is not recorded: {e}");
    }
}

/// The start of the next sub-center, if the project has a center and the queue gives a scope now.
fn next_start(core: &Core, project: &LocalProject, plan: &PlanFile, reading: UsageReading) -> Option<Signal> {
    project.roles.center.as_ref()?;
    // A sub-center ended for a fresh one holds its items until it is closed.
    if !crate::subwake::cached(core, &project.name).is_empty() {
        return None;
    }
    let settings = settings_from_events(core.events_after(0), &project.name).ok()?;
    // An item whose units cannot move holds no scope: it would start and end again at once.
    let rested = rested_items(core.events_of(&project.name), plan);
    let mut plan = crate::subwake::movable_plan(core, &project.name, plan);
    plan.units.retain(|unit| !rested.contains(&unit.item));
    next_scope(core, &project.name, &plan, &settings, reading).map(Signal::StartSubcenter)
}

/// Records the report of every ended sub-center, at the usage stop threshold of every live one, closes its session
/// and records its end (R-016, R-039).
pub fn stop_ended(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    host: &Host,
    reading: UsageReading,
    finished: &mut HashSet<String>,
) -> Result<bool, String> {
    let events = core.events_of(project);
    let settings = settings_from_iter(events.iter().copied(), project).map_err(|e| e.to_string())?;
    let stop = settings.get("usage_stop_percent");
    let stop = stop.and_then(|value| u32::try_from(value).ok()).unwrap_or(99);
    let ends = match decide(reading, stop) {
        UsageDecision::Stop => (live_subcenters_in(core, events.iter().copied(), project).into_iter())
            .map(|number| (number, EndReason::UsageStop))
            .collect(),
        UsageDecision::Proceed => ended(core, project, plan),
    };
    let cached = crate::subwake::cached_in(core, events.iter().copied(), project);
    record_reports(core, project, plan, &ends).map_err(|e| e.to_string())?;
    let ends = ends.into_iter().filter(|(number, _)| !cached.contains(number));
    let ends = ends.map(|(number, reason)| (number, reason.name()));
    let fresh = cached.iter().map(|number| (number.clone(), crate::subwake::CACHE));
    let mut stopped = false;
    for (number, reason) in fresh.chain(ends) {
        stopped = true;
        host.close(&number);
        if end_session(core, project, &number, reason)? {
            finished.insert(number);
        }
    }
    Ok(stopped)
}

/// Records the end of a session that is closed by the program; false for a session the journal does not know.
pub(crate) fn end_session(core: &mut Core, project: &str, number: &str, reason: &str) -> Result<bool, String> {
    let registry = registry_of(core);
    let Some(entry) = registry.get(number) else {
        return Ok(false);
    };
    // A session that already finished, failed or dropped takes no end event: it would be a rejected transition.
    if entry.state.is_some_and(|state| state.is_terminal()) {
        return Ok(true);
    }
    let mut end = created_event(&entry.record, project);
    // Only a working session can finish; one that waits or has not started ends another way.
    end.kind = match entry.state {
        Some(SessionState::Working) => "session_result",
        Some(_) => "session_dropped",
        None => "session_start_rejected",
    }
    .into();
    end.data = json!({"session": number, "is_error": false, "reason": reason});
    core.record(end.into_event(0)).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{LocalProject, PlanFile, SubDesk, UsageReading, next_start};
    use crate::drive::Driver;
    use crate::serve::{ServeOptions, build_driver, tests::Dir, tests::sample};
    use kapel_core::core::Core;
    use kapel_journal::Recorded;
    use kapel_metrics::settings::Settings;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_project::localproject::parse_project;
    use kapel_sessions::SessionState;
    use kapel_wire::scopequeue::{live_subcenters, live_subcenters_in};
    use kapel_wire::session::registry_of;
    use kapel_wire::settingslog::{change_setting, settings_from_events, settings_from_iter};
    use serde_json::json;
    use std::time::{Duration, Instant};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A driver of a sample project with a center, a plan of three items and `script` as its claude.
    fn desk(case: &str, script: &str) -> Result<(Dir, Core, Driver), Box<dyn std::error::Error>> {
        let (dir, repo) = sample(case)?;
        let project = repo.join(".kapel/project.toml");
        let text = std::fs::read_to_string(&project)?;
        std::fs::write(
            &project,
            text + "roles.center = { model = \"model-c\", effort = \"low\" }\n",
        )?;
        let mut plan = String::from("wave = 1\n");
        for n in 1..=3 {
            plan += &format!("[[item]]\nid = \"P-{n}\"\ntitle = \"t\"\nparent = [\"R-001\"]\nwave = 1\n");
            plan += &format!("[[unit]]\nid = \"U-{n}\"\nitem = \"P-{n}\"\ntitle = \"t\"\n");
            plan += "files = [\"a.rs\"]\nsize = 5\ncheck = \"c\"\nwhat = \"w\"\n";
        }
        std::fs::write(repo.join("plan.toml"), plan)?;
        let claude = crate::standin::install(&dir.0, "claude", script)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let options = ServeOptions {
            project: repo,
            config_text: "usage_assumed_percent = 10".into(),
            claude: claude.to_string_lossy().into_owned(),
        };
        let driver = build_driver(&mut core, options)?;
        Ok((dir, core, driver))
    }

    fn count(core: &Core, kind: &str) -> usize {
        let events = core.events_after(0).iter();
        events.filter(|r| r.event().kind == kind).count()
    }

    #[test]
    fn the_indexed_events_of_a_project_give_the_results_of_the_whole_journal() -> R {
        let dir = crate::testdir::TestDir::new("subdesk", "index")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (project, owner) in [("p", "S-1"), ("q", "S-2"), ("p", "S-3")] {
            let mut scope = crate::recover::program_event(project, "subcenter_scope", None);
            scope.data = Some(json!({"owner": owner, "items": ["P-1"], "areas": []}));
            core.record(scope)?;
        }
        for (project, owner) in [("p", "S-3"), ("q", "S-2")] {
            let mut report = crate::recover::program_event(project, "subcenter_report", None);
            report.data = Some(json!({"session": owner, "items": ["P-1"], "reason": crate::subwake::CACHE}));
            core.record(report)?;
        }
        for project in ["p", "q"] {
            let events = core.events_of(project);
            let own = || events.iter().copied();
            assert_eq!(
                live_subcenters_in(&core, own(), project),
                live_subcenters(&core, project)
            );
            assert_eq!(
                crate::subwake::cached_in(&core, own(), project),
                crate::subwake::cached(&core, project)
            );
            let (all, indexed) = (
                settings_from_events(core.events_after(0), project)?,
                settings_from_iter(own(), project)?,
            );
            assert_eq!(all.get("usage_stop_percent"), indexed.get("usage_stop_percent"));
        }
        assert_eq!(crate::subwake::cached(&core, "p"), ["S-3"]);
        Ok(())
    }

    #[test]
    fn of_a_plan_of_three_items_two_subcenters_are_started() -> R {
        let (_dir, mut core, mut driver) = desk("subdesk", "drain\n")?;
        for started in [1, 2, 2, 2] {
            let results = format!("{:?}", driver.turn(&mut core));
            assert_eq!(count(&core, "subcenter_scope"), started, "{results}");
        }
        Ok(())
    }

    /// A stand-in claude that notes its process, shows its init line and reads until its input ends.
    const STARTED: &str = concat!(
        "note-pid\n",
        "print\t",
        r#"{"type":"system","subtype":"init","session_id":"s","model":"model-c"}"#,
        "\ndrain\n",
    );

    fn turn_until(core: &mut Core, driver: &mut Driver, done: impl Fn(&Core) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(core) && Instant::now() < deadline {
            driver.turn(core);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(done(core), "{:#?}", core.events_after(0));
    }

    /// The sub-centers started for the plan item, in journal order.
    fn owners(core: &Core, item: &str) -> Vec<String> {
        let events = core.events_after(0).iter().map(Recorded::event);
        let scopes = events.filter(|e| e.kind == "subcenter_scope");
        let data = scopes.filter_map(|e| e.data.as_ref());
        let own = data.filter(|d| d["items"] == json!([item]));
        own.filter_map(|d| d["owner"].as_str().map(String::from)).collect()
    }

    /// The sessions and reasons of the reports, in journal order.
    fn reports(core: &Core) -> Vec<(String, String)> {
        let events = core.events_after(0).iter().map(Recorded::event);
        let data = events
            .filter(|e| e.kind == "subcenter_report")
            .filter_map(|e| e.data.as_ref());
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
        data.map(|d| (text(&d["session"]), text(&d["reason"]))).collect()
    }

    #[test]
    fn an_ended_subcenter_is_stopped_and_at_the_threshold_all_are() -> R {
        let (dir, mut core, mut driver) = desk("subdesk-stop", STARTED)?;
        turn_until(&mut core, &mut driver, |core| count(core, "session_init") >= 2);
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let (to, who) = (UnitStatus::Dropped, Role::Center);
        kapel_wire::status::record_move_in(&mut core, "demo", "U-1", to, who, &proof).map_err(|e| format!("{e:?}"))?;
        // Three sub-centers and the center session that the first report wakes: both may start in one turn.
        turn_until(&mut core, &mut driver, |core| count(core, "session_init") >= 4);
        let first = reports(&core);
        assert!(
            matches!(first.as_slice(), [(_, reason)] if reason == "scope_done"),
            "{first:?}"
        );
        let mut limit = crate::recover::program_event("demo", "rate_limit", None);
        limit.data = Some(json!({"kind": "five_hour", "status": "rejected", "resets_at": u64::MAX}));
        core.record(limit)?;
        for _ in 0..3 {
            driver.turn(&mut core);
        }
        let all = reports(&core);
        let reasons: Vec<&str> = all.iter().map(|(_, reason)| reason.as_str()).collect();
        assert_eq!(reasons, ["scope_done", "usage_stop", "usage_stop"]);
        assert_eq!(count(&core, "subcenter_scope"), 3);
        let registry = registry_of(&core);
        for (number, _) in &all {
            let state = registry.get(number).and_then(|entry| entry.state);
            assert_eq!(state, Some(SessionState::Finished), "{number}");
        }
        assert!(registry.anomalies().is_empty());
        let noted = format!("claude{}.pids", std::env::consts::EXE_SUFFIX);
        let pids = std::fs::read_to_string(dir.0.join(noted))?;
        // The three sub-centers and the center session that the first report woke.
        assert_eq!(pids.lines().count(), 4);
        // Unix only: whether a process still runs is asked with `kill -0`; only the center session may still run.
        #[cfg(unix)]
        {
            let alive = format!(
                "n=0; for p in {}; do kill -0 $p 2>/dev/null && n=$((n+1)); done; [ $n -gt 1 ]",
                pids.replace('\n', " ")
            );
            let deadline = Instant::now() + Duration::from_secs(10);
            while std::process::Command::new("sh")
                .args(["-c", &alive])
                .status()?
                .success()
            {
                assert!(Instant::now() < deadline, "a closed sub-center still runs");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(())
    }

    #[test]
    fn a_subcenter_listed_twice_is_closed_and_ended_once() -> R {
        let (_dir, mut core, mut driver) = desk("subdesk-done", STARTED)?;
        turn_until(&mut core, &mut driver, |core| count(core, "session_init") >= 2);
        let first = owners(&core, "P-1").swap_remove(0);
        let events = core.events_after(0).iter().map(Recorded::event);
        let scope = events
            .filter(|e| e.kind == "subcenter_scope")
            .find(|e| e.data.as_ref().is_some_and(|d| d["owner"] == json!(first)));
        let scope = scope.ok_or("no scope")?.clone();
        core.record(scope)?;
        let host = crate::host::Host::new()?;
        let plan = kapel_plan::parse_plan("wave = 1\n").map_err(|e| format!("{e:?}"))?;
        let mut finished = std::collections::HashSet::new();
        let reading = kapel_plan::UsageReading { percent: 99 };
        super::stop_ended(&mut core, "demo", &plan, &host, reading, &mut finished)?;
        let registry = registry_of(&core);
        assert_eq!(registry.get(&first).and_then(|e| e.state), Some(SessionState::Finished));
        assert!(finished.contains(&first));
        assert_eq!(count(&core, "session_dropped"), 0);
        assert!(registry.anomalies().is_empty());
        Ok(())
    }

    #[test]
    fn a_silent_subcenter_is_broken_off_and_its_item_gets_a_new_one() -> R {
        let (_dir, mut core, mut driver) = desk("subdesk-silent", STARTED)?;
        let mut settings = Settings::default();
        let name = "session_silent_secs";
        change_setting(&mut core, &mut settings, "demo", name, 1, "owner", "test", 1)?;
        turn_until(&mut core, &mut driver, |core| owners(core, "P-1").len() >= 2);
        let first = owners(&core, "P-1").swap_remove(0);
        for kind in ["session_broke_off", "session_dropped"] {
            let mut events = core.events_after(0).iter().map(Recorded::event);
            let of_first = |data: &serde_json::Value| data["session"] == first.as_str();
            let found = events.any(|e| {
                let named = e.who.session.as_ref() == Some(&first) || e.data.as_ref().is_some_and(of_first);
                e.kind == kind && named
            });
            assert!(found, "no {kind} of {first}");
        }
        Ok(())
    }

    /// A stand-in claude that ends its first turn and answers a stuck case with a rework.
    const ANSWERING: &str = concat!(
        "print\t",
        r#"{"type":"system","subtype":"init","session_id":"s","model":"model-c"}"#,
        "\nserve\non\tCase: stuck\tprint\t",
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"DECISION: rework\n{\"note\":\"again\"}"}"#,
        "\non\tYou are a sub-center\tprint\t",
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"ready"}"#,
        "\n",
    );

    /// A stand-in claude whose turn reads again more context than the whole turn cost.
    const COSTLY: &str = concat!(
        "print\t",
        r#"{"type":"system","subtype":"init","session_id":"s","model":"model-c"}"#,
        "\nread\nprint\t",
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"ready","usage":{"input_tokens":100,"iterations":[{"input_tokens":400}]},"modelUsage":{"model-c":{"contextWindow":1000}}}"#,
        "\ndrain\n",
    );

    #[test]
    fn a_subcenter_dearer_to_wake_than_to_start_is_ended_and_a_fresh_one_started() -> R {
        let (_dir, mut core, mut driver) = desk("subdesk-cache", COSTLY)?;
        turn_until(&mut core, &mut driver, |core| count(core, "session_init") >= 3);
        let first = reports(&core);
        assert!(
            matches!(first.first(), Some((_, reason)) if reason == "cache"),
            "{first:?}"
        );
        assert!(count(&core, "session_result") >= 1);
        assert_eq!(count(&core, "session_start_rejected"), 0);
        assert!(registry_of(&core).anomalies().is_empty());
        Ok(())
    }

    #[test]
    fn a_stuck_unit_of_a_subcenters_item_is_reworked_by_the_subcenter() -> R {
        let (_dir, mut core, mut driver) = desk("subdesk-case", ANSWERING)?;
        turn_until(&mut core, &mut driver, |core| count(core, "subcenter_turn") >= 2);
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::Running, UnitStatus::Stuck] {
            kapel_wire::status::record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof)
                .map_err(|e| format!("{e:?}"))?;
        }
        turn_until(&mut core, &mut driver, |core| count(core, "center_decision") >= 1);
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let decision = events.find(|e| e.kind == "center_decision").ok_or("no decision")?;
        let by = decision.who.session.clone().ok_or("no session")?;
        assert_eq!(decision.data.as_ref().map(|d| &d["outcome"]), Some(&json!("rework")));
        assert_eq!(count(&core, "center_called"), 0);
        let events = core.events_after(0).iter().map(Recorded::event);
        let mut between = events
            .skip_while(|e| e.data.as_ref().is_none_or(|d| d["status"] != "stuck"))
            .take_while(|e| e.kind != "center_decision");
        // The start message is not journaled: only the case message can follow the unit's move to stuck.
        let sent = between.any(|e| {
            let named = e.data == Some(json!({"session": by}));
            e.kind == "subcenter_sent" && e.who.session.as_ref() == Some(&by) && named
        });
        assert!(sent, "no subcenter_sent of {by} for the case before the decision");
        let registry = registry_of(&core);
        let entry = registry.get(&by).ok_or("not registered")?;
        assert!(entry.record.started_by.is_some(), "{by}");
        assert_eq!(entry.state, Some(SessionState::Working));
        Ok(())
    }

    #[test]
    fn a_quiet_journal_skips_the_stop_pass_and_a_record_or_a_stop_brings_it_back() -> R {
        let (_dir, mut core, _driver) = desk("subdesk-quiet", STARTED)?;
        let host = crate::host::Host::new()?;
        let plan = kapel_plan::parse_plan("wave = 1\n").map_err(|e| format!("{e:?}"))?;
        let mut finished = std::collections::HashSet::new();
        let mut subs = super::SubDesk::default();
        let low = kapel_plan::UsageReading { percent: 10 };
        assert!(subs.stop_ended(&mut core, "demo", &plan, &host, low, &mut finished)?);
        assert!(!subs.stop_ended(&mut core, "demo", &plan, &host, low, &mut finished)?);
        core.record_owner_command("go", &json!({}))?;
        assert!(subs.stop_ended(&mut core, "demo", &plan, &host, low, &mut finished)?);
        assert!(!subs.stop_ended(&mut core, "demo", &plan, &host, low, &mut finished)?);
        Ok(())
    }

    /// A journal, a project with a center and a plan of three units.
    fn start_inputs(case: &str) -> Result<(Dir, Core, LocalProject, PlanFile), Box<dyn std::error::Error>> {
        let (dir, core, _driver) = desk(case, "drain\n")?;
        let repo = dir.0.join("repo");
        let project = parse_project(&std::fs::read_to_string(repo.join(".kapel/project.toml"))?)?;
        let plan = parse_plan(&std::fs::read_to_string(repo.join("plan.toml"))?).map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, project, plan))
    }

    #[test]
    fn a_quiet_start_pass_is_skipped_until_the_journal_the_reading_or_the_plan_moves() -> R {
        let low = UsageReading { percent: 10 };
        let (_dir, mut core, project, plan) = start_inputs("start-quiet")?;
        let mut bare = project.clone();
        bare.roles.center = None;
        let mut fewer = plan.clone();
        fewer.units.pop();
        let mut subs = SubDesk::default();
        assert!(subs.next_start(&core, &bare, &plan, low).is_none());
        let first = next_start(&core, &project, &plan, low);
        assert!(first.is_some());
        assert!(subs.next_start(&core, &project, &plan, low).is_none());
        for step in 0..3 {
            let mut subs = SubDesk::default();
            assert!(subs.next_start(&core, &bare, &plan, low).is_none());
            let (reading, plan) = match step {
                0 => (low, &plan),
                1 => (UsageReading { percent: 11 }, &plan),
                _ => (low, &fewer),
            };
            if step == 0 {
                core.record_owner_command("go", &json!({}))?;
            }
            let own = next_start(&core, &project, plan, reading);
            assert!(own.is_some());
            assert_eq!(
                format!("{:?}", subs.next_start(&core, &project, plan, reading)),
                format!("{own:?}")
            );
        }
        Ok(())
    }

    #[test]
    fn a_start_pass_that_gives_a_signal_is_not_skipped_on_the_next_call() -> R {
        let low = UsageReading { percent: 10 };
        let (_dir, core, project, plan) = start_inputs("start-signal")?;
        let mut subs = SubDesk::default();
        for _ in 0..2 {
            assert!(subs.next_start(&core, &project, &plan, low).is_some());
        }
        Ok(())
    }

    #[test]
    fn a_quiet_journal_skips_the_advance_and_a_record_a_turn_end_or_a_new_ready_one_brings_it_back() -> R {
        let dir = crate::testdir::TestDir::new("kapel-subdesk", "advance-quiet")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let project = "name='demo'\nplan='p'\nrequirements='r'\nmain_branch='main'\nunits_folder='units'\n\
            required_systems=['linux']\nenv_version='3'\nroles.executor={model='a',effort='low'}\n\
            roles.reviewer={model='b',effort='low'}\nroles.center={model='c',effort='low'}\n";
        let parts = crate::centerlaunch::CenterParts {
            repo: dir.join("repo"),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1\n").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: "claude".into(),
            host: std::sync::Arc::new(crate::host::Host::new()?),
            pin: None,
        };
        let host = crate::host::Host::new()?;
        let desk = crate::centerdesk::CenterDesk::new(parts, 80);
        let mut scope = crate::recover::program_event("demo", "subcenter_scope", None);
        scope.data = Some(json!({"owner": "S-9", "items": [], "areas": []}));
        core.record(scope)?;
        let mut subs = super::SubDesk::default();
        subs.ready.insert("S-9".into(), None);
        // A run notes the first sight of the wait; the test takes the note back to see whether the next one runs.
        let ran = |subs: &mut super::SubDesk| {
            let noted = subs.ready.get("S-9").is_some_and(Option::is_some);
            subs.ready.insert("S-9".into(), None);
            noted
        };
        subs.advance(&mut core, &desk, &host);
        assert!(ran(&mut subs));
        subs.advance(&mut core, &desk, &host);
        assert!(!ran(&mut subs));
        core.record_owner_command("go", &json!({}))?;
        subs.advance(&mut core, &desk, &host);
        assert!(ran(&mut subs));
        subs.advance(&mut core, &desk, &host);
        assert!(!ran(&mut subs));
        subs.turn_ended(&mut core, &desk, "S-9", false, "ready");
        subs.advance(&mut core, &desk, &host);
        assert!(ran(&mut subs));
        subs.ready.insert("S-8".into(), None);
        subs.advance(&mut core, &desk, &host);
        assert!(ran(&mut subs));
        subs.advance(&mut core, &desk, &host);
        assert!(!ran(&mut subs));
        std::thread::sleep(std::time::Duration::from_millis(5));
        subs.advance_within(&mut core, &desk, &host, std::time::Duration::from_millis(1));
        assert!(ran(&mut subs));
        Ok(())
    }
}
