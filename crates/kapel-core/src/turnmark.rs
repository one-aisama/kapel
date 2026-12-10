//! Part marker: a part of a turn longer than the slow limit is reported with its path and duration (R-010).

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

type Sink = Box<dyn Fn(String) + Send + Sync>;
type Stack = Vec<(String, Instant)>;

/// Open parts per thread; a part ending after longer than `slow` goes to `sink` as one line.
pub struct Marker {
    stacks: Mutex<HashMap<ThreadId, Stack>>,
    slow: Duration,
    sink: Sink,
}

/// Guard of the calling thread's open part; dropping it ends the part.
#[must_use = "a part ends when its guard is dropped"]
pub struct Part<'a> {
    marker: &'a Marker,
    thread: ThreadId,
}

impl Marker {
    pub fn new(slow: Duration, sink: Sink) -> Self {
        Marker {
            stacks: Mutex::new(HashMap::new()),
            slow,
            sink,
        }
    }

    /// The process-wide marker: limit 5 s, lines go to stderr (the core log).
    pub fn global() -> &'static Marker {
        static GLOBAL: OnceLock<Marker> = OnceLock::new();
        GLOBAL.get_or_init(|| Marker::new(Duration::from_secs(5), Box::new(|line| eprintln!("{line}"))))
    }

    /// Opens a part named `name` on the calling thread.
    pub fn part(&self, name: &str) -> Part<'_> {
        let thread = thread::current().id();
        self.push(thread, name);
        Part { marker: self, thread }
    }

    /// Per thread with an open stack: its path and the time since its outermost part began.
    pub fn stand(&self) -> Vec<(String, Duration)> {
        let now = Instant::now();
        let stacks = self.lock();
        stacks
            .values()
            .filter_map(|s| {
                let first = s.first()?;
                let names: Vec<&str> = s.iter().map(|(n, _)| n.as_str()).collect();
                Some((names.join(" > "), now.duration_since(first.1)))
            })
            .collect()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<ThreadId, Stack>> {
        self.stacks.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, thread: ThreadId, name: &str) {
        self.lock()
            .entry(thread)
            .or_default()
            .push((name.to_string(), Instant::now()));
    }

    fn pop(&self, thread: ThreadId) {
        let ended = {
            let mut stacks = self.lock();
            let Some(stack) = stacks.get_mut(&thread) else {
                return;
            };
            let Some((name, start)) = stack.pop() else {
                return;
            };
            let mut names: Vec<&str> = stack.iter().map(|(n, _)| n.as_str()).collect();
            names.push(&name);
            let path = names.join(" > ");
            if stack.is_empty() {
                stacks.remove(&thread);
            }
            (path, start.elapsed())
        };
        if ended.1 > self.slow {
            let secs = ended.1.as_secs_f64();
            (self.sink)(format!("kapel serve: slow part {} took {secs:.1} s", ended.0));
        }
    }
}

impl Part<'_> {
    /// Ends the current part and starts the next one at the same level.
    pub fn next(&mut self, name: &str) {
        self.marker.pop(self.thread);
        self.marker.push(self.thread, name);
    }
}

impl Drop for Part<'_> {
    fn drop(&mut self) {
        self.marker.pop(self.thread);
    }
}

/// Opens a part on the global marker.
pub fn part(name: &str) -> Part<'static> {
    Marker::global().part(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn collecting(slow_ms: u64) -> (Marker, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let marker = Marker::new(
            Duration::from_millis(slow_ms),
            Box::new(move |l| sink.lock().unwrap().push(l)),
        );
        (marker, lines)
    }

    #[test]
    fn short_part_writes_nothing() {
        let (m, lines) = collecting(10_000);
        drop(m.part("a"));
        assert!(lines.lock().unwrap().is_empty());
        assert!(m.stand().is_empty());
    }

    #[test]
    fn slow_nested_part_names_the_path() {
        let (m, lines) = collecting(20);
        let outer = m.part("outer");
        {
            let _inner = m.part("inner");
            assert_eq!(m.stand()[0].0, "outer > inner");
            thread::sleep(Duration::from_millis(60));
        }
        let got = lines.lock().unwrap().clone();
        assert_eq!(got.len(), 1);
        assert!(got[0].starts_with("kapel serve: slow part outer > inner took 0."));
        assert!(got[0].ends_with(" s"));
        drop(outer);
    }

    #[test]
    fn next_ends_a_slow_first_part() {
        let (m, lines) = collecting(20);
        let mut p = m.part("one");
        thread::sleep(Duration::from_millis(60));
        p.next("two");
        assert_eq!(lines.lock().unwrap().len(), 1);
        assert!(lines.lock().unwrap()[0].contains("slow part one took"));
        assert_eq!(m.stand()[0].0, "two");
    }

    #[test]
    fn threads_keep_their_own_stacks() {
        let (m, lines) = collecting(10_000);
        let _a = m.part("main");
        thread::scope(|s| {
            s.spawn(|| {
                let _b = m.part("other");
                assert_eq!(m.stand().len(), 2);
            });
        });
        assert!(lines.lock().unwrap().is_empty());
        let stand = m.stand();
        assert_eq!(stand.len(), 1);
        assert_eq!(stand[0].0, "main");
    }
}
