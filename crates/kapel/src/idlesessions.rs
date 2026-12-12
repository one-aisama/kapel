//! The idle core: closes sessions that wait too long and runs journal passes only when something moved (R-016, R-091).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_plan::PlanFile;
use kapel_sessions::Registry;
use kapel_wire::active::active_in;
use kapel_wire::inbox::waiting_from_events;
use kapel_wire::scopequeue::live_subcenters_in;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::silence::silent;

use crate::host::Host;
use crate::quiet::Quiet;

/// The cap of a pass that reads nothing but the journal and its key: it has no time of its own.
pub(crate) const ON_CHANGE: Duration = Duration::MAX;

const IDLE_SETTING: &str = "session_idle_minutes";

#[cfg(test)]
thread_local! {
    static PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many gated passes ran on this thread.
#[cfg(test)]
pub(crate) fn passes_run() -> usize {
    PASSES.with(|n| n.get())
}

pub(crate) fn count_pass() {
    #[cfg(test)]
    PASSES.with(|n| n.set(n.get() + 1));
}

fn last_seq(core: &Core) -> u64 {
    core.events_after(0).last().map_or(0, |r| r.event().seq)
}

/// A pass that runs again only when the journal or its key moved, its time came or its last run wrote.
#[derive(Debug, Default)]
pub(crate) struct Gate(Quiet);

impl Gate {
    pub(crate) fn pass<T>(
        &mut self,
        core: &mut Core,
        key: u64,
        every: Duration,
        run: impl FnOnce(&mut Core) -> T,
    ) -> Option<T> {
        if !self.0.due(core, key, every) {
            return None;
        }
        count_pass();
        let before = last_seq(core);
        let found = run(core);
        if last_seq(core) == before {
            self.0.done(core, key);
        } else {
            self.0.reset();
        }
        Some(found)
    }

    pub(crate) fn reset(&mut self) {
        self.0.reset();
    }
}

/// The sweep of silent sessions, due when the journal moves or the first working session can turn silent.
#[derive(Debug, Default)]
pub(crate) struct SilentWatch {
    gate: Gate,
    due_ms: u64,
}

impl SilentWatch {
    pub(crate) fn sweep(&mut self, core: &mut Core, project: &str, host: &Host, now_ms: u64) {
        if now_ms >= self.due_ms {
            self.gate.reset();
        }
        let due_ms = &mut self.due_ms;
        self.gate.pass(core, 0, ON_CHANGE, |core| {
            crate::silent::sweep(core, project, host, now_ms);
            *due_ms = next_silent_ms(core.events_after(0), project);
        });
    }
}

fn next_silent_ms(events: &[Recorded], project: &str) -> u64 {
    let limit = settings_from_events(events, project)
        .ok()
        .and_then(|settings| settings.get("session_silent_secs"))
        .unwrap_or(1800);
    let candidates = silent(events, project, u64::MAX).unwrap_or_default();
    let first = candidates.iter().map(|entry| entry.last_movement_ms).min();
    first.map_or(u64::MAX, |moved| {
        moved.saturating_add(limit.saturating_mul(1000)).saturating_add(1)
    })
}

/// A session closed for being idle.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Closed {
    pub number: String,
    pub subcenter: bool,
}

/// Since when each hosted session has waited with nothing to do.
#[derive(Debug, Default)]
pub(crate) struct IdleSessions {
    gate: Gate,
    /// The second the wait was first seen and the length of the conversation then: a turn in between restarts it.
    since: HashMap<String, (u64, u64)>,
    due_secs: u64,
}

impl IdleSessions {
    /// Ends the sessions idle for the setting: a sub-center by its report, which the desk then closes, any other
    /// by closing it. `heard` counts the host events seen, so that a turn or a question is looked at.
    pub(crate) fn sweep(
        &mut self,
        core: &mut Core,
        project: &str,
        plan: &PlanFile,
        host: &Host,
        heard: u64,
        now_secs: u64,
    ) -> Vec<Closed> {
        if now_secs >= self.due_secs {
            self.gate.reset();
        }
        let (since, due_secs) = (&mut self.since, &mut self.due_secs);
        let found = self.gate.pass(core, heard, ON_CHANGE, |core| {
            *due_secs = u64::MAX;
            let settings = settings_from_events(core.events_after(0), project).ok();
            let minutes = settings.and_then(|settings| settings.get(IDLE_SETTING)).unwrap_or(0);
            if minutes == 0 {
                since.clear();
                return Vec::new();
            }
            let limit = minutes.saturating_mul(60);
            let waiting = waiting_sessions(core, project, plan, host);
            since.retain(|number, _| waiting.iter().any(|(idle, ..)| &idle.number == number));
            let mut closed = Vec::new();
            for (session, length) in waiting {
                let entry = since.entry(session.number.clone()).or_insert((now_secs, length));
                if entry.1 != length {
                    *entry = (now_secs, length);
                }
                let due = entry.0.saturating_add(limit);
                if now_secs < due {
                    *due_secs = (*due_secs).min(due);
                    continue;
                }
                match end(core, project, host, &session) {
                    Ok(()) => {
                        since.remove(&session.number);
                        closed.push(session);
                    }
                    Err(error) => eprintln!("kapel: the idle session {} is not ended: {error}", session.number),
                }
            }
            closed
        });
        found.unwrap_or_default()
    }
}

fn end(core: &mut Core, project: &str, host: &Host, session: &Closed) -> Result<(), String> {
    if session.subcenter {
        return crate::subwake::report(core, project, &session.number, crate::subwake::IDLE);
    }
    crate::subdesk::end_session(core, project, &session.number, crate::subwake::IDLE)?;
    host.close(&session.number);
    Ok(())
}

/// The hosted sessions with nothing to do, each with the length of its conversation.
fn waiting_sessions(core: &Core, project: &str, plan: &PlanFile, host: &Host) -> Vec<(Closed, u64)> {
    let events = core.events_of(project);
    let reported = crate::subwake::cached_in(core, events.iter().copied(), project);
    let subcenters = live_subcenters_in(core, events.iter().copied(), project);
    let registry = Registry::shared(core.events_after(0));
    let others = registry.list().into_iter().filter(|entry| {
        let number = &entry.record.number;
        entry.project == project && (number.starts_with("creation-") || number.starts_with("owner-"))
    });
    let others = others.map(|entry| (entry.record.number.clone(), false));
    let subcenters = subcenters.into_iter().filter(|number| !reported.contains(number));
    let hosted: Vec<(String, bool)> = subcenters.map(|number| (number, true)).chain(others).collect();
    if hosted.iter().all(|(number, _)| !host.runs(number)) {
        return Vec::new();
    }
    let items = waiting_from_events(core.events_after(0));
    let active = active_in(events.iter().copied());
    let busy_units: HashSet<String> = core
        .units()
        .into_iter()
        .filter(|unit| {
            use kapel_model::UnitStatus::{AtGate, InMergeQueue, Running};
            unit.project == project && matches!(unit.status, Some(Running | AtGate | InMergeQueue))
        })
        .map(|unit| unit.id)
        .collect();
    let scoped_busy = |number: &str| {
        let scope = crate::subwake::scope_items(events.iter().copied(), number);
        let scope = scope.as_array().cloned().unwrap_or_default();
        let mut own = plan.units.iter().filter(|unit| busy_units.contains(&unit.id));
        own.any(|unit| scope.iter().any(|item| item.as_str() == Some(&unit.item)))
    };
    let idle = |(number, subcenter): (String, bool)| {
        let talk = host.talk(&number).filter(|_| host.runs(&number))?;
        let asked = format!("owner-request/{number}/");
        let waits = talk.ask.is_some() || items.iter().any(|item| item.id.starts_with(&asked));
        let works = active.iter().any(|line| line.started_by == number);
        if talk.busy || waits || works || subcenter && scoped_busy(&number) {
            return None;
        }
        Some((Closed { number, subcenter }, talk.total))
    };
    hosted.into_iter().filter_map(idle).collect()
}

/// The items whose sub-center ended idle and where no unit has since been given out or unblocked: a new one
/// would only wait and end again.
pub(crate) fn rested_items<'a>(events: impl IntoIterator<Item = &'a Recorded>, plan: &PlanFile) -> HashSet<String> {
    let item_of: HashMap<&str, &str> = plan.units.iter().map(|u| (u.id.as_str(), u.item.as_str())).collect();
    let mut status: HashMap<&str, &str> = HashMap::new();
    let mut rested = HashSet::new();
    for event in events.into_iter().map(Recorded::event) {
        let Some(data) = &event.data else { continue };
        if event.kind == "subcenter_report" && data["reason"] == crate::subwake::IDLE {
            let items = data["items"].as_array().into_iter().flatten();
            rested.extend(items.filter_map(|item| item.as_str().map(String::from)));
        } else if event.kind == "status"
            && let (Some(unit), Some(now)) = (event.unit.as_deref(), data["status"].as_str())
        {
            let before = status.insert(unit, now);
            let unblocked = matches!(before, Some("stuck" | "waits_answer"));
            let moved = unblocked || !matches!(now, "in_list" | "waits_slot");
            if let Some(item) = item_of.get(unit).filter(|_| moved) {
                rested.remove(*item);
            }
        }
    }
    rested
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::{ServeOptions, build_driver, tests::sample};
    use crate::sessiontask::tests::launching;
    use crate::testdir::TestDir;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_wire::inbox::record_item;
    use kapel_wire::session::{record_created, record_incoming};
    use kapel_wire::status::record_move_in;
    use kapel_word::{InboxItem, InboxKind};
    use serde_json::json;
    use std::time::Instant;

    type R = Result<(), Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
        wave = 1
        item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
        [[unit]]
        id = "U-1"
        item = "P-1"
        title = "t"
        files = ["a.rs"]
        size = 5
        check = "c"
        what = "w"
    "#;

    /// A journal and a host with a sub-center of P-1 and a creation session, both between turns.
    fn waiting(name: &str) -> Result<(TestDir, Core, PlanFile, Host), Box<dyn std::error::Error>> {
        let dir = TestDir::new("idlesessions", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let host = Host::new()?;
        for (number, role) in [("S-7", Role::Center), ("creation-3", Role::Executor)] {
            let mut launch = launching("sh")?;
            launch.tag.record.number = number.into();
            launch.tag.record.role = role;
            launch.tag.record.started_by = Some("1".into());
            launch.tag.unit = String::new();
            record_created(&mut core, &launch.tag.record, "p")?;
            let init = kapel_claude::parse_line(r#"{"type":"system","subtype":"init","model":"m"}"#);
            record_incoming(&mut core, &launch.tag.record, "p", &init.map_err(|e| format!("{e:?}"))?)?;
            host.launch(launch)?;
        }
        let mut scope = crate::recover::program_event("p", "subcenter_scope", None);
        scope.data = Some(json!({"owner": "S-7", "items": ["P-1"], "areas": []}));
        core.record(scope)?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let busy = |number: &str| host.talk(number).is_none_or(|talk| talk.busy);
        while (busy("S-7") || busy("creation-3")) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, plan, host))
    }

    fn numbers(closed: &[Closed]) -> Vec<(&str, bool)> {
        closed.iter().map(|c| (c.number.as_str(), c.subcenter)).collect()
    }

    #[test]
    fn an_idle_subcenter_and_creation_session_are_closed_after_the_setting_and_not_before() -> R {
        let (_dir, mut core, plan, host) = waiting("closed")?;
        let mut idle = IdleSessions::default();
        for now in [1000, 1599] {
            assert_eq!(idle.sweep(&mut core, "p", &plan, &host, 0, now), [], "{now}");
        }
        let closed = idle.sweep(&mut core, "p", &plan, &host, 0, 1600);
        assert_eq!(numbers(&closed), [("S-7", true), ("creation-3", false)]);
        let ended: Vec<(&str, &str)> = (core.events_after(0).iter().map(Recorded::event))
            .filter(|e| matches!(e.kind.as_str(), "subcenter_report" | "session_result"))
            .filter_map(|e| e.data.as_ref())
            .filter_map(|d| Some((d["session"].as_str()?, d["reason"].as_str()?)))
            .collect();
        assert_eq!(ended, [("S-7", "idle"), ("creation-3", "idle")]);
        assert_eq!(crate::subwake::cached(&core, "p"), ["S-7"]);
        let deadline = Instant::now() + Duration::from_secs(60);
        while host.runs("creation-3") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!host.runs("creation-3") && host.runs("S-7"));
        assert_eq!(idle.sweep(&mut core, "p", &plan, &host, 1, 9000), []);
        Ok(())
    }

    #[test]
    fn a_session_with_a_running_unit_or_an_open_owner_question_stays() -> R {
        let (_dir, mut core, plan, host) = waiting("stays")?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let id = "owner-request/creation-3/9";
        let item = InboxItem::new(id, "p", InboxKind::CenterQuestion, "t", "creation-3");
        record_item(&mut core, &item.map_err(|e| format!("{e:?}"))?)?;
        let mut idle = IdleSessions::default();
        for now in [1000, 9000] {
            assert_eq!(idle.sweep(&mut core, "p", &plan, &host, 0, now), [], "{now}");
        }
        Ok(())
    }

    #[test]
    fn an_idle_item_rests_while_its_unit_is_only_held_and_until_it_is_given_out_or_unblocked() -> R {
        let dir = TestDir::new("idlesessions", "rested")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let report = |core: &mut Core| {
            let mut event = crate::recover::program_event("p", "subcenter_report", None);
            event.data = Some(json!({"session": "S-7", "items": ["P-1"], "reason": "idle"}));
            core.record(event).map(drop)
        };
        use UnitStatus::{InList, Running, Stuck, WaitsSlot};
        let steps: [(bool, &[UnitStatus], bool); 4] = [
            (true, &[InList, WaitsSlot, InList], true),
            (false, &[Running], false),
            (true, &[Stuck], false),
            (true, &[InList], false),
        ];
        for (reports, moves, rests) in steps {
            if reports {
                report(&mut core)?;
            }
            for to in moves {
                record_move_in(&mut core, "p", "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            let rested = rested_items(core.events_after(0), &plan);
            assert_eq!(rested.contains("P-1"), rests, "{moves:?}");
        }
        Ok(())
    }

    #[test]
    fn a_second_idle_tick_runs_no_gated_pass() -> R {
        let (dir, repo) = sample("idlesessions-tick")?;
        std::fs::write(repo.join("plan.toml"), "wave = 1\n")?;
        let claude = crate::standin::install(&dir.0, "claude", "drain\n")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let options = ServeOptions {
            project: repo,
            config_text: "usage_assumed_percent = 10".into(),
            claude: claude.to_string_lossy().into_owned(),
        };
        let mut driver = build_driver(&mut core, options)?;
        for _ in 0..5 {
            driver.turn(&mut core);
        }
        let settled = passes_run();
        driver.turn(&mut core);
        assert_eq!(passes_run(), settled);
        core.record_owner_command("go", &json!({}))?;
        driver.turn(&mut core);
        assert!(passes_run() > settled);
        Ok(())
    }
}
