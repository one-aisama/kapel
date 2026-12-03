//! Sample data of the harness.

use super::Sample;
use crate::data::card::LinkState;
use crate::data::harness::{HarnessLink, HarnessSource};
use crate::text::t;

/// Id, harness, account, model, state, version, devices, projects.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    LinkState,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

const ROWS: [Row; 6] = [
    (
        "claude-1",
        "Claude Code",
        "account 1",
        "opus",
        LinkState::LimitUsed,
        "2.1.0",
        &["desk-linux", "console-linux"],
        &["shop-bot"],
    ),
    (
        "claude-2",
        "Claude Code",
        "account 2",
        "opus",
        LinkState::LimitUsed,
        "2.1.0",
        &["desk-linux"],
        &["shop-bot"],
    ),
    (
        "claude-3",
        "Claude Code",
        "account 3",
        "opus",
        LinkState::Connected,
        "2.1.0",
        &["desk-linux", "console-linux", "laptop-windows"],
        &["shop-bot", "kapel"],
    ),
    (
        "codex-1",
        "Codex",
        "account 1",
        "gpt-5",
        LinkState::Connected,
        "0.9.0",
        &["console-linux"],
        &["crm-sync"],
    ),
    (
        "codex-2",
        "Codex",
        "account 2",
        "gpt-5",
        LinkState::NoLogin,
        "0.9.0",
        &["desk-linux"],
        &[],
    ),
    (
        "grok-1",
        "Grok Build",
        "account 1",
        "grok",
        LinkState::Connected,
        "1.0.92",
        &["desk-linux"],
        &[],
    ),
];

/// The harnesses that can be connected.
const KINDS: [&str; 3] = ["Claude Code", "Codex", "Grok Build"];

/// The locale keys of the capabilities a connection is checked for.
const CAPABILITIES: [&str; 8] = [
    "connect.cap_talk",
    "connect.cap_tools",
    "connect.cap_permissions",
    "connect.cap_interrupt",
    "connect.cap_mode",
    "connect.cap_subagents",
    "connect.cap_usage",
    "connect.cap_commands",
];

/// The effort of every sample connection.
const EFFORT: &str = "high";

/// The parts of a row as owned strings.
fn owned(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

/// Sample state of the harness.
pub struct State {
    links: Vec<HarnessLink>,
}

impl Default for State {
    fn default() -> Self {
        let links = ROWS.map(
            |(id, harness, account, model, state, version, devices, projects)| HarnessLink {
                id: id.to_owned(),
                harness: harness.to_owned(),
                account: account.to_owned(),
                model: model.to_owned(),
                effort: EFFORT.to_owned(),
                state,
                version: version.to_owned(),
                devices: owned(devices),
                projects: owned(projects),
            },
        );
        Self { links: links.into() }
    }
}

impl HarnessSource for Sample {
    fn links(&self) -> Vec<HarnessLink> {
        self.harness.links.clone()
    }

    fn harness_kinds(&self) -> Vec<String> {
        owned(&KINDS)
    }

    /// A disconnected link has none of the capabilities; an unknown id has no list.
    fn capabilities(&self, id: &str) -> Vec<(String, bool)> {
        let Some(link) = self.harness.links.iter().find(|l| l.id == id) else {
            return Vec::new();
        };
        let on = link.state != LinkState::Disconnected;
        CAPABILITIES.map(|key| (t(key), on)).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_connections_by_harness() {
        let sample = Sample::default();
        let links = sample.links();
        let count = |kind: &String| links.iter().filter(|l| &l.harness == kind).count();
        let counts: Vec<_> = sample.harness_kinds().iter().map(count).collect();
        assert_eq!((links.len(), counts), (6, vec![3, 2, 1]));
        let found = sample.capabilities("codex-1");
        assert_eq!(found.len(), 8);
        assert!(found.iter().all(|(name, on)| *on && !name.starts_with("connect.")));
        assert!(sample.capabilities("unknown").is_empty());
    }
}
