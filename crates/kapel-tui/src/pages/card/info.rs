//! The Information tab of the project card: folders, repository, connections, use, totals and environment (R-127).

use crate::app::App;
use crate::data::card::{CardInfo, Coverage, Environment, Folder, Link, Metric, TokenUse, VersionState, Versions};
use crate::draw::rows::{Align, Row, Table, blank, c, cols, cs, head, info, kv, text};
use crate::draw::view::{View, bar};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// Width of a limit bar in cells.
const BAR: u16 = 24;

/// Shown in place of a figure the source does not know.
const ABSENT: &str = "—";

/// A total as text, a dash for an absent one.
fn total(figure: Option<u32>) -> String {
    figure.map_or_else(|| ABSENT.to_owned(), |n| n.to_string())
}

/// One line per device with the folder of the project on it, the primary one marked.
fn folder_rows(folders: &[Folder]) -> Vec<Row> {
    let mut rows = vec![head(t("card.head_folders"))];
    rows.extend(folders.iter().map(|folder| {
        let device = if folder.primary {
            fill("card.primary_folder", &[("device", &folder.device)])
        } else {
            folder.device.clone()
        };
        kv(&device, &folder.dir)
    }));
    rows
}

/// One line per connection: the model of the central sessions and the bar of the used limit.
fn link_rows(links: &[Link]) -> Vec<Row> {
    let table = Table::new(&[], &[(24, Align::Left), (BAR, Align::Left)], 8);
    let names = [
        t("card.col_connection"),
        t("card.col_model"),
        t("card.col_limit"),
        t("card.col_used"),
    ];
    let names = names.each_ref().map(String::as_str);
    let mut rows = vec![blank(), head(t("card.head_links")), cols(&table, &names)];
    rows.extend(links.iter().map(|link| {
        let filled = link.limit_percent.map(|p| bar(p, 100, BAR.into()));
        let used = cs(filled.unwrap_or_default(), theme::dim());
        let figure = link.limit_percent.map(|p| format!("{p}%"));
        let percent = cs(figure.unwrap_or_else(|| ABSENT.to_owned()), theme::bright());
        info(vec![c(&link.label), c(&link.model), used, percent]).t(&table)
    }));
    rows
}

/// One line per model with the amount of tokens it used.
fn token_rows(tokens: &[TokenUse]) -> Vec<Row> {
    let mut rows = vec![blank(), head(t("card.head_tokens"))];
    rows.extend(tokens.iter().map(|used| kv(&used.model, &used.amount)));
    rows
}

/// The folders, the repository, the connections, the token use and the totals of a project.
fn info_rows(card: &CardInfo) -> Vec<Row> {
    let mut rows = folder_rows(&card.folders);
    rows.extend([blank(), head(t("card.head_repository"))]);
    rows.push(kv(&t("card.repository_address"), &card.repository));
    rows.extend(link_rows(&card.links));
    rows.extend(token_rows(&card.tokens));
    rows.extend([blank(), head(t("card.head_totals"))]);
    rows.push(kv(&t("card.project_system"), &card.system));
    rows.push(kv(&t("card.sessions_total"), total(card.sessions_total)));
    rows.push(kv(&t("card.jobs_total"), total(card.jobs_total)));
    rows.extend(hot_spot_rows(&card.hot_spots));
    rows
}

/// One line per hot spot with its number of changes; no block without hot spots (R-111).
fn hot_spot_rows(spots: &[(String, u32)]) -> Vec<Row> {
    if spots.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![blank(), head(t("card.head_hot_spots"))];
    rows.extend(spots.iter().map(|(path, changes)| {
        let count = fill("card.hot_spot_changes", &[("count", &changes.to_string())]);
        info(vec![c(path), cs(count, theme::dim())])
    }));
    rows
}

/// The package version of the environment, then one line per connected document and per rule.
fn environment_rows(env: &Environment) -> Vec<Row> {
    let mut rows = vec![blank(), head(t("card.head_environment"))];
    let unreadable = env
        .package_unreadable
        .as_deref()
        .map(|reason| fill("card.package_unreadable", &[("reason", reason)]));
    let version = match (&env.package_version, unreadable) {
        (Some(version), _) => version.clone(),
        (None, Some(text)) => text,
        (None, None) => ABSENT.to_owned(),
    };
    rows.push(kv(&t("card.package_version"), &version));
    rows.extend([blank(), head(t("card.head_documents"))]);
    rows.extend(env.documents.iter().map(|doc| kv(&doc.name, &doc.path)));
    rows.extend([blank(), head(t("card.head_rules"))]);
    rows.extend(env.rules.iter().map(|rule| info(vec![c(rule)])));
    rows
}

/// The current stable line, then one line per version newest first with its state at the right edge,
/// followed by its list of changes, kept files, their folder and build record (R-151, R-152).
fn version_rows(versions: &Versions) -> Vec<Row> {
    let mut rows = vec![blank(), head(t("card.head_versions"))];
    let stable = versions.current_stable.as_deref().unwrap_or(ABSENT);
    rows.push(kv(&t("card.current_stable"), stable));
    if versions.release_files_off {
        rows.insert(2, text(t("card.release_files_off")));
    }
    if versions.rows.is_empty() {
        rows.push(text(t("card.no_versions")));
    }
    rows.extend(versions.rows.iter().flat_map(|line| {
        let commit: String = line.commit.iter().flat_map(|full| full.chars().take(7)).collect();
        let mut name = format!("{} {commit}", line.version);
        if let Some(source) = &line.restored_of {
            name = format!("{name} {}", fill("card.version_restored", &[("version", source)]));
        }
        let style = if line.state == VersionState::Waits {
            theme::bright()
        } else {
            theme::dim()
        };
        let mut under = vec![info(vec![c(name.trim_end()), cs(line.state.label(), style)])];
        under.extend(line.changes.iter().map(text));
        under.extend(line.kept.iter().map(|(path, hash)| {
            let short: String = hash.chars().take(12).collect();
            info(vec![c(path), cs(short, theme::dim())])
        }));
        let folder = line.folder.as_deref();
        under.extend(folder.map(|dir| text(fill("card.kept_folder", &[("folder", dir)]))));
        let build = line.build.as_deref();
        under.extend(build.map(|record| text(fill("card.kept_build", &[("record", record)]))));
        under
    }));
    rows
}

/// The requirements no test names with their share, then the topics with a gap (R-148, R-149).
fn coverage_rows(coverage: &Coverage) -> Vec<Row> {
    let mut rows = vec![blank(), head(t("card.head_coverage"))];
    if coverage.traced {
        let counts = [
            ("untested", coverage.untested.len().to_string()),
            ("total", coverage.total.to_string()),
        ];
        let counts = counts.each_ref().map(|(key, value)| (*key, value.as_str()));
        let share = format!("{}%", coverage.share_percent);
        let line = fill("card.untested_share", &counts);
        rows.push(info(vec![c(line), cs(share, theme::bright())]));
        rows.extend(coverage.untested.iter().map(|number| {
            let state = cs(t("card.no_test"), theme::dim());
            info(vec![c(format!("R-{number:03}")), state])
        }));
    } else {
        rows.push(text(t("card.not_traced")));
    }
    rows.extend(coverage.gaps.iter().map(|(topic, note)| {
        let name = format!("{topic} {note}");
        info(vec![c(name.trim_end()), cs(t("card.gap"), theme::bright())])
    }));
    rows
}

/// The head, then per metric its name and one line per entry with the value at the right edge.
fn metric_rows(metrics: &[Metric]) -> Vec<Row> {
    let mut rows = vec![blank(), head(t("card.head_metrics"))];
    if metrics.is_empty() {
        rows.push(text(t("card.no_metrics")));
    }
    for metric in metrics {
        rows.push(text(&metric.name));
        rows.extend(
            metric
                .entries
                .iter()
                .map(|(key, value)| info(vec![c(key), cs(value.label(), theme::bright())])),
        );
    }
    rows
}

/// The tab.
pub struct Info;

impl PageImpl for Info {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        let card = app.source.card_info(name);
        let none = || vec![text(t("card.no_info"))];
        let mut rows = card.map_or_else(none, |card| info_rows(&card));
        let env = app.source.environment(name);
        rows.extend(env.iter().flat_map(environment_rows));
        if let Some(versions) = app.source.versions(name) {
            rows.extend(version_rows(&versions));
        }
        if let Some(coverage) = app.source.coverage(name) {
            rows.extend(coverage_rows(&coverage));
        }
        if let Some(metrics) = app.source.metrics(name) {
            rows.extend(metric_rows(&metrics));
        }
        View {
            rows,
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::{MetricValue, VersionLine};
    use crate::draw::rows::row_text;
    use crate::shot::sample_app;

    fn lines_of(app: &App) -> Vec<String> {
        let view = app.win().map(|w| Info.view(app, w)).unwrap_or_default();
        view.rows.iter().map(row_text).collect()
    }

    #[test]
    fn the_totals_follow_the_sample_source() {
        let mut app = sample_app();
        app.project_page("shop-bot", 4);
        for system in ["Standard build", "Light build"] {
            assert_eq!(app.source.set_project_system("shop-bot", system), Ok(()));
            let card = app.source.card_info("shop-bot");
            let totals = card.map(|i| (i.sessions_total, i.jobs_total));
            assert_eq!(totals, Some((Some(12), Some(40))));
            let expected = [
                t("card.head_totals"),
                format!("{} {system}", t("card.project_system")),
                format!("{} 12", t("card.sessions_total")),
                format!("{} 40", t("card.jobs_total")),
            ];
            let lines = lines_of(&app);
            assert!(lines.windows(4).any(|four| four == expected), "{lines:?}");
            let used = [t("card.head_tokens"), "opus 1300k".to_owned()];
            assert!(lines.windows(2).any(|pair| pair == used), "{lines:?}");
        }
    }

    #[test]
    fn an_absent_figure_is_a_dash_without_a_bar() {
        let card = sample_app().source.card_info("shop-bot").map(|mut card| {
            card.links.truncate(1);
            card.links[0].limit_percent = None;
            (card.sessions_total, card.jobs_total) = (None, None);
            card
        });
        let rows = card.map(|card| info_rows(&card)).unwrap_or_default();
        let lines: Vec<_> = rows.iter().map(row_text).collect();
        for expected in [
            "Claude Code · account 3 opus  —".to_owned(),
            format!("{} —", t("card.sessions_total")),
            format!("{} —", t("card.jobs_total")),
        ] {
            assert!(lines.contains(&expected), "{expected}: {lines:?}");
        }
    }

    #[test]
    fn hot_spots_are_listed_with_counts_and_absent_without_any() {
        let rows = hot_spot_rows(&[("src/a.rs".to_owned(), 7)]);
        let lines: Vec<_> = rows.iter().map(row_text).collect();
        let count = fill("card.hot_spot_changes", &[("count", "7")]);
        let expected = [String::new(), t("card.head_hot_spots"), format!("src/a.rs {count}")];
        assert_eq!(lines, expected);
        assert!(hot_spot_rows(&[]).is_empty());
    }

    #[test]
    fn the_hot_spots_of_a_card_reach_its_rows() {
        let card = sample_app().source.card_info("shop-bot").map(|mut card| {
            card.hot_spots = vec![("src/a.rs".to_owned(), 7)];
            info_rows(&card).iter().map(row_text).collect::<Vec<_>>()
        });
        let line = format!("src/a.rs {}", fill("card.hot_spot_changes", &[("count", "7")]));
        assert_eq!(card.and_then(|mut lines| lines.pop()), Some(line));
    }

    #[test]
    fn the_environment_follows_the_totals() {
        let mut app = sample_app();
        app.project_page("shop-bot", 4);
        let expected = [
            format!("{} 40", t("card.jobs_total")),
            String::new(),
            t("card.head_environment"),
            format!("{} 3", t("card.package_version")),
            String::new(),
            t("card.head_documents"),
            "Requirements docs/requirements.md".to_owned(),
            "Code map docs/code-map.md".to_owned(),
            String::new(),
            t("card.head_rules"),
            "English only".to_owned(),
            "Tests before merge".to_owned(),
        ];
        let lines = lines_of(&app);
        assert!(lines.windows(expected.len()).any(|w| w == expected), "{lines:?}");
    }

    #[test]
    fn without_an_environment_there_is_no_block() {
        let mut app = sample_app();
        app.project_page("crm-sync", 4);
        let lines = lines_of(&app);
        let last = lines.last().cloned().unwrap_or_default();
        assert!(last.starts_with(&t("card.jobs_total")), "{lines:?}");
        assert!(!lines.contains(&t("card.head_environment")), "{lines:?}");
    }

    #[test]
    fn an_absent_package_version_is_a_dash() {
        let rows = environment_rows(&Environment::default());
        let lines: Vec<_> = rows.iter().map(row_text).collect();
        let expected = format!("{} —", t("card.package_version"));
        assert!(lines.contains(&expected), "{lines:?}");
    }

    #[test]
    fn an_unreadable_package_shows_the_reason() {
        let env = Environment {
            package_unreadable: Some("broken".to_owned()),
            ..Environment::default()
        };
        let lines: Vec<_> = environment_rows(&env).iter().map(row_text).collect();
        let reason = fill("card.package_unreadable", &[("reason", "broken")]);
        let expected = format!("{} {reason}", t("card.package_version"));
        assert!(lines.contains(&expected), "{lines:?}");
        assert!(reason.contains("broken"), "{reason}");
    }

    #[test]
    fn the_sample_versions_follow_the_environment_newest_first() {
        let mut app = sample_app();
        app.project_page("shop-bot", 4);
        let expected = [
            t("card.head_versions"),
            format!("{} 1.2", t("card.current_stable")),
            format!("1.4 c41d9a2 {}", t("card.version_fast")),
            "Added".to_owned(),
            "- Order search".to_owned(),
            "dist/shop-bot.tar.gz 9f86d081884c".to_owned(),
            fill("card.kept_folder", &[("folder", "releases/shop-bot/1.4")]),
            fill("card.kept_build", &[("record", "c41d9a2 3 cargo build --release")]),
            format!("1.3 7be2d41 {}", t("card.version_waits")),
            format!("1.2 a1f3c09 {}", t("card.version_released")),
        ];
        let lines = lines_of(&app);
        assert!(lines.windows(expected.len()).any(|w| w == expected), "{lines:?}");
        app.project_page("crm-sync", 4);
        assert!(!lines_of(&app).contains(&t("card.head_versions")));
    }

    #[test]
    fn a_stub_version_shows_each_state_a_source_and_a_short_commit() {
        let line = |version: &str, state, restored_of: Option<&str>| VersionLine {
            version: version.to_owned(),
            state,
            commit: Some("0123456789".to_owned()),
            restored_of: restored_of.map(str::to_owned),
            kept: Vec::new(),
            build: None,
            changes: Vec::new(),
            folder: None,
        };
        let rows = vec![
            line("3", VersionState::Waits, None),
            line("2", VersionState::Released, Some("1")),
            line("1", VersionState::Fast, None),
            line("0", VersionState::Declined, None),
        ];
        let rows = version_rows(&Versions {
            current_stable: None,
            rows,
            release_files_off: false,
        });
        let lines: Vec<_> = rows.iter().map(row_text).collect();
        let restored = fill("card.version_restored", &[("version", "1")]);
        for expected in [
            format!("{} —", t("card.current_stable")),
            format!("3 0123456 {}", VersionState::Waits.label()),
            format!("2 0123456 {restored} {}", VersionState::Released.label()),
            format!("1 0123456 {}", VersionState::Fast.label()),
            format!("0 0123456 {}", VersionState::Declined.label()),
        ] {
            assert!(lines.contains(&expected), "{expected}: {lines:?}");
        }
        let none = version_rows(&Versions::default());
        assert!(none.iter().map(row_text).any(|l| l == t("card.no_versions")));
    }

    #[test]
    fn kept_files_and_the_build_record_follow_their_version() {
        let kept = [("dist/app", "0123456789abcdef"), ("dist/app.sig", "fedcba9876543210")];
        let line = VersionLine {
            version: "2".to_owned(),
            state: VersionState::Fast,
            commit: None,
            restored_of: None,
            kept: kept.map(|(p, h)| (p.to_owned(), h.to_owned())).to_vec(),
            build: Some("abc1234 · 3".to_owned()),
            changes: Vec::new(),
            folder: None,
        };
        let rows = version_rows(&Versions {
            rows: vec![line],
            ..Versions::default()
        });
        let lines: Vec<_> = rows.iter().map(row_text).collect();
        let expected = [
            format!("2 {}", VersionState::Fast.label()),
            "dist/app 0123456789ab".to_owned(),
            "dist/app.sig fedcba987654".to_owned(),
            fill("card.kept_build", &[("record", "abc1234 · 3")]),
        ];
        assert!(lines.ends_with(&expected), "{lines:?}");
        assert!(!lines.contains(&t("card.release_files_off")), "{lines:?}");
    }

    #[test]
    fn release_files_off_is_said_right_below_the_head() {
        let rows = version_rows(&Versions {
            release_files_off: true,
            ..Versions::default()
        });
        let lines: Vec<_> = rows.iter().map(row_text).collect();
        let expected = [
            String::new(),
            t("card.head_versions"),
            t("card.release_files_off"),
            format!("{} —", t("card.current_stable")),
            t("card.no_versions"),
        ];
        assert_eq!(lines, expected);
    }

    #[test]
    fn the_sample_metrics_follow_the_versions_with_values_at_the_right() {
        let mut app = sample_app();
        app.project_page("shop-bot", 4);
        let expected = [
            t("card.head_metrics"),
            "Rework".to_owned(),
            "1.4 0.4".to_owned(),
            format!("1.3 {}", t("card.metric_no_data")),
            "Passed first time".to_owned(),
            "1.4 7/9".to_owned(),
        ];
        assert!(lines_of(&app).ends_with(&expected), "{:?}", lines_of(&app));
        let metrics = app.source.metrics("shop-bot").unwrap_or_default();
        let shown = crate::pages::processes::tests::drawn(&metric_rows(&metrics));
        assert!(shown[0].ends_with("0.4"), "{shown:?}");
        assert!(shown[1].ends_with(&t("card.metric_no_data")), "{shown:?}");
        app.project_page("crm-sync", 4);
        assert!(!lines_of(&app).contains(&t("card.head_metrics")));
    }

    #[test]
    fn a_stub_metric_shows_each_figure_kind_and_the_empty_case() {
        let entry = |key: &str, value| (key.to_owned(), value);
        let metric = Metric {
            name: "Stub".to_owned(),
            definition: String::new(),
            entries: vec![
                entry("a", MetricValue::Number("1.5".to_owned())),
                entry("b", MetricValue::Share { part: 1, whole: 2 }),
                entry("c", MetricValue::NotChecked),
                entry("d", MetricValue::NoData),
            ],
        };
        let rows = metric_rows(&[metric]);
        let shown = crate::pages::processes::tests::drawn(&rows);
        let ends = [
            "1.5".to_owned(),
            "1/2".to_owned(),
            t("card.metric_not_checked"),
            t("card.metric_no_data"),
        ];
        assert_eq!(shown.len(), ends.len(), "{shown:?}");
        for (line, end) in shown.iter().zip(&ends) {
            assert!(line.ends_with(end.as_str()), "{end}: {shown:?}");
        }
        let none: Vec<_> = metric_rows(&[]).iter().map(row_text).collect();
        assert!(none.contains(&t("card.no_metrics")), "{none:?}");
    }

    #[test]
    fn info_names_folders_repository_and_connections() {
        let mut app = sample_app();
        app.project_page("shop-bot", 4);
        let lines = lines_of(&app);
        let primary = fill("card.primary_folder", &[("device", "desk-linux")]);
        for expected in [
            format!("{primary} /work/shop-bot"),
            "laptop-windows C:/work/shop-bot".to_owned(),
            format!("{} git@repo.example:team/shop-bot.git", t("card.repository_address")),
            format!("Claude Code · account 3 opus {} 42%", bar(42, 100, BAR.into())),
            format!("Claude Code · account 1 opus {} 100%", bar(100, 100, BAR.into())),
            format!("{} Standard build", t("card.project_system")),
        ] {
            assert!(lines.contains(&expected), "{expected}: {lines:?}");
        }
    }

    #[test]
    fn coverage_lists_the_untested_and_the_gaps_and_none_adds_nothing() {
        let mut coverage = Coverage {
            gaps: vec![("Security".to_owned(), "nothing known".to_owned())],
            untested: vec![7],
            total: 3,
            share_percent: 33,
            traced: true,
        };
        let lines: Vec<_> = coverage_rows(&coverage).iter().map(row_text).collect();
        let share = fill("card.untested_share", &[("untested", "1"), ("total", "3")]);
        let gap = format!("Security nothing known {}", t("card.gap"));
        let expected = [
            String::new(),
            t("card.head_coverage"),
            format!("{share} 33%"),
            format!("R-007 {}", t("card.no_test")),
            gap.clone(),
        ];
        assert_eq!(lines, expected);
        coverage.traced = false;
        let lines: Vec<_> = coverage_rows(&coverage).iter().map(row_text).collect();
        assert_eq!(lines[2..], [t("card.not_traced"), gap]);
        let mut app = sample_app();
        app.project_page("crm-sync", 4);
        assert!(app.source.coverage("crm-sync").is_none());
        assert!(!lines_of(&app).contains(&t("card.head_coverage")));
    }
}
