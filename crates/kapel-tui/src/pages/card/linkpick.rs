//! The connection picker of a project: all connections with a mark on the project's own, toggle and primary (R-140).

use crate::app::App;
use crate::draw::rows::{Row, c, cs, item};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The ids of the project's own connections, the primary first.
fn own(app: &App, project: &str) -> Vec<String> {
    let links = app.source.card_info(project).map(|card| card.links);
    links.unwrap_or_default().into_iter().map(|link| link.id).collect()
}

/// One selectable row per connection: its name and the mark of the own and the primary ones.
fn pick_rows(all: &[String], own: &[String]) -> Vec<Row> {
    let mark = |name: &String| match own.iter().position(|o| o == name) {
        Some(0) => cs(t("card.link_primary"), theme::bright()),
        Some(_) => cs(t("card.link_own"), theme::bright()),
        None => c(""),
    };
    all.iter().map(|name| item(vec![c(name), mark(name)])).collect()
}

/// Sends the new list; the first of it is the primary one.
fn send(app: &mut App, project: &str, links: &[String]) {
    let Some(primary) = links.first() else {
        app.say(t("card.links_refused"));
        return;
    };
    match app.source.set_project_links(project, links, primary) {
        Ok(()) => app.say(fill("card.links_set", &[("count", &links.len().to_string())])),
        Err(_) => app.say(t("card.links_refused")),
    }
}

/// The page.
pub struct LinkPick;

impl PageImpl for LinkPick {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("card.links_crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let Page::LinkPick(project) = &win.page else {
            return View::default();
        };
        let pairs = [
            ("↑↓", &*t("card.hint_select")),
            ("Enter", &*t("card.hint_toggle")),
            ("p", &*t("card.hint_primary")),
            ("Esc", &*t("card.hint_back")),
        ];
        View {
            rows: pick_rows(&app.source.connections_to_choose(), &own(app, project)),
            hints: hints(&pairs),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Page::LinkPick(project) = &win.page else {
            return;
        };
        let Some(name) = app.source.connections_to_choose().into_iter().nth(win.sel) else {
            return;
        };
        let mut links = own(app, project);
        match links.iter().position(|l| *l == name) {
            Some(at) => drop(links.remove(at)),
            None => links.push(name),
        }
        send(app, project, &links);
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        let Page::LinkPick(project) = &win.page else {
            return;
        };
        let name = app.source.connections_to_choose().into_iter().nth(win.sel);
        let mut links = own(app, project);
        match links.iter().position(|l| Some(l) == name.as_ref()) {
            Some(at) if key == 'p' => links.swap(0, at),
            _ => return,
        }
        send(app, project, &links);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    fn ids(app: &App) -> Vec<String> {
        own(app, "shop-bot")
    }

    #[test]
    fn c_opens_the_picker_and_enter_toggles_a_connection() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Char('c')]);
        let page = app.win().map(|w| w.page.clone());
        assert_eq!(page, Some(Page::LinkPick("shop-bot".to_owned())));
        let view = app.win().map(|w| LinkPick.view(&app, w)).unwrap_or_default();
        assert_eq!(view.rows.len(), app.source.connections_to_choose().len());
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        assert_eq!(ids(&app), ["claude-3", "claude-1", "claude-2", "codex-1"]);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(ids(&app), ["claude-3", "claude-1", "claude-2"]);
    }

    #[test]
    fn p_makes_the_selected_connection_primary() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Char('c')]);
        press(&mut app, &[KeyCode::Down, KeyCode::Char('p')]);
        assert_eq!(ids(&app)[0], "claude-2");
    }
}
