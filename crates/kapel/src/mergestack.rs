//! The running merges of one project, in queue order: the first one is next to move main (R-074, R-041).

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_wire::buildloop::Signal;
use kapel_wire::fullrun::fold;
use serde_json::{Value, json};

use crate::feed::{FeedParts, program_event, steps, write};
use crate::mergejob::{MergeAsk, Ran, Settled, settle, spawn_merge_flagged};
use crate::queued::next_queued;
use crate::suite::Suites;

/// One running merge.
pub(crate) struct Running {
    pub(crate) unit: String,
    pub(crate) thread: JoinHandle<Ran>,
    /// Set by the thread when the limiter is busy; gone once the wait is journaled.
    waited: Option<Arc<AtomicBool>>,
}

impl Running {
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn new(unit: String, thread: JoinHandle<Ran>) -> Self {
        Self {
            unit,
            thread,
            waited: None,
        }
    }
}

/// The merges in flight, the first one next to move the main branch.
#[derive(Default)]
pub(crate) struct MergeStack {
    pub(crate) running: VecDeque<Running>,
}

impl MergeStack {
    /// Settles the first merge when it is finished; one that does not move main drops all on top of
    /// it without a record. Merges start only in a call that settled nothing: until the loop has the
    /// signals of a settled merge, its unit still looks queued (R-041).
    pub(crate) fn step(&mut self, core: &mut Core, parts: &FeedParts, held: &mut HashSet<String>) -> Vec<Signal> {
        // Asked before the flags are read: a finished thread has set its flag, if it ever does.
        let finished = self.running.front().is_some_and(|run| run.thread.is_finished());
        for run in &mut self.running {
            let busy = |waited: &mut Arc<AtomicBool>| waited.load(Ordering::Acquire);
            if run.waited.take_if(busy).is_some() {
                let data = json!({"reason": "limiter busy", "gate": "merge"});
                note(core, parts, "run_waits", &run.unit, data);
            }
        }
        let Some(first) = finished.then(|| self.running.pop_front()).flatten() else {
            self.fill(core, parts, held);
            return Vec::new();
        };
        let ran = first.thread.join().map_err(|_| "the merge thread panicked".to_owned());
        let settled = ran.map_or_else(Settled::Held, |ran| settle(core, ran));
        let moved = matches!(&settled, Settled::Signals(signals)
            if signals.iter().any(|signal| matches!(signal, Signal::Merged { .. })));
        if !moved {
            self.running.clear();
        }
        match settled {
            Settled::Signals(signals) => return signals,
            Settled::Retry(why) => eprintln!("kapel: the merge of unit {:?} runs again: {why}", first.unit),
            Settled::Held(why) => {
                note(core, parts, "merge_blocked", &first.unit, json!({"reason": why}));
                held.insert(first.unit);
            }
            // The picker leaves it out until it enters the queue again (R-134).
            Settled::Left => {}
        }
        Vec::new()
    }

    /// Starts one queued unit while no merge is running and no red is open.
    fn fill(&mut self, core: &Core, parts: &FeedParts, held: &HashSet<String>) {
        let name = &parts.project.name;
        if !self.running.is_empty() || fold(core, name).open_red.is_some() {
            return;
        }
        let events = core.events_after(0);
        let Some((unit, change)) = next_queued(&parts.plan, events, name, held) else {
            return;
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let ask = MergeAsk {
            project: name.clone(),
            repo: parts.repo.clone(),
            folder: parts
                .units
                .join(format!("merge-{unit}-{}-{number}", std::process::id())),
            main_branch: parts.project.main_branch.clone(),
            env_version: parts.project.env_version.clone(),
            unit: unit.clone(),
            change,
            code_map: parts.project.code_map.as_ref().map(PathBuf::from),
            base: None,
            prepared: Arc::default(),
            suites: Suites::of(&parts.project, events),
        };
        let waited = Arc::new(AtomicBool::new(false));
        let steps = steps(parts, &unit, events);
        let version = crate::wire_guard::package_version(name, &unit, events);
        let thread = spawn_merge_flagged(ask, steps, parts.limiter.clone(), version, Arc::clone(&waited));
        self.running.push_back(Running {
            unit,
            thread,
            waited: Some(waited),
        });
    }
}

fn note(core: &mut Core, parts: &FeedParts, kind: &str, unit: &str, data: Value) {
    write(core, program_event(parts, kind, unit, data));
}
