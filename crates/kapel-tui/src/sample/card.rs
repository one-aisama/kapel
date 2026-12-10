//! Sample data of the project card.

use std::collections::BTreeMap;

use super::Sample;
use crate::data::Refusal;
use crate::data::card::{
    CardInfo, CardSource, Coverage, Document, DoneWork, Environment, FullRun, Limit, LimitChange, MergeState,
    MergedWork, Metric, MetricValue, Section, Structure, VersionLine, VersionState, Versions, WaitingUnit, Work,
    WorkState,
};
use crate::data::journal::{ProjectEvent, ProjectJournal};
use crate::text;

/// Sample state of the project card: the structure of every project.
pub struct State {
    pub projects: BTreeMap<String, Structure>,
    pub info: super::cardinfo::State,
    /// The numeric settings by project; only the first sample project has any.
    pub limits: BTreeMap<String, Vec<Limit>>,
}

type Works<'a> = &'a [(&'a str, WorkState)];

/// A section with works only; a work's id is its title in lower case with dashes.
fn leaf(title: &str, works: Works) -> Section {
    let work = |&(t, state): &(&str, WorkState)| Work {
        id: t.to_lowercase().replace(' ', "-"),
        title: t.to_owned(),
        state,
        note: None,
        wait: None,
    };
    Section {
        title: title.to_owned(),
        works: works.iter().map(work).collect(),
        ..Section::default()
    }
}

/// A section with sub-sections only.
fn node(title: &str, sections: Vec<Section>) -> Section {
    Section {
        sections,
        ..leaf(title, &[])
    }
}

fn done(rows: &[(&str, &str, &str)]) -> Vec<DoneWork> {
    let work = |&(date, name, unit): &(&str, &str, &str)| DoneWork {
        date: date.to_owned(),
        name: name.to_owned(),
        unit: unit.to_owned(),
        outcome: "merged".to_owned(),
    };
    rows.iter().map(work).collect()
}

impl Default for State {
    fn default() -> Self {
        use WorkState::{Active as A, Postponed as P, Waiting as W};
        let shop = Structure {
            parts: vec![
                node(
                    "Catalog",
                    vec![leaf("Search", &[("Search by name", P)]), leaf("Product page", &[])],
                ),
                node(
                    "Cart and payment",
                    vec![
                        leaf("Cart", &[("Keep items on repeated login", A)]),
                        leaf("Payment", &[("Confirm a payment", A), ("Promo codes", W)]),
                    ],
                ),
                leaf("Warehouse", &[("Return of goods", A), ("Stock by warehouse", W)]),
                leaf("Notifications", &[]),
            ],
            done: done(&[
                ("12.11", "Message templates", "U-11"),
                ("10.11", "Payment form", "U-10"),
                ("08.11", "Stock export", "U-9"),
            ]),
        };
        let crm = Structure {
            parts: vec![
                node(
                    "Contacts",
                    vec![leaf("Import", &[]), leaf("Channels", &[("Contact channels", A)])],
                ),
                leaf("Reports", &[("Deals report", W)]),
            ],
            done: done(&[("09.11", "Import from a table", "U-8")]),
        };
        let kapel = Structure {
            parts: vec![
                leaf("Control window", &[("Window pages", A), ("Keys and mouse", W)]),
                node("Environment connection", vec![leaf("Claude Code", &[])]),
            ],
            done: Vec::new(),
        };
        let named = [("shop-bot", shop), ("crm-sync", crm), ("kapel", kapel)];
        let limit = |name: &str, value, history| Limit {
            name: name.to_owned(),
            value,
            history,
        };
        let raised = LimitChange {
            was: 4,
            became: 6,
            who: "owner".to_owned(),
            why: "more units finish at once".to_owned(),
        };
        let shop_limits = vec![
            limit("merge_window", 6, vec![raised]),
            limit("rules_core_limit", 200, Vec::new()),
        ];
        Self {
            projects: named.map(|(n, s)| (n.to_owned(), s)).into(),
            info: Default::default(),
            limits: BTreeMap::from([("shop-bot".to_owned(), shop_limits)]),
        }
    }
}

/// The section that directly holds the work with this id.
fn holder<'a>(sections: &'a mut [Section], id: &str) -> Option<&'a mut Section> {
    for s in sections {
        if s.works.iter().any(|w| w.id == id) {
            return Some(s);
        }
        if let Some(found) = holder(&mut s.sections, id) {
            return Some(found);
        }
    }
    None
}

impl Sample {
    fn holder_of(&mut self, project: &str, work: &str) -> Result<&mut Section, Refusal> {
        let s = self.card.projects.get_mut(project).ok_or(Refusal::NotFound)?;
        holder(&mut s.parts, work).ok_or(Refusal::NotFound)
    }

    fn work_mut(&mut self, project: &str, work: &str) -> Result<&mut Work, Refusal> {
        let section = self.holder_of(project, work)?;
        section.works.iter_mut().find(|w| w.id == work).ok_or(Refusal::NotFound)
    }
}

impl CardSource for Sample {
    fn structure(&self, project: &str) -> Structure {
        self.card.projects.get(project).cloned().unwrap_or_default()
    }

    fn set_work_state(&mut self, project: &str, work: &str, state: WorkState) -> Result<(), Refusal> {
        self.work_mut(project, work)?.state = state;
        Ok(())
    }

    fn set_owner_word(&mut self, project: &str, work: &str, text: &str) -> Result<(), Refusal> {
        self.work_mut(project, work)?.note = Some(text.to_owned());
        Ok(())
    }

    fn change_view(&mut self, project: &str, _text: &str) -> Result<(), Refusal> {
        self.card.projects.get(project).map(|_| ()).ok_or(Refusal::NotFound)
    }

    fn report_violation(&mut self, project: &str, _rule: &str, _place: &str, _text: &str) -> Result<(), Refusal> {
        self.card.projects.get(project).map(|_| ()).ok_or(Refusal::NotFound)
    }

    fn mark_not_helped(&mut self, project: &str, _check: &str, _reason: &str) -> Result<(), Refusal> {
        self.card.projects.get(project).map(|_| ()).ok_or(Refusal::NotFound)
    }

    fn add_remark(&mut self, project: &str, work: &str, text: &str) -> Result<(), Refusal> {
        let parts = &mut self.card.projects.get_mut(project).ok_or(Refusal::NotFound)?.parts;
        let id = (1..)
            .map(|n| format!("remark-{n}"))
            .find(|id| holder(parts, id).is_none())
            .ok_or(Refusal::NotFound)?;
        let section = holder(parts, work).ok_or(Refusal::NotFound)?;
        section.works.push(Work {
            id,
            title: text.to_owned(),
            state: WorkState::New,
            note: Some(text::t("card.remark_note")),
            wait: None,
        });
        Ok(())
    }

    fn card_info(&self, project: &str) -> Option<CardInfo> {
        self.card.info.infos.get(project).cloned()
    }

    fn merge_state(&self, project: &str) -> Option<MergeState> {
        let unit = |unit: &str, blocked: Option<&str>| WaitingUnit {
            unit: unit.to_owned(),
            blocked: blocked.map(str::to_owned),
        };
        let merged = |unit: &str, commit: &str, at: &str| MergedWork {
            unit: unit.to_owned(),
            commit: Some(commit.to_owned()),
            at: at.to_owned(),
            full_run: Some(FullRun {
                green: true,
                run: Some(41),
            }),
        };
        (project == "shop-bot").then(|| MergeState {
            red_head: None,
            merged: vec![
                merged("U-11", "a1f3c09", "12.11"),
                merged("U-10", "7be2d41", "10.11"),
                merged("U-9", "3c8d5e7", "08.11"),
            ],
            waiting: vec![unit("U-14", None), unit("U-15", Some("conflict with the main branch"))],
        })
    }

    fn project_journal(&self, project: &str) -> Option<ProjectJournal> {
        let event = |time: &str, kind: &str, unit: &str, outcome: Option<&str>| ProjectEvent {
            time: time.to_owned(),
            kind: kind.to_owned(),
            unit: Some(unit.to_owned()),
            role: "executor".to_owned(),
            outcome: outcome.map(str::to_owned),
            check: None,
        };
        let trigger = ProjectEvent {
            check: Some("style".to_owned()),
            ..event("09:42", "finished", "U-12", Some("green"))
        };
        self.card.projects.contains_key(project).then(|| ProjectJournal {
            lines: vec![
                event("09:10", "started", "U-12", None),
                trigger,
                event("10:05", "started", "U-13", None),
            ],
            older: true,
            notes: Vec::new(),
            note_count: 0,
        })
    }

    fn environment(&self, project: &str) -> Option<Environment> {
        let document = |name: &str, path: &str| Document {
            name: name.to_owned(),
            path: path.to_owned(),
        };
        (project == "shop-bot").then(|| Environment {
            package_version: Some("3".to_owned()),
            package_unreadable: None,
            rules: vec!["English only".to_owned(), "Tests before merge".to_owned()],
            documents: vec![
                document("Requirements", "docs/requirements.md"),
                document("Code map", "docs/code-map.md"),
            ],
        })
    }

    fn coverage(&self, project: &str) -> Option<Coverage> {
        (project == "shop-bot").then(|| Coverage {
            gaps: vec![("Backups".to_owned(), String::new())],
            untested: vec![3],
            total: 3,
            share_percent: 33,
            traced: true,
        })
    }

    fn versions(&self, project: &str) -> Option<Versions> {
        let line = |version: &str, state, commit: &str| VersionLine {
            version: version.to_owned(),
            state,
            commit: Some(commit.to_owned()),
            restored_of: None,
            kept: Vec::new(),
            build: None,
            changes: Vec::new(),
            folder: None,
        };
        let mut newest = line("1.4", VersionState::Fast, "c41d9a2");
        let hash = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        newest.kept = vec![("dist/shop-bot.tar.gz".to_owned(), hash.to_owned())];
        newest.build = Some("c41d9a2 3 cargo build --release".to_owned());
        newest.changes = vec!["Added".to_owned(), "- Order search".to_owned()];
        newest.folder = Some("releases/shop-bot/1.4".to_owned());
        (project == "shop-bot").then(|| Versions {
            current_stable: Some("1.2".to_owned()),
            rows: vec![
                newest,
                line("1.3", VersionState::Waits, "7be2d41"),
                line("1.2", VersionState::Released, "a1f3c09"),
            ],
            release_files_off: false,
        })
    }

    fn metrics(&self, project: &str) -> Option<Vec<Metric>> {
        let entry = |key: &str, value| (key.to_owned(), value);
        let metric = |name: &str, entries| Metric {
            name: name.to_owned(),
            definition: format!("{name}: sample definition"),
            entries,
        };
        (project == "shop-bot").then(|| {
            vec![
                metric(
                    "Rework",
                    vec![
                        entry("1.4", MetricValue::Number("0.4".to_owned())),
                        entry("1.3", MetricValue::NoData),
                    ],
                ),
                metric(
                    "Passed first time",
                    vec![entry("1.4", MetricValue::Share { part: 7, whole: 9 })],
                ),
            ]
        })
    }

    fn limits(&self, project: &str) -> Vec<Limit> {
        self.card.limits.get(project).cloned().unwrap_or_default()
    }

    fn set_limit(&mut self, project: &str, name: &str, value: u64, why: &str) -> Result<(), Refusal> {
        if value == 0 {
            return Err(Refusal::Said("a limit cannot be zero".to_owned()));
        }
        let rows = self.card.limits.get_mut(project).ok_or(Refusal::NotFound)?;
        let row = rows.iter_mut().find(|l| l.name == name).ok_or(Refusal::NotFound)?;
        let (who, why) = ("owner".to_owned(), why.to_owned());
        row.history.push(LimitChange {
            was: row.value,
            became: value,
            who,
            why,
        });
        row.value = value;
        Ok(())
    }

    fn systems_to_choose(&self) -> Vec<(String, String)> {
        self.card.info.systems.clone()
    }

    fn set_project_system(&mut self, project: &str, system: &str) -> Result<(), Refusal> {
        self.card.info.set_system(project, system)
    }

    fn connections_to_choose(&self) -> Vec<String> {
        self.card.info.link_names()
    }

    fn set_project_links(&mut self, project: &str, links: &[String], primary: &str) -> Result<(), Refusal> {
        self.card.info.set_links(project, links, primary)
    }

    fn cycle_link_model(&mut self, project: &str, link: &str) -> Result<(), Refusal> {
        self.card.info.cycle(project, link, true)
    }

    fn cycle_link_effort(&mut self, project: &str, link: &str) -> Result<(), Refusal> {
        self.card.info.cycle(project, link, false)
    }

    fn set_networked(&mut self, project: &str, value: bool) -> Result<(), Refusal> {
        self.card.info.set_networked(project, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::PartState;

    #[test]
    fn finished_works_of_the_sample_carry_unit_ids() {
        let sample = Sample::default();
        let units: Vec<_> = sample.structure("shop-bot").done.into_iter().map(|w| w.unit).collect();
        assert_eq!(units, ["U-11", "U-10", "U-9"]);
        assert_eq!(sample.structure("crm-sync").done[0].unit, "U-8");
    }

    #[test]
    fn the_sample_has_events_for_its_projects_only() {
        let sample = Sample::default();
        let journal = sample.project_journal("shop-bot").map(|j| j.lines.len());
        assert_eq!(journal, Some(3));
        assert_eq!(sample.project_journal("nothing"), None);
    }

    #[test]
    fn the_sample_accepts_a_did_not_help_mark() {
        let mut sample = Sample::default();
        assert_eq!(sample.mark_not_helped("shop-bot", "fmt", "noise"), Ok(()));
    }

    #[test]
    fn a_remark_lands_in_the_same_section() {
        let mut sample = Sample::default();
        let added = sample.add_remark("shop-bot", "confirm-a-payment", "Refund flow");
        assert_eq!(added, Ok(()));
        let parts = sample.structure("shop-bot").parts;
        let payment = &parts[1].sections[1];
        let titles: Vec<_> = payment.works.iter().map(|w| w.title.as_str()).collect();
        assert_eq!(titles, ["Confirm a payment", "Promo codes", "Refund flow"]);
        assert_eq!(payment.works[2].note, Some(text::t("card.remark_note")));
    }

    #[test]
    fn a_repeated_remark_gets_its_own_id() {
        let mut sample = Sample::default();
        for _ in 0..2 {
            assert_eq!(sample.add_remark("shop-bot", "promo-codes", "Promo codes"), Ok(()));
        }
        let set = sample.set_work_state("shop-bot", "remark-2", WorkState::Removed);
        assert_eq!(set, Ok(()));
        let parts = sample.structure("shop-bot").parts;
        let states: Vec<_> = parts[1].sections[1].works.iter().map(|w| w.state).collect();
        assert_eq!(states[2], WorkState::New);
        assert_eq!(states[3], WorkState::Removed);
    }

    #[test]
    fn a_state_change_shows_in_the_structure() {
        let mut sample = Sample::default();
        assert_eq!(sample.structure("crm-sync").parts[0].state(), PartState::Active);
        let set = sample.set_work_state("crm-sync", "contact-channels", WorkState::Removed);
        assert_eq!(set, Ok(()));
        assert_eq!(sample.structure("crm-sync").parts[0].state(), PartState::Empty);
        assert_eq!(sample.set_owner_word("crm-sync", "deals-report", "keep"), Ok(()));
        let report = &sample.structure("crm-sync").parts[1].works[0];
        assert_eq!(report.id, "deals-report");
        assert_eq!(report.note, Some("keep".to_owned()));
    }

    #[test]
    fn cycling_the_effort_changes_medium_to_high() {
        let mut sample = Sample::default();
        let effort = |s: &Sample| s.card_info("shop-bot").map(|i| i.links[0].effort.clone());
        assert_eq!(effort(&sample), Some("medium".to_owned()));
        assert_eq!(sample.cycle_link_effort("shop-bot", "claude-3"), Ok(()));
        assert_eq!(effort(&sample), Some("high".to_owned()));
    }

    #[test]
    fn only_shop_bot_has_a_merge_section_with_one_blocked_unit() {
        let sample = Sample::default();
        let shown = sample.merge_state("shop-bot").map(|state| {
            let blocked: Vec<_> = state.waiting.iter().map(|u| u.blocked.is_some()).collect();
            (state.red_head, blocked)
        });
        assert_eq!(shown, Some((None, vec![false, true])));
        assert_eq!(sample.merge_state("crm-sync"), None);
    }

    #[test]
    fn the_sample_merged_units_are_the_finished_works_newest_first() {
        let sample = Sample::default();
        let merged = sample
            .merge_state("shop-bot")
            .map(|state| state.merged)
            .unwrap_or_default();
        let units: Vec<_> = merged.iter().map(|m| m.unit.clone()).collect();
        let done: Vec<_> = sample.structure("shop-bot").done.into_iter().map(|w| w.unit).collect();
        assert_eq!(units, done);
        assert!(merged.iter().all(|m| m.commit.is_some()));
    }

    #[test]
    fn only_shop_bot_has_a_sample_environment() {
        let sample = Sample::default();
        let shown = sample.environment("shop-bot").map(|env| {
            let sizes = (env.rules.len(), env.documents.len());
            (env.package_version, sizes)
        });
        assert_eq!(shown, Some((Some("3".to_owned()), (2, 2))));
        assert_eq!(sample.environment("crm-sync"), None);
    }

    #[test]
    fn no_sample_gap_note_repeats_the_gap_word() {
        let coverage = Sample::default().coverage("shop-bot");
        let gaps = coverage.map(|c| c.gaps).unwrap_or_default();
        assert!(!gaps.is_empty());
        assert!(gaps.iter().all(|(_, note)| note != "gap"));
    }

    #[test]
    fn only_shop_bot_has_sample_metrics() {
        let sample = Sample::default();
        let names: Vec<_> = sample
            .metrics("shop-bot")
            .iter()
            .flatten()
            .map(|m| m.name.clone())
            .collect();
        assert_eq!(names, ["Rework", "Passed first time"]);
        assert_eq!(sample.metrics("crm-sync"), None);
    }

    #[test]
    fn only_shop_bot_has_sample_versions_newest_first() {
        let sample = Sample::default();
        let rows = sample.versions("shop-bot").map(|v| v.rows).unwrap_or_default();
        let states: Vec<_> = rows.iter().map(|r| r.state).collect();
        assert_eq!(
            states,
            [VersionState::Fast, VersionState::Waits, VersionState::Released]
        );
        assert_eq!(sample.versions("crm-sync"), None);
    }

    #[test]
    fn only_shop_bot_has_two_sample_limits_one_of_them_changed() {
        let sample = Sample::default();
        let limits = sample.limits("shop-bot");
        let shown: Vec<_> = limits.iter().map(|l| (l.value, l.history.len())).collect();
        assert_eq!(shown, [(6, 1), (200, 0)]);
        assert_eq!(limits[0].history[0].became, limits[0].value);
        assert!(sample.limits("crm-sync").is_empty());
    }

    #[test]
    fn setting_a_sample_limit_grows_its_history() {
        let mut sample = Sample::default();
        assert_eq!(sample.set_limit("shop-bot", "rules_core_limit", 250, "bigger"), Ok(()));
        let row = &sample.limits("shop-bot")[1];
        assert_eq!((row.value, row.history.len()), (250, 1));
        let last = &row.history[0];
        assert_eq!((last.was, last.became, last.why.as_str()), (200, 250, "bigger"));
        assert_eq!(sample.set_limit("shop-bot", "nope", 1, "x"), Err(Refusal::NotFound));
        assert_eq!(
            sample.set_limit("crm-sync", "merge_window", 1, "x"),
            Err(Refusal::NotFound)
        );
    }

    #[test]
    fn a_sample_project_holds_links_and_an_unknown_one_none() {
        let mut sample = Sample::default();
        let info = sample.card_info("shop-bot");
        assert_eq!(info.map(|i| i.links.len()), Some(3));
        assert_eq!(sample.card_info("nope"), None);
        assert_eq!(sample.systems_to_choose().len(), 2);
        let names = sample.connections_to_choose();
        let keep = [names[1].clone(), names[0].clone()];
        assert_eq!(sample.set_project_links("shop-bot", &keep, &keep[0]), Ok(()));
        assert_eq!(sample.set_project_links("shop-bot", &keep, "x"), Err(Refusal::Invalid));
        let ids = |s: &Sample| {
            s.card_info("shop-bot")
                .map(|i| i.links.into_iter().map(|l| l.id).collect::<Vec<_>>())
        };
        assert_eq!(ids(&sample), Some(keep.to_vec()));
        let more = ["claude-3".to_owned(), "codex-1".to_owned(), "codex-1".to_owned()];
        assert_eq!(
            sample.set_project_links("shop-bot", &more, "claude-3"),
            Err(Refusal::Invalid)
        );
        let more = [more[1].clone(), more[0].clone()];
        assert_eq!(sample.set_project_links("kapel", &more, "claude-3"), Ok(()));
        assert_eq!(
            sample
                .card_info("kapel")
                .map(|i| i.links.into_iter().map(|l| l.id).collect::<Vec<_>>()),
            Some(vec!["claude-3".to_owned(), "codex-1".to_owned()])
        );
    }
}
