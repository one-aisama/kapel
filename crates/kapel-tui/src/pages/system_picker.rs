//! The system picker of a project: the systems with their descriptions, the chosen one marked (R-127).

use crate::app::App;
use crate::draw::rows::{Row, Table, c, cols, cs, item};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The column names, then one selectable row per system: name, description and the mark.
fn picker_rows(systems: &[(String, String)], chosen: &str) -> Vec<Row> {
    let table = Table::new(&[24], &[], 8);
    let names = [t("card.col_system"), t("card.col_description")];
    let mut rows = vec![cols(&table, &[&names[0], &names[1], ""])];
    rows.extend(systems.iter().map(|(name, description)| {
        let mark = if name == chosen {
            cs(t("card.system_chosen"), theme::bright())
        } else {
            c("")
        };
        item(vec![cs(name, theme::bright()), c(description), mark]).t(&table)
    }));
    rows
}

/// The page.
pub struct SystemPicker;

impl PageImpl for SystemPicker {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("card.project_system")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let Page::SystemPicker(project) = &win.page else {
            return View::default();
        };
        let chosen = app.source.card_info(project).map(|card| card.system);
        let pairs = [
            ("↑↓", &*t("card.hint_select")),
            ("Enter", &*t("card.hint_choose")),
            ("Esc", &*t("card.hint_back")),
        ];
        View {
            rows: picker_rows(&app.source.systems_to_choose(), &chosen.unwrap_or_default()),
            hints: hints(&pairs),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Page::SystemPicker(project) = &win.page else {
            return;
        };
        let Some((system, _)) = app.source.systems_to_choose().into_iter().nth(win.sel) else {
            return;
        };
        if app.source.set_project_system(project, &system).is_ok() {
            app.back();
            app.say(fill("card.system_set", &[("system", &system)]));
        } else {
            app.say(t("card.system_refused"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, render_text, sample_app};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn picking_a_system_shows_it() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        press(&mut app, &[KeyCode::Enter]);
        let picker = render_text(&mut app, 160, 48);
        for text in ["Standard build", "Full cycle", "Light build", "Short cycle"] {
            assert!(picker.contains(text), "{picker}");
        }
        assert!(picker.contains(&t("card.system_chosen")), "{picker}");
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let page = app.win().map(|w| w.page.clone());
        assert_eq!(page, Some(Page::Project("shop-bot".to_owned())));
        let system = app.source.card_info("shop-bot").map(|card| card.system);
        assert_eq!(system.as_deref(), Some("Light build"));
        let card = render_text(&mut app, 160, 48);
        assert!(card.contains("Light build"), "{card}");
        assert!(!card.contains("Standard build"), "{card}");
    }
}
