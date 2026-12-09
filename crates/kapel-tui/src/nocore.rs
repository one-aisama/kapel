//! The interface without a running core: it retries the connection and offers to start the core (R-125, R-129).

use std::time::{Duration, Instant};

use crate::app::App;
use crate::source::{Offline, Source};
use crate::text::{fill, t};

/// The shortest time between two tries to connect.
const RETRY: Duration = Duration::from_secs(2);

/// How the interface reaches the core: while none is linked, and to learn that the linked one stopped.
pub trait CoreAccess {
    /// A source over the core, when one answers.
    fn connect(&mut self) -> Option<Box<dyn Source>>;
    /// Starts the core; the error says why it did not start.
    fn start(&mut self) -> Result<(), String>;
    /// Starts the core and notes the moment; by default the same as `start`.
    fn begin_start(&mut self) -> Result<(), String> {
        self.start()
    }
    /// The seconds since the start began while the started core has not answered yet.
    fn starting_secs(&self) -> Option<u64> {
        None
    }
    /// Asked while a start is awaited: why the started core exited or gave up.
    fn start_failed(&mut self) -> Option<String> {
        None
    }
    /// Asked after a failed connect: true when a core accepted the connection but did not answer.
    fn busy(&mut self) -> bool {
        false
    }
    /// Asked about a linked core: false when it has stopped.
    fn alive(&mut self) -> bool {
        true
    }
}

impl App {
    /// At most once in `RETRY`: tries to connect to an awaited core, or asks whether the linked one is alive.
    pub fn retry(&mut self, now: Instant) {
        if self.tried.is_some_and(|at| now.duration_since(at) < RETRY) {
            return;
        }
        if let Some(access) = self.waiting.as_mut() {
            self.tried = Some(now);
            if let Some(source) = access.connect() {
                self.source = source;
                self.linked = self.waiting.take();
                self.core_busy = false;
            } else {
                self.core_busy = access.busy();
                if access.starting_secs().is_some()
                    && let Some(error) = access.start_failed()
                {
                    self.say(fill("shell.core_start_failed", &[("error", &error)]));
                }
            }
        } else if let Some(access) = self.linked.as_mut() {
            self.tried = Some(now);
            if !access.alive() {
                self.core_stopped();
            }
        }
    }

    /// Awaits the stopped core again from the home page, which keeps the typed input and says what happened.
    fn core_stopped(&mut self) {
        self.source = Box::new(Offline);
        self.waiting = self.linked.take();
        let input = std::mem::take(&mut self.input);
        self.go_home();
        self.input = input;
        self.session = None;
        self.scroll = 0;
        self.edit = None;
        self.confirm = None;
        self.say(t("shell.core_stopped"));
    }

    /// Starts the awaited core; after a success the next try is made at once.
    pub fn start_core(&mut self) {
        let Some(access) = self.waiting.as_mut() else {
            return;
        };
        match access.begin_start() {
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

        fn alive(&mut self) -> bool {
            self.up.get()
        }
    }

    /// An access whose start is under way for 7 seconds and which may have failed.
    struct Starting(Option<&'static str>);

    impl CoreAccess for Starting {
        fn connect(&mut self) -> Option<Box<dyn Source>> {
            None
        }

        fn start(&mut self) -> Result<(), String> {
            Ok(())
        }

        fn starting_secs(&self) -> Option<u64> {
            Some(7)
        }

        fn start_failed(&mut self) -> Option<String> {
            self.0.map(str::to_owned)
        }
    }

    fn starting(failure: Option<&'static str>) -> App {
        let mut app = App::new(Box::new(Offline));
        app.waiting = Some(Box::new(Starting(failure)));
        app
    }

    #[test]
    fn the_home_shows_a_starting_core_with_the_seconds() {
        let text = render_text(&mut starting(None), 160, 48);
        assert!(text.contains(&fill("shell.core_starting", &[("secs", "7")])), "{text}");
        assert!(!text.contains(&t("shell.no_core")));
    }

    #[test]
    fn a_failed_start_is_said_and_a_pending_one_is_silent() {
        let mut app = starting(Some("boom"));
        app.retry(Instant::now());
        assert!(render_text(&mut app, 160, 48).contains(&fill("shell.core_start_failed", &[("error", "boom")])));
        let mut app = starting(None);
        app.retry(Instant::now());
        assert!(!render_text(&mut app, 160, 48).contains(&t("shell.core_start_failed").replace("{error}", "")));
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
    fn a_stopped_core_is_awaited_again_and_ctrl_r_starts_it() {
        let (mut app, core) = waiting();
        core.up.set(true);
        let first = Instant::now();
        app.retry(first);
        let id = app.source.sessions().first().map(|s| s.id.clone()).unwrap_or_default();
        app.open_session(&id);
        app.input = "draft".to_owned();
        core.up.set(false);
        app.retry(first + RETRY / 2);
        assert!(app.waiting.is_none() && app.session.is_some());
        app.retry(first + RETRY);
        assert!(app.waiting.is_some() && app.source.sessions().is_empty());
        assert!(app.home && app.session.is_none() && app.input == "draft");
        assert!(render_text(&mut app, 160, 48).contains(&t("shell.core_stopped")));
        ctrl(&mut app, 'r');
        assert!(app.waiting.is_none() && core.starts.get() == 1 && core.tries.get() == 2);
        assert!(!app.source.sessions().is_empty());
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
