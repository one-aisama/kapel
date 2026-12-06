//! The Settings tab of the project card: the project system and the connections with their settings (R-127).

use crate::app::{App, Edit, EditKind};
use crate::data::Refusal;
use crate::data::card::{CardInfo, Limit, Link};
use crate::draw::rows::{Align, Row, Table, blank, c, cols, cs, head, item, text};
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

/// The block of limits: each setting as a selectable row with its value, then one line per change of it.
fn limit_rows(limits: &[Limit]) -> Vec<Row> {
    if limits.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![blank(), head(t("card.head_limits"))];
    for limit in limits {
        rows.push(item(vec![c(&limit.name), cs(limit.value.to_string(), theme::bright())]));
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

/// The last rows of the tab: a line per language whose types are not checked, then whether the project is networked.
fn networked_rows(card: &CardInfo) -> Vec<Row> {
    let value = t(if card.networked {
        "card.networked_yes"
    } else {
        "card.networked_no"
    });
    let lines = card.types_not_checked.iter();
    let mut rows = vec![blank()];
    rows.extend(lines.map(|language| text(fill("card.types_not_checked", &[("language", language)]))));
    rows.push(item(vec![c(t("card.networked_row")), cs(value, theme::bright())]));
    rows
}

/// Turns the networked record of the project over and says the new value.
fn toggle_networked(app: &mut App, project: &str) {
    let Some(card) = app.source.card_info(project) else {
        return;
    };
    match app.source.set_networked(project, !card.networked) {
        Ok(()) => {
            let value = t(if card.networked {
                "card.networked_no"
            } else {
                "card.networked_yes"
            });
            app.say(fill("card.networked_set", &[("value", &value)]));
        }
        Err(_) => app.say(t("card.networked_refused")),
    }
}

/// The connection of the selected row; the system and the norms come before the connections.
fn selected_link(app: &App, project: &str, sel: usize) -> Option<Link> {
    let links = app.source.card_info(project)?.links;
    links.into_iter().nth(sel.checked_sub(2)?)
}

/// The limit of the selected row; the system, the norms and the connections come before the limits.
fn selected_limit(app: &App, project: &str, sel: usize) -> Option<Limit> {
    let links = app.source.card_info(project)?.links.len();
    app.source.limits(project).into_iter().nth(sel.checked_sub(2 + links)?)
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
        let mut rows = card.as_ref().map_or_else(none, settings_rows);
        rows.extend(limit_rows(&app.source.limits(name)));
        rows.extend(card.iter().flat_map(networked_rows));
        View {
            rows,
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        match &win.page {
            Page::Project(name) if win.sel == 0 => app.open(Page::SystemPicker(name.clone())),
            Page::Project(name) if win.sel == 1 => app.open(Page::Norms(name.clone())),
            Page::Project(name) => {
                let (links, limits) = (
                    app.source.card_info(name).map(|c| c.links.len()),
                    app.source.limits(name).len(),
                );
                if links.is_some_and(|links| win.sel == 2 + links + limits) {
                    toggle_networked(app, name);
                } else if selected_limit(app, name, win.sel).is_some() {
                    app.edit = Some(Edit {
                        kind: EditKind::Limit,
                        label: "card.limit_entry".to_owned(),
                        text: String::new(),
                    });
                }
            }
            _ => {}
        }
    }

    fn commit_edit(&self, app: &mut App, win: &Win, kind: EditKind, text: &str) {
        let (Page::Project(project), EditKind::Limit) = (&win.page, kind) else {
            return;
        };
        let Some(limit) = selected_limit(app, project, win.sel) else {
            return;
        };
        let Ok(value) = text.trim().parse::<u64>() else {
            app.say(t("card.limit_not_number"));
            return;
        };
        match app.source.set_limit(project, &limit.name, value, "owner") {
            Ok(()) => app.say(fill("card.limit_set", &[("name", &limit.name), ("value", text.trim())])),
            Err(Refusal::Said(reason)) => app.say(format!("{}: {reason}", t("card.limit_refused"))),
            Err(_) => app.say(t("card.limit_refused")),
        }
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        match &win.page {
            Page::Project(name) if matches!(key, 'm' | 'e') => cycle(app, name, win.sel, key),
            Page::Project(name) if key == 'c' && selected_link(app, name, win.sel).is_some() => {
                app.open(Page::LinkPick(name.clone()));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::LimitChange;
    use crate::draw::rows::row_text;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn the_tab_shows_types_not_checked_for_a_declared_rust_language() {
        let card = sample_app().source.card_info("shop-bot").map(|card| CardInfo {
            types_not_checked: vec!["rust".to_owned()],
            ..card
        });
        let rows = card.iter().flat_map(networked_rows);
        let line = fill("card.types_not_checked", &[("language", "rust")]);
        assert!(rows.map(|row| row_text(&row)).any(|text| text == line));
    }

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
        assert_eq!(labels[2..5], links);
        let lines: Vec<_> = view.rows.iter().map(row_text).collect();
        assert_eq!(lines.len(), 6 + links.len() + 1 + 5 + 2, "{lines:?}");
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
        assert!(lines[..lines.len() - 2].ends_with(&expected), "{lines:?}");
    }

    #[test]
    fn without_limits_there_is_no_block() {
        let lines = lines_of("crm-sync");
        assert_eq!(lines[lines.len() - 3], t("card.links_added_in_connect"), "{lines:?}");
        assert!(!lines.contains(&t("card.head_limits")), "{lines:?}");
    }

    #[test]
    fn m_changes_the_model_of_the_third_connection() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(
            &mut app,
            &[
                KeyCode::Down,
                KeyCode::Down,
                KeyCode::Down,
                KeyCode::Down,
                KeyCode::Char('m'),
            ],
        );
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

    fn limit_of(app: &App, name: &str) -> Option<Limit> {
        app.source.limits("shop-bot").into_iter().find(|l| l.name == name)
    }

    #[test]
    fn enter_on_a_limit_row_sets_the_whole_number_and_shows_it_in_the_history() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(&mut app, &[KeyCode::End, KeyCode::Up, KeyCode::Up, KeyCode::Enter]);
        assert_eq!(app.edit.as_ref().map(|e| e.text.clone()), Some(String::new()));
        press(&mut app, &[KeyCode::Char('9'), KeyCode::Enter]);
        let limit = limit_of(&app, "merge_window");
        assert_eq!(limit.as_ref().map(|l| l.value), Some(9));
        let history = limit.map(|l| l.history).unwrap_or_default();
        let change = LimitChange {
            was: 6,
            became: 9,
            who: "owner".to_owned(),
            why: "owner".to_owned(),
        };
        assert_eq!(history.len(), 2);
        assert_eq!(history.last(), Some(&change));
        let values = [("was", "6"), ("became", "9"), ("who", "owner"), ("why", "owner")];
        let view = app.win().map(|w| Settings.view(&app, w)).unwrap_or_default();
        let lines: Vec<_> = view.rows.iter().map(row_text).collect();
        assert!(lines.contains(&fill("card.limit_change", &values)), "{lines:?}");
    }

    #[test]
    fn a_refused_limit_shows_the_reason_of_the_core_after_the_fixed_text() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(
            &mut app,
            &[
                KeyCode::End,
                KeyCode::Up,
                KeyCode::Up,
                KeyCode::Enter,
                KeyCode::Char('0'),
                KeyCode::Enter,
            ],
        );
        let shown = format!("{}: a limit cannot be zero", t("card.limit_refused"));
        assert_eq!(app.toast, Some(shown));
    }

    #[test]
    fn a_text_that_is_not_a_number_sends_nothing() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(
            &mut app,
            &[
                KeyCode::End,
                KeyCode::Up,
                KeyCode::Up,
                KeyCode::Enter,
                KeyCode::Char('x'),
                KeyCode::Enter,
            ],
        );
        let before = sample_app().source.limits("shop-bot");
        assert_eq!(app.source.limits("shop-bot"), before);
    }

    fn networked_line(app: &App) -> Option<String> {
        let view = app.win().map(|w| Settings.view(app, w))?;
        view.rows.last().map(row_text)
    }

    #[test]
    fn enter_on_the_networked_row_toggles_it_and_the_other_rows_keep_their_indices() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        let no = format!("{} {}", t("card.networked_row"), t("card.networked_no"));
        assert_eq!(networked_line(&app), Some(no));
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert!(app.source.card_info("shop-bot").is_some_and(|i| i.networked));
        let yes = format!("{} {}", t("card.networked_row"), t("card.networked_yes"));
        assert_eq!(networked_line(&app), Some(yes));
        press(&mut app, &[KeyCode::Enter]);
        assert!(app.source.card_info("shop-bot").is_some_and(|i| !i.networked));
        press(&mut app, &[KeyCode::Home, KeyCode::Down, KeyCode::Enter]);
        assert_eq!(
            app.win().map(|w| w.page.clone()),
            Some(Page::Norms("shop-bot".to_owned()))
        );
    }
}
