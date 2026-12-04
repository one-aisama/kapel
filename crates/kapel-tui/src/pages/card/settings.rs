//! The Settings tab of the project card: the project system and the connections with their settings (R-127).

use crate::app::App;
use crate::data::card::{CardInfo, Limit, Link};
use crate::draw::rows::{Align, Row, Table, blank, c, cols, cs, head, item, kv, text};
use crate::draw::view::View;
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The system row, the row of the Norms page, then one selectable row per connection: model, effort and state.
fn settings_rows(card: &CardInfo) -> Vec<Row> {
    let table = Table::new(&[], &[(10, Align::Left), (8, Align::Left)], 15);
    let names = [
        t("card.col_connection"),
        t("card.col_link_model"),
        t("card.col_effort"),
        t("card.col_state"),
    ];
    let names = names.each_ref().map(String::as_str);
    let system = cs(&card.system, theme::bright());
    let mut rows = vec![item(vec![c(t("card.project_system")), system])];
    rows.push(item(vec![c(t("card.norms_row"))]));
    rows.extend([blank(), head(t("card.head_links")), cols(&table, &names)]);
    rows.extend(card.links.iter().map(|link| {
        let model = cs(&link.model, theme::bright());
        let effort = cs(&link.effort, theme::bright());
        item(vec![c(&link.label), model, effort, c(link.state.label())]).t(&table)
    }));
    rows.extend([blank(), text(t("card.links_added_in_connect"))]);
    rows
}

/// The read-only block of limits: each setting with its value, then one line per change of it.
fn limit_rows(limits: &[Limit]) -> Vec<Row> {
    if limits.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![blank(), head(t("card.head_limits"))];
    for limit in limits {
        rows.push(kv(&limit.name, limit.value.to_string()));
        rows.extend(limit.history.iter().map(|change| {
            let (was, became) = (change.was.to_string(), change.became.to_string());
            let values = [
                ("was", was.as_str()),
                ("became", became.as_str()),
                ("who", change.who.as_str()),
                ("why", change.why.as_str()),
            ];
            text(fill("card.limit_change", &values))
        }));
    }
    rows
}

/// The connection of the selected row; the system and the norms come before the connections.
fn selected_link(app: &App, project: &str, sel: usize) -> Option<Link> {
    let links = app.source.card_info(project)?.links;
    links.into_iter().nth(sel.checked_sub(2)?)
}

/// Moves the model of the selected connection for 'm', its effort for 'e', and says the new value.
fn cycle(app: &mut App, project: &str, sel: usize, key: char) {
    let Some(link) = selected_link(app, project, sel) else {
        app.say(t("card.pick_link"));
        return;
    };
    let done = if key == 'm' {
        app.source.cycle_link_model(project, &link.id)
    } else {
        app.source.cycle_link_effort(project, &link.id)
    };
    match (done, selected_link(app, project, sel)) {
        (Ok(()), Some(new)) if key == 'm' => {
            app.say(fill("card.model_changed", &[("model", &new.model)]));
        }
        (Ok(()), Some(new)) => app.say(fill("card.effort_changed", &[("effort", &new.effort)])),
        _ => app.say(t("card.link_refused")),
    }
}

/// The tab.
pub struct Settings;

impl PageImpl for Settings {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        let card = app.source.card_info(name);
        let none = || vec![text(t("card.no_info"))];
        let mut rows = card.map_or_else(none, |card| settings_rows(&card));
        rows.extend(limit_rows(&app.source.limits(name)));
        View {
            rows,
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        match &win.page {
            Page::Project(name) if win.sel == 0 => app.open(Page::SystemPicker(name.clone())),
            Page::Project(name) if win.sel == 1 => app.open(Page::Norms(name.clone())),
            _ => {}
        }
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        match &win.page {
            Page::Project(name) if matches!(key, 'm' | 'e') => cycle(app, name, win.sel, key),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::row_text;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn there_are_no_branch_or_release_settings() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        let view = app.win().map(|w| Settings.view(&app, w)).unwrap_or_default();
        let items = view.rows.iter().filter(|r| r.kind == crate::draw::rows::Kind::Item);
        let labels: Vec<_> = items.map(|r| r.cells[0].text.clone()).collect();
        let system = t("card.project_system");
        let links = [
            "Claude Code · account 3",
            "Claude Code · account 1",
            "Claude Code · account 2",
        ];
        assert_eq!(labels[..2], [system, t("card.norms_row")]);
        assert_eq!(labels[2..], links);
        let lines: Vec<_> = view.rows.iter().map(row_text).collect();
        assert_eq!(lines.len(), 6 + links.len() + 1 + 5, "{lines:?}");
    }

    fn lines_of(project: &str) -> Vec<String> {
        let mut app = sample_app();
        app.project_page(project, 5);
        let view = app.win().map(|w| Settings.view(&app, w)).unwrap_or_default();
        view.rows.iter().map(row_text).collect()
    }

    #[test]
    fn the_limits_with_their_changes_follow_the_connections() {
        let values = [
            ("was", "4"),
            ("became", "6"),
            ("who", "owner"),
            ("why", "more units finish at once"),
        ];
        let expected = [
            t("card.links_added_in_connect"),
            String::new(),
            t("card.head_limits"),
            "merge_window 6".to_owned(),
            fill("card.limit_change", &values),
            "rules_core_limit 200".to_owned(),
        ];
        let lines = lines_of("shop-bot");
        assert!(lines.ends_with(&expected), "{lines:?}");
    }

    #[test]
    fn without_limits_there_is_no_block() {
        let lines = lines_of("crm-sync");
        assert_eq!(lines.last(), Some(&t("card.links_added_in_connect")), "{lines:?}");
        assert!(!lines.contains(&t("card.head_limits")), "{lines:?}");
    }

    #[test]
    fn m_changes_the_model_of_the_third_connection() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(&mut app, &[KeyCode::End, KeyCode::Char('m')]);
        let card = app.source.card_info("shop-bot");
        let models = card.map(|i| i.links.into_iter().map(|l| l.model).collect::<Vec<_>>());
        let expected = ["opus", "opus", "sonnet"].map(str::to_owned);
        assert_eq!(models, Some(expected.to_vec()));
    }

    #[test]
    fn the_norms_row_opens_the_norms_page_of_the_project() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let page = app.win().map(|w| w.page.clone());
        assert_eq!(page, Some(Page::Norms("shop-bot".to_owned())));
    }
}
