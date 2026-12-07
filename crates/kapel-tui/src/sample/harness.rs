//! Sample data of the harness.

use super::Sample;
use crate::data::Refusal;
use crate::data::card::{CardSource, LinkState};
use crate::data::harness::{HarnessLink, HarnessSource};
use crate::text::t;
use kapel_link::ConnectionRecordRow;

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

/// The device a new sample connection is installed on.
const HOME_DEVICE: &str = "desk-linux";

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

    /// The project's own listing in its order, the first one primary; a listed id with no harness link is left out.
    fn connection_records(&self, project: &str) -> Vec<ConnectionRecordRow> {
        let listed = self.card_info(project).map(|info| info.links).unwrap_or_default();
        let found = listed
            .iter()
            .enumerate()
            .filter_map(|(at, item)| self.harness.links.iter().find(|l| l.id == item.id).map(|l| (at, l)));
        let records = found.map(|(at, l)| ConnectionRecordRow {
            name: l.id.clone(),
            harness: l.harness.clone(),
            login: l.account.clone(),
            device: l.home_device().unwrap_or_default().to_owned(),
            connected: l.state == LinkState::Connected,
            primary: at == 0,
            open_sessions: 0,
        });
        records.collect()
    }

    fn harness_kinds(&self) -> Vec<String> {
        owned(&KINDS)
    }

    /// The new link is one more account of the kind, on the first sample device; an empty label numbers it.
    fn connect_harness(&mut self, kind: &str, account: &str, _dir: &str) -> Result<(), Refusal> {
        let found = ROWS.iter().find(|row| row.1 == kind);
        let &(first, harness, _, model, _, version, ..) = found.ok_or(Refusal::NotFound)?;
        let links = &mut self.harness.links;
        if !account.is_empty() && links.iter().any(|l| l.harness == kind && l.account == account) {
            return Err(Refusal::Already);
        }
        let number = links.iter().filter(|l| l.harness == kind).count() + 1;
        let prefix = first.trim_end_matches("-1");
        let account = match account {
            "" => format!("account {number}"),
            label => label.to_owned(),
        };
        links.push(HarnessLink {
            id: format!("{prefix}-{number}"),
            harness: harness.to_owned(),
            account,
            model: model.to_owned(),
            effort: EFFORT.to_owned(),
            state: LinkState::Connected,
            version: version.to_owned(),
            devices: owned(&[HOME_DEVICE]),
            projects: Vec::new(),
        });
        Ok(())
    }

    fn disconnect(&mut self, id: &str) -> Result<(), Refusal> {
        let found = self.harness.links.iter_mut().find(|l| l.id == id);
        let link = found.ok_or(Refusal::NotFound)?;
        if link.state == LinkState::Disconnected {
            return Err(Refusal::Already);
        }
        link.state = LinkState::Disconnected;
        Ok(())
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

    #[test]
    fn a_new_connection_gets_the_next_account() {
        let mut sample = Sample::default();
        assert_eq!(sample.connect_harness("Codex", "", ""), Ok(()));
        let links = sample.links();
        let added = links.last().map(|l| (l.id.as_str(), l.label(), l.state));
        let label = "Codex · account 3".to_owned();
        assert_eq!(added, Some(("codex-3", label, LinkState::Connected)));
        assert_eq!(sample.connect_harness("unknown", "", ""), Err(Refusal::NotFound));
        assert_eq!(sample.links().len(), 7);
    }

    #[test]
    fn a_second_account_is_listed_under_its_label() {
        let mut sample = Sample::default();
        assert_eq!(sample.connect_harness("Codex", "work", ""), Ok(()));
        let added = sample.links().pop().map(|l| l.label());
        assert_eq!(added.as_deref(), Some("Codex · work"));
    }

    #[test]
    fn a_duplicate_label_is_refused() {
        let mut sample = Sample::default();
        assert_eq!(sample.connect_harness("Codex", "work", ""), Ok(()));
        assert_eq!(sample.connect_harness("Codex", "work", ""), Err(Refusal::Already));
        assert_eq!(sample.links().len(), 7);
    }

    #[test]
    fn disconnect_twice_is_already() {
        let mut sample = Sample::default();
        assert_eq!(sample.disconnect("codex-1"), Ok(()));
        assert!(sample.capabilities("codex-1").iter().all(|(_, on)| !on));
        assert_eq!(sample.disconnect("codex-1"), Err(Refusal::Already));
        assert_eq!(sample.disconnect("unknown"), Err(Refusal::NotFound));
    }

    #[test]
    fn the_records_follow_the_listing_of_the_project() {
        let mut sample = Sample::default();
        let records = |sample: &Sample, project| -> Vec<_> {
            let rows = sample.connection_records(project);
            rows.into_iter().map(|r| (r.name, r.primary)).collect()
        };
        let before = records(&sample, "shop-bot");
        let want = [("claude-3", true), ("claude-1", false), ("claude-2", false)];
        assert_eq!(before, want.map(|(n, p)| (n.to_owned(), p)));
        let order = ["claude-2", "claude-3"].map(str::to_owned);
        assert_eq!(sample.set_project_links("shop-bot", &order, "claude-2"), Ok(()));
        let after = records(&sample, "shop-bot");
        assert_eq!(
            after,
            vec![("claude-2".to_owned(), true), ("claude-3".to_owned(), false)]
        );
        assert!(sample.connection_records("none").is_empty());
    }
}
