//! The State tab of the project card: sessions by state and token use by model (R-127).

use crate::app::App;
use crate::data::card::TokenUse;
use crate::data::sessions::{SessionInfo, SessionState};
use crate::draw::rows::{Align, Row, Table, blank, c, cs, head, info, kv, kv_styled};
use crate::draw::view::{View, bar};
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;
use crate::tree::tree;

/// Width of a token bar in cells.
const BAR: u16 = 24;

/// How many sessions of the project are in each state, then the central session.
fn session_rows(sessions: &[SessionInfo], project: &str) -> Vec<Row> {
    let count = |state: SessionState| {
        let own = sessions.iter().filter(|s| s.project.as_deref() == Some(project));
        own.filter(|s| s.state == state).count()
    };
    let approval = count(SessionState::Approval);
    let style = if approval > 0 { theme::accent() } else { theme::bright() };
    let plain = |key: &str, state| kv(&t(key), count(state).to_string());
    let mut rows = vec![
        head(t("card.head_sessions")),
        plain("card.count_active", SessionState::Active),
        kv_styled(&t("card.count_approval"), approval.to_string(), style),
        plain("card.count_waiting", SessionState::Waiting),
        plain("card.count_done", SessionState::Done),
    ];
    if let Some(&(index, _)) = tree(sessions, project).first() {
        let central = &sessions[index];
        rows.push(kv(&t("card.central"), &central.name));
        rows.push(kv(&t("card.central_context"), central.context_label()));
    }
    rows
}

/// One line per model: its name, the bar of its share and the amount used.
fn token_rows(tokens: &[TokenUse]) -> Vec<Row> {
    let table = Table::new(&[], &[(BAR, Align::Left)], 16);
    let mut rows = vec![blank(), head(t("card.head_tokens"))];
    rows.extend(tokens.iter().map(|used| {
        let share = cs(bar(used.percent, 100, BAR.into()), theme::dim());
        info(vec![c(&used.model), share, cs(&used.amount, theme::bright())]).t(&table)
    }));
    rows
}

/// The tab.
pub struct State;

impl PageImpl for State {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        let mut rows = session_rows(&app.source.sessions(), name);
        let card = app.source.card_info(name);
        rows.extend(token_rows(&card.map(|i| i.tokens).unwrap_or_default()));
        View {
            rows,
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::sample_app;

    fn rows_of(project: &str) -> Vec<Row> {
        let mut app = sample_app();
        app.project_page(project, 0);
        app.win().map(|w| State.view(&app, w)).unwrap_or_default().rows
    }

    fn texts(row: &Row) -> Vec<&str> {
        row.cells.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn the_sample_sessions_are_counted_by_state() {
        let rows = rows_of("shop-bot");
        let values: Vec<_> = rows[1..7].iter().map(|r| texts(r)[1]).collect();
        assert_eq!(values, ["6", "1", "0", "3", "shop-bot: general build", "84k / 200k"]);
        assert_eq!(texts(&rows[2])[0], t("card.count_approval"));
        assert_eq!(rows[2].cells[1].style, theme::accent());
        let calm = rows_of("crm-sync");
        assert_eq!(texts(&calm[2])[1], "0");
        assert_eq!(calm[2].cells[1].style, theme::bright());
    }

    #[test]
    fn the_sample_token_use_has_a_bar() {
        let rows = rows_of("shop-bot");
        assert_eq!(texts(&rows[8]), [t("card.head_tokens")]);
        let share = format!("{}{}", "█".repeat(10), "░".repeat(14));
        assert_eq!(texts(&rows[9]), ["opus", share.as_str(), "1300k"]);
    }
}
