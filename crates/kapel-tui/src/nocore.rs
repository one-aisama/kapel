//! The interface without a running core: it retries the connection and offers to start the core (R-125, R-129).

use std::time::{Duration, Instant};

use crate::app::App;
use crate::source::Source;
use crate::text::fill;

/// The shortest time between two tries to connect.
const RETRY: Duration = Duration::from_secs(2);

/// How the interface reaches the core while none is linked.
pub trait CoreAccess {
    /// A source over the core, when one answers.
    fn connect(&mut self) -> Option<Box<dyn Source>>;
    /// Starts the core; the error says why it did not start.
    fn start(&mut self) -> Result<(), String>;
    /// Asked after a failed connect: true when a core accepted the connection but did not answer.
    fn busy(&mut self) -> bool {
        false
    }
}

impl App {
    /// While a core is awaited, tries to connect, at most once in `RETRY`.
    pub fn retry(&mut self, now: Instant) {
        if self.tried.is_some_and(|at| now.duration_since(at) < RETRY) {
            return;
        }
        let Some(access) = self.waiting.as_mut() else {
            return;
        };
        self.tried = Some(now);
        if let Some(source) = access.connect() {
            self.source = source;
            self.waiting = None;
            self.core_busy = false;
        } else {
            self.core_busy = access.busy();
        }
    }

    /// Starts the awaited core; after a success the next try is made at once.
    pub fn start_core(&mut self) {
        let Some(access) = self.waiting.as_mut() else {
            return;
        };
        match access.start() {
            Ok(()) => {
                self.tried = None;
                self.retry(Instant::now());
            }
            Err(error) => self.say(fill("shell.core_start_failed", &[("error", &error)])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;
    use crate::shot::{ctrl, render_text};
    use crate::source::Offline;
    use crate::text::t;
    use std::cell::Cell;
    use std::rc::Rc;

    /// A core that answers once it is up; it counts the tries and the starts.
    #[derive(Default)]
    struct Core {
        up: Cell<bool>,
        broken: Cell<bool>,
        busy: Cell<bool>,
        tries: Cell<u32>,
        starts: Cell<u32>,
    }

    impl CoreAccess for Rc<Core> {
        fn connect(&mut self) -> Option<Box<dyn Source>> {
            self.tries.set(self.tries.get() + 1);
            self.up.get().then(|| Box::new(Sample::default()) as Box<dyn Source>)
        }

        fn start(&mut self) -> Result<(), String> {
            self.starts.set(self.starts.get() + 1);
            if self.broken.get() {
                return Err("no binary".to_owned());
            }
            self.up.set(true);
            Ok(())
        }

        fn busy(&mut self) -> bool {
            self.busy.get()
        }
    }

    fn waiting() -> (App, Rc<Core>) {
        let core = Rc::new(Core::default());
        let mut app = App::new(Box::new(Offline));
        app.waiting = Some(Box::new(core.clone()));
        (app, core)
    }

    #[test]
    fn the_home_shows_that_no_core_is_running() {
        let (mut app, _) = waiting();
        let text = render_text(&mut app, 160, 48);
        assert!(text.contains(&t("shell.no_core")) && !text.contains(&t("shell.no_notices")));
    }

    #[test]
    fn the_home_tells_a_busy_core_from_an_absent_one() {
        let (mut app, core) = waiting();
        let first = Instant::now();
        for (at, busy) in [(first, true), (first + RETRY, false)] {
            core.busy.set(busy);
            app.retry(at);
            let text = render_text(&mut app, 160, 48);
            assert_eq!(text.contains(&t("shell.core_busy")), busy, "{text}");
            assert_eq!(text.contains(&t("shell.no_core")), !busy, "{text}");
        }
    }

    #[test]
    fn a_retry_switches_the_source_and_removes_the_line() {
        let (mut app, core) = waiting();
        let first = Instant::now();
        app.retry(first);
        core.up.set(true);
        app.retry(first + RETRY / 2);
        assert!(app.waiting.is_some() && core.tries.get() == 1);
        app.retry(first + RETRY);
        assert!(app.waiting.is_none() && !app.source.notices().is_empty());
        assert!(!render_text(&mut app, 160, 48).contains(&t("shell.no_core")));
    }

    #[test]
    fn ctrl_r_starts_the_core_in_both_layouts() {
        let (mut app, core) = waiting();
        core.broken.set(true);
        app.retry(Instant::now());
        ctrl(&mut app, 'r');
        let error = fill("shell.core_start_failed", &[("error", "no binary")]);
        assert!(render_text(&mut app, 160, 48).contains(&error));
        assert!(app.waiting.is_some() && core.starts.get() == 1);
        core.broken.set(false);
        crate::keys::tests::russian("r").chars().for_each(|c| ctrl(&mut app, c));
        assert!(app.waiting.is_none() && core.starts.get() == 2 && core.tries.get() == 2);
    }
}
