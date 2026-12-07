//! Sample information of the project card: folders, tokens, links and systems.

use std::collections::{BTreeMap, BTreeSet};

use crate::data::Refusal;
use crate::data::card::{CardInfo, Folder, Link, LinkState, TokenUse};

const MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];
const EFFORTS: [&str; 3] = ["low", "medium", "high"];

/// Sample state: the information of every project and the systems to choose.
pub struct State {
    pub infos: BTreeMap<String, CardInfo>,
    pub systems: Vec<(String, String)>,
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_owned(), b.to_owned())
}

impl Default for State {
    fn default() -> Self {
        let link = |id: &str, label: &str, state, limit_percent| Link {
            id: id.to_owned(),
            label: label.to_owned(),
            model: "opus".to_owned(),
            effort: "medium".to_owned(),
            state,
            limit_percent: Some(limit_percent),
        };
        let folder = |device: &str, dir: &str, primary| Folder {
            device: device.to_owned(),
            dir: dir.to_owned(),
            primary,
        };
        let shop = CardInfo {
            folders: vec![
                folder("desk-linux", "/work/shop-bot", true),
                folder("laptop-windows", "C:/work/shop-bot", false),
            ],
            repository: "git@repo.example:team/shop-bot.git".to_owned(),
            tokens: vec![TokenUse {
                model: "opus".to_owned(),
                percent: 42,
                amount: "1300k".to_owned(),
            }],
            links: vec![
                link("claude-3", "Claude Code · account 3", LinkState::Connected, 42),
                link("claude-1", "Claude Code · account 1", LinkState::LimitUsed, 100),
                link("claude-2", "Claude Code · account 2", LinkState::LimitUsed, 100),
            ],
            system: "Standard build".to_owned(),
            networked: false,
            types_not_checked: Vec::new(),
            sessions_total: Some(12),
            jobs_total: Some(40),
            hot_spots: Vec::new(),
        };
        let crm = CardInfo {
            folders: vec![folder("console-linux", "/work/crm-sync", true)],
            links: vec![link("codex-1", "Codex · account 1", LinkState::Connected, 0)],
            ..shop.clone()
        };
        let kapel = CardInfo {
            folders: vec![folder("desk-linux", "/work/kapel", true)],
            repository: "git@repo.example:team/kapel.git".to_owned(),
            links: vec![link("claude-3", "Claude Code · account 3", LinkState::Connected, 42)],
            ..shop.clone()
        };
        Self {
            infos: [("shop-bot", shop), ("crm-sync", crm), ("kapel", kapel)]
                .map(|(n, i)| (n.to_owned(), i))
                .into(),
            systems: vec![pair("Standard build", "Full cycle"), pair("Light build", "Short cycle")],
        }
    }
}

/// The value after `current` in `order`, wrapping; the first one for an unknown value.
fn next(order: &[&str], current: &str) -> String {
    let at = order.iter().position(|v| *v == current).map_or(0, |i| i + 1);
    order[at % order.len()].to_owned()
}

impl State {
    pub fn set_system(&mut self, project: &str, system: &str) -> Result<(), Refusal> {
        if !self.systems.iter().any(|(n, _)| n == system) {
            return Err(Refusal::NotFound);
        }
        self.infos.get_mut(project).ok_or(Refusal::NotFound)?.system = system.to_owned();
        Ok(())
    }

    /// The names of the connections of all projects, each once.
    pub fn link_names(&self) -> Vec<String> {
        let all = self
            .infos
            .values()
            .flat_map(|info| info.links.iter().map(|l| l.id.clone()));
        all.collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// Sets the links of the project in the given order with the primary first; a new one is copied from the project that has it.
    pub fn set_links(&mut self, project: &str, links: &[String], primary: &str) -> Result<(), Refusal> {
        if !links.iter().any(|name| name == primary) {
            return Err(Refusal::Invalid);
        }
        if links.iter().enumerate().any(|(i, name)| links[..i].contains(name)) {
            return Err(Refusal::Invalid);
        }
        let all: Vec<Link> = self.infos.values().flat_map(|info| info.links.clone()).collect();
        let mut chosen = Vec::new();
        for name in links {
            let own = self.infos.get(project).ok_or(Refusal::NotFound)?.links.iter();
            let found = own.chain(all.iter()).find(|l| l.id == *name);
            chosen.push(found.ok_or(Refusal::NotFound)?.clone());
        }
        chosen.sort_by_key(|l| l.id != primary);
        self.infos.get_mut(project).ok_or(Refusal::NotFound)?.links = chosen;
        Ok(())
    }

    /// Moves the model of the link when `model` is set, its effort otherwise.
    pub fn cycle(&mut self, project: &str, link: &str, model: bool) -> Result<(), Refusal> {
        let links = &mut self.infos.get_mut(project).ok_or(Refusal::NotFound)?.links;
        let l = links.iter_mut().find(|l| l.id == link).ok_or(Refusal::NotFound)?;
        if model {
            l.model = next(&MODELS, &l.model);
        } else {
            l.effort = next(&EFFORTS, &l.effort);
        }
        Ok(())
    }

    /// Keeps the networked record of the project.
    pub fn set_networked(&mut self, project: &str, value: bool) -> Result<(), Refusal> {
        self.infos.get_mut(project).ok_or(Refusal::NotFound)?.networked = value;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::CardSource;
    use crate::data::harness::HarnessSource;
    use crate::sample::Sample;

    #[test]
    fn the_networked_record_is_kept_and_toggled() {
        let mut sample = Sample::default();
        assert!(!sample.card_info("kapel").is_some_and(|info| info.networked));
        assert_eq!(sample.set_networked("kapel", true), Ok(()));
        assert!(sample.card_info("kapel").is_some_and(|info| info.networked));
        assert_eq!(sample.set_networked("kapel", false), Ok(()));
        assert!(!sample.card_info("kapel").is_some_and(|info| info.networked));
        assert_eq!(sample.set_networked("none", true), Err(Refusal::NotFound));
    }

    #[test]
    fn the_model_cycles_opus_sonnet_haiku() {
        let mut sample = Sample::default();
        let mut seen = Vec::new();
        for _ in 0..3 {
            assert_eq!(sample.cycle_link_model("shop-bot", "claude-3"), Ok(()));
            seen.push(sample.card_info("shop-bot").map(|i| i.links[0].model.clone()));
        }
        assert_eq!(seen, ["sonnet", "haiku", "opus"].map(|m| Some(m.to_owned())));
        assert_eq!(sample.cycle_link_effort("shop-bot", "claude-3"), Ok(()));
        assert_eq!(sample.cycle_link_effort("shop-bot", "nope"), Err(Refusal::NotFound));
    }

    #[test]
    fn the_card_connections_agree_with_the_sample_connections() {
        let sample = Sample::default();
        let known = sample.links();
        let infos = &sample.card.info.infos;
        let used = known.iter().flat_map(|l| &l.projects);
        assert!(used.into_iter().all(|project| infos.contains_key(project)));
        for (project, info) in infos {
            let mut shown: Vec<_> = info
                .links
                .iter()
                .map(|l| (l.id.clone(), l.label.clone(), l.state.label()))
                .collect();
            let mut expected: Vec<_> = known
                .iter()
                .filter(|l| l.projects.contains(project))
                .map(|l| (l.id.clone(), l.label(), l.state.label()))
                .collect();
            shown.sort();
            expected.sort();
            assert_eq!(shown, expected, "{project}");
        }
    }

    #[test]
    fn an_unknown_system_is_not_found() {
        let mut sample = Sample::default();
        assert_eq!(sample.set_project_system("shop-bot", "Nothing"), Err(Refusal::NotFound));
        assert_eq!(sample.set_project_system("shop-bot", "Light build"), Ok(()));
        assert_eq!(
            sample.card_info("shop-bot").map(|i| i.system),
            Some("Light build".to_owned())
        );
    }
}
