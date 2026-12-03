//! The Information tab of the project card: folders, repository, connections and totals (R-127).

use crate::app::App;
use crate::data::card::{CardInfo, Folder, Link};
use crate::draw::rows::{Align, Row, Table, blank, c, cols, cs, head, info, kv, text};
use crate::draw::view::{View, bar};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// Width of a limit bar in cells.
const BAR: u16 = 24;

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
        let used = cs(bar(link.limit_percent, 100, BAR.into()), theme::dim());
        let percent = cs(format!("{}%", link.limit_percent), theme::bright());
        info(vec![c(&link.label), c(&link.model), used, percent]).t(&table)
    }));
    rows
}

/// The folders, the repository, the connections and the totals of a project.
fn info_rows(card: &CardInfo) -> Vec<Row> {
    let mut rows = folder_rows(&card.folders);
    rows.extend([blank(), head(t("card.head_repository"))]);
    rows.push(kv(&t("card.repository_address"), &card.repository));
    rows.extend(link_rows(&card.links));
    rows.extend([blank(), head(t("card.head_totals"))]);
    rows.push(kv(&t("card.project_system"), &card.system));
    rows.push(kv(&t("card.sessions_total"), card.sessions_total.to_string()));
    rows.push(kv(&t("card.jobs_total"), card.jobs_total.to_string()));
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

    #[test]
    fn info_names_folders_repository_and_connections() {
        let mut app = sample_app();
        app.project_page("shop-bot", 4);
        let view = app.win().map(|w| Info.view(&app, w)).unwrap_or_default();
        let lines: Vec<String> = view.rows.iter().map(row_text).collect();
        let primary = fill("card.primary_folder", &[("device", "desk-linux")]);
        for expected in [
            format!("{primary} /work/shop-bot"),
            "laptop-windows C:/work/shop-bot".to_owned(),
            format!("{} git@repo.example:team/shop-bot.git", t("card.repository_address")),
            format!("Claude Code · main opus {} 42%", bar(42, 100, BAR.into())),
            format!("Claude Code · spare opus {} 100%", bar(100, 100, BAR.into())),
            format!("{} Standard build", t("card.project_system")),
        ] {
            assert!(lines.contains(&expected), "{expected}: {lines:?}");
        }
    }
}
