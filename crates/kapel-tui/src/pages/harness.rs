//! The harness page: the details of a connection and the capabilities checked at connect (R-125).

use crate::app::App;
use crate::data::Refusal;
use crate::data::card::LinkState;
use crate::data::harness::HarnessLink;
use crate::draw::rows::{Row, blank, c, cs, head, info, kv, kv_styled};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;

/// The connection with this id.
fn link(app: &App, id: &str) -> Option<HarnessLink> {
    app.source.links().into_iter().find(|l| l.id == id)
}

/// The state and the properties of the connection.
fn detail_rows(link: &HarnessLink) -> Vec<Row> {
    let style = match link.state {
        LinkState::Connected => theme::bright(),
        LinkState::LimitUsed | LinkState::NoLogin => theme::text(),
        LinkState::Disconnected => theme::dim(),
    };
    let projects = match link.projects.is_empty() {
        true => "—".to_owned(),
        false => link.projects.join(", "),
    };
    let mut rows = vec![kv_styled(&t("connect.link_state"), link.state.label(), style)];
    let values = [
        ("connect.link_harness", link.harness.clone()),
        ("connect.link_account", link.account.clone()),
        ("connect.link_model", link.model.clone()),
        ("connect.link_effort", link.effort.clone()),
        ("connect.link_version", link.version.clone()),
        ("connect.link_devices", link.devices.join(", ")),
        ("connect.link_projects", projects),
    ];
    rows.extend(values.map(|(key, value)| kv(&t(key), value)));
    rows
}

/// The heading and each capability with whether the connection has it.
fn capability_rows(capabilities: Vec<(String, bool)>) -> Vec<Row> {
    let mut rows = vec![blank(), head(t("connect.head_capabilities"))];
    rows.extend(capabilities.into_iter().map(|(name, on)| {
        let mark = match on {
            true => cs(t("connect.cap_present"), theme::text()),
            false => cs("—", theme::dim()),
        };
        info(vec![c(name), mark])
    }));
    rows
}

/// Disconnects the connection on the second press.
fn disconnect(app: &mut App, id: &str) {
    if link(app, id).is_some_and(|l| l.state == LinkState::Disconnected) {
        app.say(t("connect.already_disconnected"));
        return;
    }
    if !app.dangerous("connect.confirm_disconnect") {
        return;
    }
    match app.source.disconnect(id) {
        Ok(()) => app.say(t("connect.disconnected")),
        Err(Refusal::Already) => app.say(t("connect.already_disconnected")),
        Err(_) => app.say(t("connect.disconnect_refused")),
    }
}

/// The page.
pub struct Harness;

impl PageImpl for Harness {
    fn crumb(&self, app: &App, win: &Win, _top: bool) -> String {
        match &win.page {
            Page::Harness(id) => link(app, id).map(|l| l.label()).unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Harness(id) = &win.page else {
            return View::default();
        };
        let Some(found) = link(app, id) else {
            return View::default();
        };
        let mut rows = detail_rows(&found);
        rows.extend(capability_rows(app.source.capabilities(id)));
        View {
            rows,
            hints: hints(&[
                ("↑↓", &t("connect.hint_scroll")),
                ("x", &t("connect.hint_disconnect")),
                ("Esc", &t("connect.hint_back")),
            ]),
            ..View::default()
        }
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        match &win.page {
            Page::Harness(id) if key == 'x' => disconnect(app, id),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    /// The cells of every row of the page of the connection.
    fn texts(app: &App, id: &str) -> Vec<Vec<String>> {
        let view = Harness.view(app, &Win::new(Page::Harness(id.to_owned())));
        let rows = view.rows.into_iter();
        rows.map(|r| r.cells.into_iter().map(|c| c.text).collect()).collect()
    }

    #[test]
    fn the_page_shows_the_details_and_the_capabilities() {
        let mut app = sample_app();
        app.go(Page::Harness("codex-1".to_owned()));
        assert!(app.title().ends_with("Codex · account 1"));
        let rows = texts(&app, "codex-1");
        assert_eq!(rows[0], [t("connect.link_state"), LinkState::Connected.label()]);
        let values: Vec<_> = rows[1..8].iter().map(|cells| cells[1].as_str()).collect();
        let expected = [
            "Codex",
            "account 1",
            "gpt-5",
            "high",
            "0.9.0",
            "console-linux",
            "crm-sync",
        ];
        assert_eq!(values, expected);
        assert_eq!(rows[9], [t("connect.head_capabilities")]);
        assert_eq!(rows.len(), 18);
        assert_eq!(rows[10], [t("connect.cap_talk"), t("connect.cap_present")]);
        assert_eq!(texts(&app, "codex-2")[7][1], "—");
        assert!(texts(&app, "unknown").is_empty());
    }

    #[test]
    fn disconnect_needs_two_presses() {
        let mut app = sample_app();
        app.go(Page::Harness("codex-1".to_owned()));
        press(&mut app, &[KeyCode::Char('x')]);
        assert_eq!(app.confirm, Some(t("connect.confirm_disconnect")));
        assert_eq!(texts(&app, "codex-1")[0][1], LinkState::Connected.label());
        press(&mut app, &[KeyCode::Char('x')]);
        assert_eq!(app.toast, Some(t("connect.disconnected")));
        let rows = texts(&app, "codex-1");
        assert_eq!(rows[0][1], LinkState::Disconnected.label());
        assert_eq!(rows[10], [t("connect.cap_talk"), "—".to_owned()]);
        press(&mut app, &[KeyCode::Char('x')]);
        assert_eq!(app.confirm, None);
        assert_eq!(app.toast, Some(t("connect.already_disconnected")));
    }
}
