//! The command list above the input: the commands, their matching, keys, run and drawing (R-120, R-121).

use super::{Lay, home, input};
use crate::app::App;
use crate::draw::hit::Hit;
use crate::draw::widgets::{fill, put, rule, width};
use crate::layout::latin;
use crate::pages::Page;
use crate::text::t;
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// The commands: the name, the key of the arguments, the key of the description and whether
/// the harness runs it.
const CMDS: [(&str, &str, &str, bool); 18] = [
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
    ("/word", "shell.arg_word", "shell.cmd_word", false),
    ("/compact", "", "shell.cmd_compact", true),
    ("/context", "", "shell.cmd_context", true),
    ("/usage", "", "shell.cmd_usage", true),
    ("/model", "shell.arg_model", "shell.cmd_model", true),
    ("/interrupt", "", "shell.cmd_interrupt", false),
    ("/close", "", "shell.cmd_close", false),
];

/// The words that name the card tabs after the first one, in their order.
const TABS: [&str; 5] = ["sessions", "structure", "jobs", "info", "settings"];

/// The list is open: no window, and the input starts with a slash.
pub fn active(app: &App) -> bool {
    app.stack.is_empty() && app.input.starts_with('/')
}

/// The word of a command as the Latin keys type it (R-128).
fn command_word(word: &str) -> String {
    word.chars().map(latin).collect()
}

/// Places in the table of the commands that match the typed text.
fn matches(input: &str) -> Vec<usize> {
    let typed = input.trim_start_matches('/').to_lowercase();
    let first = command_word(typed.split_whitespace().next().unwrap_or_default());
    let more = typed.contains(' ');
    let fits = |&i: &usize| CMDS[i].0[1..].starts_with(&first) && (!more || !CMDS[i].1.is_empty());
    (0..CMDS.len()).filter(fits).collect()
}

/// A key of the open list; false when the list has no use for it.
pub fn key(app: &mut App, code: KeyCode) -> bool {
    let count = matches(&app.input).len().max(1);
    match code {
        KeyCode::Up => app.slash_sel = (app.slash_sel + count - 1) % count,
        KeyCode::Down | KeyCode::Tab => app.slash_sel = (app.slash_sel + 1) % count,
        KeyCode::Enter => run(app),
        KeyCode::Esc => close(app),
        _ => return false,
    }
    true
}

/// Empties the input line, which closes the list.
fn close(app: &mut App) {
    app.input.clear();
    app.slash_sel = 0;
}

/// The place of the card tab with this name.
fn tab_of(word: &str) -> Option<usize> {
    TABS.iter().position(|tab| *tab == word).map(|i| i + 1)
}

/// Runs the typed project command, else the selected one.
pub fn run(app: &mut App) {
    let typed = app.input.trim_start_matches('/').to_lowercase();
    let mut words = typed.split_whitespace();
    let command = words.next().map(command_word);
    if let (Some("project"), Some(word)) = (command.as_deref(), words.next()) {
        // A name is matched as typed too: it is text, unlike the command and the tab.
        let keys = command_word(word);
        let mut projects = app.source.projects().into_iter();
        let named = |name: String| name == word || name == keys;
        if let Some(project) = projects.find(|p| named(p.name.to_lowercase())) {
            close(app);
            let tab = words.next().map(command_word);
            app.project_page(&project.name, tab.as_deref().and_then(tab_of).unwrap_or(0));
            return;
        }
        if let Some(tab) = tab_of(&keys) {
            close(app);
            current_card(app, tab);
            return;
        }
    }
    let found = matches(&app.input);
    let Some(&at) = found.get(app.slash_sel.min(found.len().saturating_sub(1))) else {
        app.say(t("shell.no_command"));
        return;
    };
    let (name, args, _, harness) = CMDS[at];
    if harness {
        session_command(app, name);
        return;
    }
    if name == "/word" {
        word_command(app);
        return;
    }
    if name == "/interrupt" || name == "/close" {
        stop_command(app, name);
        return;
    }
    close(app);
    match (name, args) {
        ("/menu", _) => app.go_home(),
        ("/project", "shell.arg_structure") => current_card(app, 2),
        ("/project", "shell.arg_jobs") => current_card(app, 3),
        ("/notifications", _) => app.go(Page::Notices),
        ("/quit", _) => app.quit = true,
        _ => {
            if let Some(item) = home::MENU.iter().position(|(_, command, _)| *command == name) {
                home::open_item(app, item);
            }
        }
    }
}

/// Hands the command and the typed arguments to the current session; a refused one stays in
/// the input line.
fn session_command(app: &mut App, name: &str) {
    let Some(id) = app.session.clone() else {
        app.say(t("shell.no_session"));
        return;
    };
    let typed = app.input.split_once(char::is_whitespace);
    let args = typed.map_or("", |(_, rest)| rest.trim()).to_owned();
    match app.source.session_command(&id, name, &args) {
        Ok(()) => {
            close(app);
            app.scroll = 0;
            app.home = false;
        }
        Err(refusal) => input::refused(app, refusal),
    }
}

/// Interrupts or closes the current session; a refused command stays in the input line.
fn stop_command(app: &mut App, name: &str) {
    let Some(id) = app.session.clone() else {
        app.say(t("shell.no_session"));
        return;
    };
    let (done, said) = if name == "/close" {
        (app.source.close_session(&id), "shell.closed")
    } else {
        (app.source.interrupt_session(&id), "shell.interrupted")
    };
    match done {
        Ok(()) => {
            close(app);
            app.say(t(said));
        }
        Err(refusal) => input::refused(app, refusal),
    }
}

/// Gives the owner's word about the current session's project; a refused one stays in the
/// input line.
fn word_command(app: &mut App) {
    let Some(project) = app.cur_session().and_then(|s| s.project) else {
        app.say(t("shell.no_session"));
        return;
    };
    let mut words = app.input.split_whitespace().skip(1);
    let kind = words.next().map(|word| command_word(&word.to_lowercase()));
    let verdict = words.next().map(|word| command_word(&word.to_lowercase()));
    let yes = match verdict.as_deref() {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    };
    let target = words.next().map(str::to_owned);
    let text = words.collect::<Vec<_>>().join(" ");
    let (Some(kind), Some(yes), Some(target)) = (kind, yes, target) else {
        app.say(t("shell.word_usage"));
        return;
    };
    match app.source.give_word(&project, &kind, &target, yes, &text) {
        Ok(()) => {
            close(app);
            app.say(t("shell.word_given"));
        }
        Err(refusal) => input::refused(app, refusal),
    }
}

/// This tab of the card of the current session's project; without one, the list of projects.
fn current_card(app: &mut App, tab: usize) {
    app.go(Page::Projects);
    if let Some(project) = app.cur_session().and_then(|s| s.project) {
        app.project_page(&project, tab);
    }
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
    use crate::data::Refusal;
    use crate::data::sessions::tests::session;
    use crate::data::sessions::{Place, SessionInfo, SessionsSource};
    use crate::data::work::WorkSource;
    use crate::keys::tests::russian;
    use crate::sample::Sample;
    use crate::source::Offline;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Types the text in the work area of a sample session, moves down and presses Enter.
    fn entered(text: &str, down: usize) -> App {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        let typed = text.chars().map(KeyCode::Char);
        let moves = std::iter::repeat_n(KeyCode::Down, down);
        for code in typed.chain(moves).chain([KeyCode::Enter]) {
            app.handle_key(KeyEvent::from(code));
        }
        app
    }

    fn top(app: &App) -> Option<(Page, usize)> {
        app.win().map(|w| (w.page.clone(), w.tab))
    }

    #[test]
    fn each_kapel_command_opens_its_page() {
        let card = |tab| (Page::Project("shop-bot".to_owned()), tab);
        let pages = [
            (Page::Projects, 0),
            card(2),
            card(3),
            (Page::Sessions, 0),
            (Page::Processes, 0),
            (Page::Connect, 0),
            (Page::Systems, 0),
            (Page::Notices, 0),
            (Page::Settings, 0),
        ];
        let menu = entered("/", 0);
        assert!(menu.home && menu.stack.is_empty() && menu.input.is_empty());
        for (down, page) in (1..).zip(pages) {
            let app = entered("/", down);
            assert!(app.input.is_empty());
            assert_eq!(top(&app), Some(page));
        }
    }

    #[test]
    fn the_typed_quit_command_closes_on_one_enter() {
        let app = entered("/quit", 0);
        assert!(app.quit);
    }

    #[test]
    fn the_menu_entry_quit_still_opens_the_quit_page() {
        let mut app = App::new(Box::new(Sample::default()));
        home::open_item(&mut app, home::MENU.len() - 1);
        assert!(!app.quit);
        assert_eq!(top(&app), Some((Page::Quit, 0)));
    }

    #[test]
    fn a_project_command_with_a_name_opens_the_tab() {
        let app = entered("/project shop-bot structure", 0);
        assert_eq!(top(&app), Some((Page::Project("shop-bot".to_owned()), 2)));
    }

    #[test]
    fn a_project_command_with_a_tab_and_no_name_opens_the_current_project() {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("crm-sync");
        app.input = "/project structure".to_owned();
        app.handle_key(KeyEvent::from(KeyCode::Enter));
        assert!(app.input.is_empty());
        assert_eq!(top(&app), Some((Page::Project("crm-sync".to_owned()), 2)));
    }

    #[test]
    fn command_names_work_in_the_russian_layout() {
        let card = |name: &str| Some((Page::Project(name.to_owned()), 2));
        let named = entered(&russian("/project shop-bot structure"), 0);
        assert_eq!(top(&named), card("shop-bot"));
        let current = entered(&russian("/project structure"), 0);
        assert_eq!(top(&current), card("shop-bot"));
        assert_eq!(top(&entered(&russian("/sessions"), 0)), Some((Page::Sessions, 0)));
        // A refused command stays in the input line as typed.
        let refused = russian("/compact now");
        assert_eq!(entered(&refused, 0).input, refused);
    }

    #[test]
    fn a_click_on_a_row_of_the_drawn_list_runs_its_command() {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        app.input = "/".to_owned();
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, &mut app)).expect("frame");
        let sessions = |(_, hit): &&(Rect, Hit)| matches!(hit, Hit::Slash(4));
        let (row, _) = *app.hits.iter().find(sessions).expect("the row of /sessions");
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: row.x + 4,
            row: row.y,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.input.is_empty());
        assert_eq!(top(&app), Some((Page::Sessions, 0)));
    }

    #[test]
    fn a_refused_harness_command_stays_in_the_input() {
        let app = entered("/compact", 0);
        assert_eq!(app.input, "/compact");
        assert_eq!(app.toast, Some(t("work.refused_unavailable")));
    }

    #[test]
    fn a_word_command_gives_the_word_or_keeps_the_input() {
        let given = entered("/word security_ban no net too wide", 0);
        assert!(given.input.is_empty());
        assert_eq!(given.toast, Some(t("shell.word_given")));
        let russian_typed = entered(&format!("/word {} x", russian("security_ban yes")), 0);
        assert_eq!(russian_typed.toast, Some(t("shell.word_given")));
        let cases = [
            ("/word", "shell.word_usage"),
            ("/word security_ban yes", "shell.word_usage"),
            ("/word security_ban maybe net", "shell.word_usage"),
            ("/word nothing yes net", "work.refused_invalid"),
        ];
        for (typed, said) in cases {
            let app = entered(typed, 0);
            assert_eq!(app.input, typed);
            assert_eq!(app.toast, Some(t(said)), "{typed}");
        }
    }

    /// A word as it reached the source: project, kind, target, verdict and text.
    type Given = (String, String, String, bool, String);

    /// A source with one session that records the words given to it.
    struct Recording(Rc<RefCell<Vec<Given>>>);

    impl SessionsSource for Recording {
        fn sessions(&self) -> Vec<SessionInfo> {
            vec![session("s", Place::Central, None)]
        }
    }

    impl WorkSource for Recording {
        fn give_word(&mut self, project: &str, kind: &str, target: &str, yes: bool, text: &str) -> Result<(), Refusal> {
            let [project, kind, target, text] = [project, kind, target, text].map(str::to_owned);
            self.0.borrow_mut().push((project, kind, target, yes, text));
            Ok(())
        }
    }

    impl crate::data::notices::NoticeSource for Recording {}
    impl crate::data::projects::ProjectsSource for Recording {}
    impl crate::data::card::CardSource for Recording {}
    impl crate::data::newproject::NewProjectSource for Recording {}
    impl crate::data::processes::ProcessSource for Recording {}
    impl crate::data::devices::DeviceSource for Recording {}
    impl crate::data::harness::HarnessSource for Recording {}
    impl crate::data::systems::SystemsSource for Recording {}
    impl crate::data::norms::NormsSource for Recording {}
    impl crate::data::settings::SettingsSource for Recording {}

    #[test]
    fn a_word_command_hands_the_target_verdict_and_reason_to_the_source() {
        let given = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(Box::new(Recording(given.clone())));
        app.open_session("s");
        app.input = "/word security_ban no t reason text".to_owned();
        app.handle_key(KeyEvent::from(KeyCode::Enter));
        let [project, kind, target, text] = ["alpha", "security_ban", "t", "reason text"].map(str::to_owned);
        assert_eq!(*given.borrow(), [(project, kind, target, false, text)]);
    }

    #[test]
    fn interrupt_and_close_say_the_result_or_that_there_is_no_session() {
        for (typed, said) in [("/interrupt", "shell.interrupted"), ("/close", "shell.closed")] {
            let app = entered(typed, 0);
            assert!(app.input.is_empty());
            assert_eq!(app.toast, Some(t(said)), "{typed}");
            let mut none = App::new(Box::new(Offline));
            none.input = typed.to_owned();
            none.handle_key(KeyEvent::from(KeyCode::Enter));
            assert_eq!(none.toast, Some(t("shell.no_session")), "{typed}");
        }
    }

    #[test]
    fn an_unknown_command_says_so() {
        let app = entered("/nothing", 0);
        assert_eq!(app.toast, Some(t("shell.no_command")));
        assert!(app.stack.is_empty());
    }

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
