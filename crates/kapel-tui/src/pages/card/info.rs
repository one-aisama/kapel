//! The Information tab of the project card: folders, repository, connections, use and totals (R-127).

use crate::app::App;
use crate::data::card::{CardInfo, Folder, Link, TokenUse};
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
        View {
            rows: card.map_or_else(none, |card| info_rows(&card)),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            assert!(lines.ends_with(&expected), "{lines:?}");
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
}
