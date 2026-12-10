//! The live project card: the structure and information of a project and the choice of its system (R-127).

mod coverage;
mod environment;
mod journal;
mod limits;
mod links;
mod merge;
mod metrics;
mod ownerwork;
mod versions;

use kapel_link::{Action, ConnectionRow, DeviceFolder, ModelTokens, Page, Part, Query};

use super::Live;
use super::devices::local;
use crate::data::Refusal;
use crate::data::card::{
    CardInfo, CardSource, Coverage, DoneWork, Environment, Folder, Limit, Link, LinkState, MergeState, Metric, Section,
    Structure, TokenUse, Versions, Work, WorkState,
};
use crate::data::journal::ProjectJournal;

/// A work of the link; a status that neither waits nor is stuck is in progress.
fn work(work: kapel_link::Work) -> Work {
    let state = match work.status.as_str() {
        "in_list" => WorkState::Waiting,
        "stuck" => WorkState::Stuck,
        "waits_answer" => WorkState::WaitsAnswer,
        "waits_slot" | "waits_run" => WorkState::WaitsRun,
        _ => WorkState::Active,
    };
    Work {
        note: work.word,
        wait: work.wait,
        id: work.id,
        title: work.title,
        state,
    }
}

fn section(part: Part) -> Section {
    Section {
        view: part.view,
        title: part.name,
        sections: part.parts.into_iter().map(section).collect(),
        works: part.works.into_iter().map(work).collect(),
    }
}

/// Day and month of a time since the Unix epoch, in local time.
pub(super) fn date(at_ms: u64) -> String {
    // Days of the 400-year cycle that starts on the first of March.
    let day = (local(at_ms) / 86_400_000 + 719_468) % 146_097;
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let of_month = of_year - (153 * month + 2) / 5 + 1;
    format!("{of_month:02}.{:02}", (month + 2) % 12 + 1)
}

/// The link does not say which folder is the primary one.
fn folder(folder: DeviceFolder) -> Folder {
    Folder {
        device: folder.device,
        dir: folder.folder,
        primary: false,
    }
}

/// Each model with its share of the reported tokens; a model without a report has no amount.
fn token_use(tokens: Vec<ModelTokens>) -> Vec<TokenUse> {
    let reported = tokens.iter().filter_map(|used| used.tokens);
    let total: u128 = reported.map(u128::from).sum();
    let share = |count: u64| (u128::from(count) * 100).checked_div(total);
    let amount = |count: u64| match count {
        0..1000 => count.to_string(),
        _ => format!("{}k", count / 1000),
    };
    let used = |used: ModelTokens| TokenUse {
        model: used.model,
        percent: used
            .tokens
            .and_then(share)
            .and_then(|p| u32::try_from(p).ok())
            .unwrap_or(0),
        amount: used.tokens.map(amount).unwrap_or_default(),
    };
    tokens.into_iter().map(used).collect()
}

/// A connection by its name with its model and effort; the link carries no limit use of it.
fn connection(row: ConnectionRow) -> Link {
    let state = if row.connected {
        LinkState::Connected
    } else {
        LinkState::Disconnected
    };
    Link {
        id: row.name.clone(),
        label: row.name,
        model: row.model,
        effort: row.effort,
        state,
        limit_percent: None,
    }
}

impl CardSource for Live {
    fn structure(&self, project: &str) -> Structure {
        let name = project.to_owned();
        let Some(Page::ProjectStructure(page)) = self.page(&Query::ProjectStructure { project: name }) else {
            return Structure::default();
        };
        let finished = page.finished.into_iter();
        Structure {
            parts: page.parts.into_iter().map(section).collect(),
            done: finished
                .map(|work| DoneWork {
                    date: date(work.at_ms),
                    name: work.name,
                    unit: work.unit,
                    outcome: work.outcome,
                })
                .collect(),
        }
    }

    fn set_work_state(&mut self, project: &str, work: &str, state: WorkState) -> Result<(), Refusal> {
        Live::set_work_state(self, project, work, state)
    }

    fn add_remark(&mut self, project: &str, work: &str, text: &str) -> Result<(), Refusal> {
        Live::add_remark(self, project, work, text)
    }

    fn set_owner_word(&mut self, project: &str, work: &str, text: &str) -> Result<(), Refusal> {
        Live::set_owner_word(self, project, work, text)
    }

    fn mark_not_helped(&mut self, project: &str, check: &str, reason: &str) -> Result<(), Refusal> {
        Live::mark_not_helped(self, project, check, reason)
    }

    fn report_violation(&mut self, project: &str, rule: &str, place: &str, text: &str) -> Result<(), Refusal> {
        Live::report_violation(self, project, rule, place, text)
    }

    fn change_view(&mut self, project: &str, text: &str) -> Result<(), Refusal> {
        Live::change_view(self, project, text)
    }

    fn card_info(&self, project: &str) -> Option<CardInfo> {
        let name = || project.to_owned();
        let Page::ProjectInfo(info) = self.page(&Query::ProjectInfo { project: name() })? else {
            return None;
        };
        let Page::ProjectSettings(settings) = self.page(&Query::ProjectSettings { project: name() })? else {
            return None;
        };
        // The settings page lists every connection with the projects that use it.
        let rows = settings.connections.into_iter();
        let own = rows.filter(|row| row.projects.iter().any(|used| used == project));
        Some(CardInfo {
            folders: info.folders.into_iter().map(folder).collect(),
            repository: info.repository.unwrap_or_default(),
            tokens: token_use(info.tokens),
            links: own.map(connection).collect(),
            system: settings.system.unwrap_or_default(),
            networked: settings.networked,
            types_not_checked: settings.types_not_checked,
            // The link does not carry the totals of all time.
            sessions_total: None,
            jobs_total: None,
            hot_spots: info.hot_spots.into_iter().map(|s| (s.path, s.changes)).collect(),
        })
    }

    fn merge_state(&self, project: &str) -> Option<MergeState> {
        let project = project.to_owned();
        match self.page(&Query::ProjectMerge { project })? {
            Page::ProjectMerge(section) => Some(merge::state(section)),
            _ => None,
        }
    }

    fn project_journal(&self, project: &str) -> Option<ProjectJournal> {
        let query = Query::Journal {
            project: Some(project.to_owned()),
            unit: None,
            before_seq: None,
        };
        match self.page(&query)? {
            Page::Journal(page) => Some(journal::project_journal(page)),
            _ => None,
        }
    }

    fn environment(&self, project: &str) -> Option<Environment> {
        let project = project.to_owned();
        match self.page(&Query::ProjectEnvironment { project })? {
            Page::ProjectEnvironment(section) => Some(environment::environment(section)),
            _ => None,
        }
    }

    fn versions(&self, project: &str) -> Option<Versions> {
        let project = project.to_owned();
        match self.page(&Query::ProjectVersions { project })? {
            Page::ProjectVersions(page) => Some(versions::versions(page)),
            _ => None,
        }
    }

    fn coverage(&self, project: &str) -> Option<Coverage> {
        let project = project.to_owned();
        match self.page(&Query::ProjectCoverage { project })? {
            Page::ProjectCoverage(page) => Some(coverage::coverage(page)),
            _ => None,
        }
    }

    fn metrics(&self, project: &str) -> Option<Vec<Metric>> {
        let project = project.to_owned();
        match self.page(&Query::ProjectMetrics { project })? {
            Page::ProjectMetrics(lines) => Some(lines.into_iter().map(metrics::metric).collect()),
            _ => None,
        }
    }

    fn limits(&self, project: &str) -> Vec<Limit> {
        let project = project.to_owned();
        match self.page(&Query::ProjectLimits { project }) {
            Some(Page::ProjectLimits(rows)) => rows.into_iter().map(limits::limit).collect(),
            _ => Vec::new(),
        }
    }

    fn set_limit(&mut self, project: &str, name: &str, value: u64, why: &str) -> Result<(), Refusal> {
        limits::set(self, project, name, value, why)
    }

    fn connections_to_choose(&self) -> Vec<String> {
        links::names(self)
    }

    fn set_project_links(&mut self, project: &str, links: &[String], primary: &str) -> Result<(), Refusal> {
        links::set(self, project, links, primary)
    }

    fn cycle_link_model(&mut self, project: &str, link: &str) -> Result<(), Refusal> {
        links::cycle(self, project, link, true)
    }

    fn cycle_link_effort(&mut self, project: &str, link: &str) -> Result<(), Refusal> {
        links::cycle(self, project, link, false)
    }

    fn set_networked(&mut self, project: &str, value: bool) -> Result<(), Refusal> {
        links::networked(self, project, value)
    }

    fn systems_to_choose(&self) -> Vec<(String, String)> {
        let Some(Page::Systems(rows)) = self.page(&Query::Systems) else {
            return Vec::new();
        };
        // The link does not carry the description of a system.
        let open = rows.into_iter().filter(|row| !row.archived);
        open.map(|row| (row.name, String::new())).collect()
    }

    fn set_project_system(&mut self, project: &str, system: &str) -> Result<(), Refusal> {
        self.act(&Action::SwitchSystem {
            project: project.to_owned(),
            system: system.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, FinishedWork, HotSpot, LinkError, PartState, ProjectInfo, ProjectSettings, SystemRow};

    use super::super::tests::live;
    use super::*;

    #[test]
    fn the_structure_page_gives_parts_works_and_the_dated_journal() {
        let work = |status: &str| kapel_link::Work {
            id: status.to_owned(),
            title: "t".to_owned(),
            status: status.to_owned(),
            word: None,
            wait: None,
        };
        let part = |name: &str, works, parts| Part {
            name: name.to_owned(),
            view: false,
            state: PartState::Idle,
            works,
            parts,
        };
        let sub = part("sub", vec![work("in_list"), work("running")], Vec::new());
        let held = ["stuck", "waits_answer", "waits_slot", "waits_run"].map(work);
        let held = part("held", held.to_vec(), Vec::new());
        let finished = [("a", 0), ("b", 1_709_251_199_999), ("c", 1_796_256_000_000)];
        let finished = finished.map(|(name, at_ms)| FinishedWork {
            unit: format!("U-{name}"),
            name: name.to_owned(),
            at_ms,
            outcome: "merged".to_owned(),
        });
        let page = Page::ProjectStructure(kapel_link::Structure {
            parts: vec![part("top", Vec::new(), vec![sub, held])],
            finished: finished.to_vec(),
        });
        let shown = live(Ok(page), Ok(Done { seq: None })).0.structure("p");
        let sub = &shown.parts[0].sections[0];
        assert_eq!((shown.parts[0].title.as_str(), sub.title.as_str()), ("top", "sub"));
        let states: Vec<_> = sub.works.iter().map(|w| w.state).collect();
        assert_eq!(states, [WorkState::Waiting, WorkState::Active]);
        let states: Vec<_> = shown.parts[0].sections[1].works.iter().map(|w| w.state).collect();
        let (answer, run) = (WorkState::WaitsAnswer, WorkState::WaitsRun);
        assert_eq!(states, [WorkState::Stuck, answer, run, run]);
        let done = [("01.01", "a"), ("29.02", "b"), ("03.12", "c")];
        let done = done.map(|(date, name)| DoneWork {
            date: date.to_owned(),
            name: name.to_owned(),
            unit: format!("U-{name}"),
            outcome: "merged".to_owned(),
        });
        assert_eq!(shown.done, done);
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (failed, _) = live(Err(error.clone()), Err(error));
        assert_eq!(failed.structure("p"), Structure::default());
    }

    /// A stand-in link with the two pages of the information of the project "p".
    struct Cards;

    impl kapel_link::Link for Cards {
        fn page(&mut self, q: &Query) -> Result<Page, LinkError> {
            let row = |name: &str, project: &str| ConnectionRow {
                name: name.to_owned(),
                connected: true,
                projects: vec![project.to_owned()],
                open_sessions: 0,
                harness: String::new(),
                device: String::new(),
                login: String::new(),
                model: String::new(),
                effort: String::new(),
            };
            let used = |model: &str, tokens| ModelTokens {
                model: model.to_owned(),
                tokens,
            };
            match q {
                Query::ProjectInfo { project } if project == "p" => Ok(Page::ProjectInfo(ProjectInfo {
                    folders: vec![DeviceFolder {
                        device: "d".to_owned(),
                        folder: "f".to_owned(),
                    }],
                    repository: None,
                    center_models: Vec::new(),
                    tokens: vec![used("a", Some(3000)), used("b", Some(999)), used("c", None)],
                    limit: None,
                    hot_spots: vec![HotSpot {
                        path: "src/a.rs".to_owned(),
                        changes: 7,
                    }],
                })),
                Query::ProjectSettings { project } if project == "p" => Ok(Page::ProjectSettings(ProjectSettings {
                    archived: false,
                    networked: false,
                    system: Some("s".to_owned()),
                    types_not_checked: Vec::new(),
                    systems: Vec::new(),
                    connections: vec![row("own", "p"), row("other", "q")],
                })),
                _ => Err(LinkError::Transport {
                    reason: "down".to_owned(),
                }),
            }
        }

        fn act(&mut self, _: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn the_information_pages_give_the_card_of_the_project() {
        let source = Live::new(Box::new(Cards));
        assert_eq!(source.card_info("q"), None);
        let card = source.card_info("p");
        let shown = card.map(|card| {
            let folders: Vec<_> = card.folders.into_iter().map(|f| (f.device, f.dir, f.primary)).collect();
            assert_eq!(folders, [("d".to_owned(), "f".to_owned(), false)]);
            let tokens: Vec<_> = card.tokens.into_iter().map(|u| (u.percent, u.amount)).collect();
            let expected = [(75, "3k"), (24, "999"), (0, "")];
            assert_eq!(tokens, expected.map(|(p, a)| (p, a.to_owned())));
            let links: Vec<_> = card
                .links
                .into_iter()
                .map(|l| (l.id, l.state, l.model, l.limit_percent))
                .collect();
            assert_eq!(links, [("own".to_owned(), LinkState::Connected, String::new(), None)]);
            assert_eq!((card.sessions_total, card.jobs_total), (None, None));
            assert_eq!(card.hot_spots, [("src/a.rs".to_owned(), 7)]);
            (card.repository, card.system)
        });
        assert_eq!(shown, Some((String::new(), "s".to_owned())));
    }

    #[test]
    fn open_systems_are_offered_and_the_choice_is_sent() {
        let row = |name: &str, archived| SystemRow {
            name: name.to_owned(),
            archived,
            projects: Vec::new(),
            copied_from: None,
        };
        let page = Page::Systems(vec![row("a", false), row("old", true), row("b", false)]);
        let (mut source, sent) = live(Ok(page), Ok(Done { seq: None }));
        let open = ["a", "b"].map(|name| (name.to_owned(), String::new()));
        assert_eq!(source.systems_to_choose(), open);
        assert_eq!(source.set_project_system("p", "b"), Ok(()));
        let (project, system) = ("p".to_owned(), "b".to_owned());
        assert_eq!(*sent.borrow(), [Action::SwitchSystem { project, system }]);
    }

    #[test]
    fn a_failed_link_offers_no_system_and_refuses_the_choice() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Err(error.clone()), Err(error));
        assert!(source.systems_to_choose().is_empty());
        assert_eq!(source.set_project_system("p", "b"), Err(Refusal::Unavailable));
    }

    /// A stand-in link whose structure page shows the word only from its second answer on.
    struct Changing(u32);

    impl kapel_link::Link for Changing {
        fn page(&mut self, _: &Query) -> Result<Page, LinkError> {
            self.0 += 1;
            let title = if self.0 > 1 { "keep" } else { "old" };
            let work = kapel_link::Work {
                id: "w".to_owned(),
                title: title.to_owned(),
                status: "running".to_owned(),
                word: (self.0 > 1).then(|| "keep".to_owned()),
                wait: None,
            };
            let part = Part {
                name: "top".to_owned(),
                view: false,
                state: PartState::Idle,
                works: vec![work],
                parts: Vec::new(),
            };
            let finished = Vec::new();
            Ok(Page::ProjectStructure(kapel_link::Structure {
                parts: vec![part],
                finished,
            }))
        }

        fn act(&mut self, _: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn the_card_read_after_the_owner_word_asks_the_link_again_and_shows_the_word() {
        let link = crate::linkcache::LinkCache::new(Changing(0));
        let mut source = Live::new(Box::new(link));
        let shown = |source: &Live| source.structure("p").parts[0].works[0].clone();
        assert_eq!(shown(&source).title, "old");
        assert_eq!(source.set_owner_word("p", "w", "keep"), Ok(()));
        let work = shown(&source);
        assert_eq!((work.title.as_str(), work.note.as_deref()), ("keep", Some("keep")));
    }

    #[test]
    fn a_new_source_shows_the_owner_word_of_the_structure_page() {
        let source = Live::new(Box::new(Changing(1)));
        let note = source.structure("p").parts[0].works[0].note.clone();
        assert_eq!(note.as_deref(), Some("keep"));
    }
}
