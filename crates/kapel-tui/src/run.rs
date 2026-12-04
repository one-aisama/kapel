//! The terminal run loop: sets the terminal up, feeds its events to the app and restores it (R-129).

use std::io;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};

use crate::app::App;
use crate::nocore::CoreAccess;
use crate::screen;
use crate::source::Source;

/// How long one turn of the loop waits for an event before it draws again.
const POLL: Duration = Duration::from_millis(100);

/// Puts the terminal back; a failure is ignored, as nothing else could repair it.
fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
}

/// Restores the terminal when dropped, also on early return.
struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Runs the interface over the source until the owner closes it. With `waiting` it awaits a core;
/// `linked` is the access of the core that gave the source.
pub fn run(
    source: Box<dyn Source>,
    waiting: Option<Box<dyn CoreAccess>>,
    linked: Option<Box<dyn CoreAccess>>,
) -> io::Result<()> {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Before the previous hook, so that its message stays on the normal screen.
        restore_terminal();
        previous(info);
    }));
    enable_raw_mode()?;
    let _guard = Guard;
    execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut app = App::new(source);
    app.waiting = waiting;
    app.linked = linked;
    // The caller has made the first try already.
    app.core_busy = app.waiting.as_mut().is_some_and(|access| access.busy());
    while !app.quit {
        app.retry(Instant::now());
        terminal.draw(|f| screen::draw(f, &mut app))?;
        if event::poll(POLL)? {
            handle_waiting(&mut app, waiting_event)?;
        }
    }
    Ok(())
}

/// The next event of the terminal if one is already waiting; never blocks.
fn waiting_event() -> io::Result<Option<Event>> {
    if event::poll(Duration::ZERO)? {
        event::read().map(Some)
    } else {
        Ok(None)
    }
}

/// Handles every waiting event before the next draw; nothing more is read once the app wants to quit.
fn handle_waiting(app: &mut App, mut next: impl FnMut() -> io::Result<Option<Event>>) -> io::Result<()> {
    while !app.quit {
        let Some(event) = next()? else {
            break;
        };
        handle_event(app, event);
    }
    Ok(())
}

/// One terminal event; key releases are ignored, and a resize needs only the next draw.
fn handle_event(app: &mut App, event: Event) {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => app.handle_key(key),
        Event::Mouse(mouse) => app.handle_mouse(mouse),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};

    #[test]
    fn a_key_press_is_handled_and_its_release_is_ignored() {
        let mut app = App::new(Box::new(Offline));
        let mut key = KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE);
        key.kind = KeyEventKind::Release;
        handle_event(&mut app, Event::Key(key));
        assert!(!app.help);
        key.kind = KeyEventKind::Press;
        handle_event(&mut app, Event::Key(key));
        assert!(app.help);
    }

    #[test]
    fn a_mouse_event_reaches_the_app() {
        let mut app = App::new(Box::new(Offline));
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        handle_event(&mut app, Event::Mouse(wheel));
        assert_eq!(app.scroll, 3);
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    #[test]
    fn every_waiting_event_is_handled_in_one_turn() -> io::Result<()> {
        let mut app = App::new(Box::new(Offline));
        let mut waiting = "abc".chars().map(|c| key(KeyCode::Char(c), KeyModifiers::NONE));
        handle_waiting(&mut app, || Ok(waiting.next()))?;
        assert_eq!(app.input, "abc");
        Ok(())
    }

    #[test]
    fn nothing_is_read_after_the_app_wants_to_quit() -> io::Result<()> {
        let mut app = App::new(Box::new(Offline));
        let mut waiting = [
            key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            key(KeyCode::Char('a'), KeyModifiers::NONE),
        ]
        .into_iter();
        handle_waiting(&mut app, || Ok(waiting.next()))?;
        assert!(app.quit);
        assert_eq!(waiting.count(), 1);
        Ok(())
    }
}
