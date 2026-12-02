//! The command list above the input: the command table, its matching and its drawing (R-120, R-121).

use super::Lay;
use crate::app::App;
use crate::draw::hit::Hit;
use crate::draw::widgets::{fill, put, rule, width};
use crate::text::t;
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// The commands: the name, the key of the arguments, the key of the description and whether
/// the harness runs it.
const CMDS: [(&str, &str, &str, bool); 15] = [
    ("/menu", "", "shell.cmd_menu", false),
    ("/project", "shell.arg_name", "shell.cmd_project", false),
    ("/project", "shell.arg_structure", "shell.cmd_structure", false),
    ("/project", "shell.arg_jobs", "shell.cmd_jobs", false),
    ("/sessions", "", "shell.cmd_sessions", false),
    ("/processes", "", "shell.cmd_processes", false),
    ("/connect", "", "shell.cmd_connect", false),
    ("/system", "", "shell.cmd_system", false),
    ("/notifications", "", "shell.cmd_notifications", false),
    ("/settings", "", "shell.cmd_settings", false),
    ("/quit", "", "shell.cmd_quit", false),
    ("/compact", "", "shell.cmd_compact", true),
    ("/context", "", "shell.cmd_context", true),
    ("/usage", "", "shell.cmd_usage", true),
    ("/model", "shell.arg_model", "shell.cmd_model", true),
];

/// The list is open: no window, and the input starts with a slash.
pub fn active(app: &App) -> bool {
    app.stack.is_empty() && app.input.starts_with('/')
}

/// Places in the table of the commands that match the typed text.
fn matches(input: &str) -> Vec<usize> {
    let typed = input.trim_start_matches('/').to_lowercase();
    let first = typed.split_whitespace().next().unwrap_or_default();
    let more = typed.contains(' ');
    let fits = |&i: &usize| CMDS[i].0[1..].starts_with(first) && (!more || !CMDS[i].1.is_empty());
    (0..CMDS.len()).filter(fits).collect()
}

/// Draws the list above the input: a rule with the count, the rows and a rule.
pub fn draw(buf: &mut Buffer, l: &Lay, app: &mut App) {
    if !active(app) {
        return;
    }
    let found = matches(&app.input);
    let rows = found.len().clamp(1, 10) as u16;
    let bottom = l.input.y.saturating_sub(1);
    let top = bottom.saturating_sub(rows + 1);
    let (x, w) = (l.input.x, l.input.width);
    // The list covers what is under it, clicks included.
    let area = Rect::new(x, top, w, rows + 2);
    app.hits.retain(|(r, _)| !r.intersects(area));
    for y in top..=bottom {
        put(buf, x, y, &" ".repeat(usize::from(w)), theme::base(), w);
    }
    let pop = Style::new().bg(theme::pop_color());
    fill(buf, Rect::new(x, top + 1, w, rows), pop);
    rule(buf, x, top, w);
    rule(buf, x, bottom, w);
    let count = format!(" {} ", found.len());
    let count_x = l.input.right().saturating_sub(width(&count) + 1);
    put(buf, count_x, top, &count, theme::dim(), width(&count));
    if found.is_empty() {
        let none = t("shell.no_command");
        put(buf, x + 4, top + 1, &none, theme::dim().patch(pop), w.saturating_sub(4));
        return;
    }
    let sel = app.slash_sel.min(found.len() - 1);
    let skip = (sel + 1).saturating_sub(usize::from(rows));
    let shown = found.iter().enumerate().skip(skip).take(usize::from(rows));
    for (y, (i, &at)) in (top + 1..).zip(shown) {
        let (name, args, desc, harness) = CMDS[at];
        let selected = i == sel;
        let bg = if selected {
            theme::bar_color()
        } else {
            theme::pop_color()
        };
        let row = Rect::new(x, y, w, 1);
        fill(buf, row, Style::new().bg(bg));
        if selected {
            put(buf, x + 2, y, "❯", theme::bright().bg(bg), 1);
        }
        let style = if selected { theme::bold() } else { theme::bright() };
        let end = put(buf, x + 4, y, name, style.bg(bg), 20);
        let dim = theme::dim().bg(bg);
        if !args.is_empty() {
            put(buf, end + 1, y, &t(args), dim, 18);
        }
        if harness {
            let tag = format!("[{}]", t("shell.group_harness"));
            put(buf, (x + 40).saturating_sub(width(&tag)), y, &tag, dim, width(&tag));
        }
        put(buf, x + 42, y, &t(desc), dim, w.saturating_sub(44));
        app.hits.push((row, Hit::Slash(i)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn the_list_is_drawn_for_a_typed_prefix() {
        let mut app = App::new(Box::new(Offline));
        app.input = "/co".to_owned();
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, &mut app)).expect("frame");
        let buf = terminal.backend().buffer();
        let row = |y| -> String { (0..160).map(|x| buf[(x, y)].symbol()).collect() };
        let slash = |(r, hit): &(Rect, Hit)| match hit {
            Hit::Slash(i) => Some((*i, r.y)),
            _ => None,
        };
        let (places, ys): (Vec<usize>, Vec<u16>) = app.hits.iter().filter_map(slash).unzip();
        assert_eq!(places, [0, 1, 2]);
        assert!(row(ys[0] - 1).contains(" 3 "));
        let tag = format!("[{}]", t("shell.group_harness"));
        let wanted = [
            ("❯ /connect", "shell.cmd_connect", false),
            ("/compact", "shell.cmd_compact", true),
            ("/context", "shell.cmd_context", true),
        ];
        for (y, (name, desc, harness)) in ys.into_iter().zip(wanted) {
            let line = row(y);
            assert!(line.contains(name) && line.contains(&t(desc)), "{line}");
            assert_eq!(line.contains(&tag), harness, "{line}");
        }
    }
}
