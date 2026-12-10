//! The wake of a waiting sub-center before its prompt cache expires, or its end for a fresh one (R-091).

use std::collections::{HashMap, HashSet};

use kapel_core::core::Core;
use kapel_journal::{Event, Recorded};
use kapel_metrics::kind::{CONTEXT_USE, TOKENS_USED};
use kapel_sessions::WaitDecision;
use kapel_wire::scopequeue::{live_subcenters, live_subcenters_in};
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::waker::decide_for_session;
use serde_json::{Value, json};

/// The reason of the report of a sub-center ended for a fresh one.
pub(crate) const CACHE: &str = "cache";
const REPORT: &str = "subcenter_report";
const KEEP_ALIVE: &str = "Keep-alive: there is nothing to do now; answer with the one word: waiting.";
/// The cost of a fresh start, in wakes, while the journal has no tokens to tell it.
const UNKNOWN_FRESH_COST: f64 = 2.0;

/// Decides for each live sub-center of `waiting`, whose value is when its wait was first seen: a wake sends the
/// keep-alive, an end records its report. Either takes it out of `waiting`.
pub(crate) fn sweep(
    core: &mut Core,
    project: &str,
    waiting: &mut HashMap<String, Option<u64>>,
    now_secs: u64,
    mut send: impl FnMut(&str, &str),
) -> Result<(), String> {
    let settings = settings_from_events(core.events_after(0), project).map_err(|e| e.to_string())?;
    let ttl = settings.get("cache_ttl_secs").unwrap_or(3600);
    for number in live_subcenters(core, project) {
        let Some(since) = waiting.get_mut(&number) else {
            continue;
        };
        let idle = now_secs.saturating_sub(*since.get_or_insert(now_secs));
        let fresh = fresh_cost(core.events_after(0), &number);
        let decision = decide_for_session(core, &settings, &number, idle, ttl, None, 1.0, fresh);
        match decision.map_err(|e| e.to_string())? {
            WaitDecision::KeepWaiting => continue,
            WaitDecision::WakeNow => send(&number, KEEP_ALIVE),
            WaitDecision::EndAndStartFresh => report(core, project, &number)?,
        }
        waiting.remove(&number);
    }
    Ok(())
}

/// The cost of a fresh start in wakes: the tokens of the session's first turn over the context a wake reads again.
fn fresh_cost(events: &[Recorded], number: &str) -> f64 {
    let own = || {
        let all = events.iter().map(Recorded::event);
        all.filter(|e| e.who.session.as_deref() == Some(number))
    };
    let value = |e: &Event, key: &str| e.data.as_ref()?.get(key)?.as_u64();
    let start = own().find(|e| e.kind == TOKENS_USED);
    let start = start.and_then(|e| value(e, "tokens"));
    let context = own().rfind(|e| e.kind == CONTEXT_USE);
    let context = context.and_then(|e| value(e, "used"));
    match (start, context) {
        (Some(start), Some(context)) if context > 0 => start as f64 / context as f64,
        _ => UNKNOWN_FRESH_COST,
    }
}

/// Records the report of the sub-center with the reason cache.
fn report(core: &mut Core, project: &str, number: &str) -> Result<(), String> {
    let scopes = core.events_after(0).iter().map(Recorded::event);
    let mut own = scopes
        .filter(|e| e.kind == "subcenter_scope" && e.project == project)
        .filter_map(|e| e.data.as_ref());
    let items = own.find(|data| data["owner"] == number);
    let items = items.map_or(Value::Null, |data| data["items"].clone());
    let mut event = crate::recover::program_event(project, REPORT, None);
    event.data = Some(json!({"session": number, "items": items, "reason": CACHE}));
    core.record(event).map(drop).map_err(|e| e.to_string())
}

/// The live sub-centers with a report of reason cache: they are still to be closed.
pub(crate) fn cached(core: &Core, project: &str) -> Vec<String> {
    cached_in(core, core.events_after(0), project)
}

/// The same for events given one by one, such as the project's events from the index.
pub(crate) fn cached_in<'a>(
    core: &Core,
    events: impl IntoIterator<Item = &'a Recorded> + Clone,
    project: &str,
) -> Vec<String> {
    let reports = events.clone().into_iter().map(Recorded::event);
    let reports = reports.filter(|e| e.kind == REPORT && e.project == project);
    let data = reports.filter_map(|e| e.data.as_ref());
    let named: HashSet<&str> = data
        .filter(|d| d["reason"] == CACHE)
        .filter_map(|d| d["session"].as_str())
        .collect();
    let mut live = live_subcenters_in(core, events, project);
    live.retain(|number| named.contains(number.as_str()));
    live
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_subcenter_is_woken_only_at_the_ttl_less_the_margin() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::testdir::TestDir::new("subwake", "due")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut scope = crate::recover::program_event("p", "subcenter_scope", None);
        scope.data = Some(json!({"owner": "S-1", "items": ["P-1"], "areas": []}));
        core.record(scope)?;
        let mut waiting = HashMap::from([("S-1".to_string(), None)]);
        let mut sent = Vec::new();
        // The default cache lives 3600 seconds and the margin is 300.
        for (now, wakes) in [(1000, 0), (4299, 0), (4300, 1), (9000, 1)] {
            let send = |number: &str, text: &str| sent.push((number.to_string(), text.to_string()));
            sweep(&mut core, "p", &mut waiting, now, send)?;
            assert_eq!(sent.len(), wakes, "{now}");
        }
        assert_eq!(sent, [("S-1".to_string(), KEEP_ALIVE.to_string())]);
        assert!(cached(&core, "p").is_empty());
        Ok(())
    }

    #[test]
    fn only_a_live_subcenter_with_a_cache_report_is_cached() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::testdir::TestDir::new("subwake", "cached")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for owner in ["S-1", "S-2"] {
            let mut scope = crate::recover::program_event("p", "subcenter_scope", None);
            scope.data = Some(json!({"owner": owner, "items": ["P-1"], "areas": []}));
            core.record(scope)?;
        }
        for (session, reason) in [("S-1", "done"), ("S-2", CACHE)] {
            let mut event = crate::recover::program_event("p", REPORT, None);
            event.data = Some(json!({"session": session, "items": [], "reason": reason}));
            core.record(event)?;
        }
        assert_eq!(cached(&core, "p"), ["S-2"]);
        Ok(())
    }
}
