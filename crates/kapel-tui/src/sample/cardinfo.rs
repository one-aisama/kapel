//! Sample information of the project card: folders, tokens, links and systems.

use std::collections::BTreeMap;

use crate::data::card::{CardInfo, Folder, Link, LinkState, TokenUse};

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
            limit_percent,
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
                link("claude-main", "Claude Code · main", LinkState::Connected, 42),
                link("claude-spare", "Claude Code · spare", LinkState::LimitUsed, 100),
                link("codex-main", "Codex · main", LinkState::NoLogin, 0),
                link("grok-main", "Grok · main", LinkState::Disconnected, 0),
            ],
            system: "Standard build".to_owned(),
            sessions_total: 12,
            jobs_total: 40,
        };
        let crm = CardInfo {
            folders: vec![folder("console-linux", "/work/crm-sync", true)],
            links: vec![link("codex-main", "Codex · main", LinkState::NoLogin, 0)],
            ..shop.clone()
        };
        Self {
            infos: [("shop-bot", shop), ("crm-sync", crm)]
                .map(|(n, i)| (n.to_owned(), i))
                .into(),
            systems: vec![pair("Standard build", "Full cycle"), pair("Light build", "Short cycle")],
        }
    }
}
