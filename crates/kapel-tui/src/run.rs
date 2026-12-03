//! The terminal run loop: sets the terminal up, feeds its events to the app and restores it (R-129).

use std::io;
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};

use crate::app::App;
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

/// Runs the interface over the source until the owner closes it.
pub fn run(source: Box<dyn Source>) -> io::Result<()> {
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
    while !app.quit {
        terminal.draw(|f| screen::draw(f, &mut app))?;
        if event::poll(POLL)? {
            handle_event(&mut app, event::read()?);
        }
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
}
