//! The picker of additional connections of a new project (R-142), and the stub of the device one.

use crate::app::App;
use crate::data::card::LinkState;
use crate::data::harness::HarnessLink;
use crate::draw::rows::{Row, Table, blank, c, cs, item, text};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::t;
use crate::theme;

/// The connections that can be added: the connected ones except the primary.
fn pickable(app: &App) -> Vec<HarnessLink> {
    let source = app.source.as_ref();
    let primary = app.pages.new_project.primary_link(source).map(|link| link.id);
    let mut links = source.links();
    links.retain(|link| link.state == LinkState::Connected && Some(&link.id) != primary.as_ref());
    links
}

/// One selectable row per connection, the added ones marked, then the note on the primary.
fn link_rows(links: &[HarnessLink], added: &[String]) -> Vec<Row> {
    let table = Table::new(&[], &[], 9);
    let mut rows: Vec<Row> = links
        .iter()
        .map(|link| {
            let mark = if added.contains(&link.id) {
                cs(t("newproject.pick_added"), theme::bright())
            } else {
                c("")
            };
            item(vec![c(link.label()), mark]).t(&table)
        })
        .collect();
    rows.push(blank());
    rows.push(text(t("newproject.pick_primary_hidden")));
    rows
}

/// The page.
pub struct PickLinks;

impl PageImpl for PickLinks {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("newproject.step_connections")
    }

    fn view(&self, app: &App, _win: &Win) -> View {
        let (choose, toggle) = (t("newproject.hint_choose"), t("newproject.pick_hint_toggle"));
        let done = t("newproject.pick_hint_done");
        View {
            rows: link_rows(&pickable(app), &app.pages.new_project.extra_connections),
            hints: hints(&[("↑↓", &*choose), ("Enter", &*toggle), ("Esc", &*done)]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Some(link) = pickable(app).into_iter().nth(win.sel) else {
            return;
        };
        let added = &mut app.pages.new_project.extra_connections;
        match added.iter().position(|id| *id == link.id) {
            Some(at) => {
                added.remove(at);
            }
            None => added.push(link.id),
        }
    }
}

/// The page.
pub struct PickDevices;

impl PageImpl for PickDevices {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Page;
    use crate::shot::{press, render_text, sample_app};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn the_chosen_extras_show_in_the_form() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        let down = KeyCode::Down;
        press(&mut app, &[down, down, down, down, KeyCode::Right]);
        let picker = render_text(&mut app, 160, 48);
        let (codex, grok) = ("Codex · account 1", "Grok Build · account 1");
        assert!(picker.contains(codex) && picker.contains(grok), "{picker}");
        // The primary and the connections that are not connected are not listed.
        let view = PickLinks.view(&app, &Win::new(Page::PickLinks));
        assert_eq!(view.selectable(), 2, "{picker}");
        press(&mut app, &[KeyCode::Enter, down, KeyCode::Enter]);
        assert_eq!(app.pages.new_project.extra_connections, ["codex-1", "grok-1"]);
        let marked = render_text(&mut app, 160, 48);
        assert_eq!(marked.matches(&t("newproject.pick_added")).count(), 2, "{marked}");
        press(&mut app, &[KeyCode::Up, KeyCode::Enter, KeyCode::Esc]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewProject));
        assert_eq!(app.pages.new_project.extra_connections, ["grok-1"]);
        let form = render_text(&mut app, 160, 48);
        assert!(form.contains(grok) && !form.contains(codex), "{form}");
    }
}
