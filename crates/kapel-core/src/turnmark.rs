//! Part marker: a part of a turn longer than the slow limit is reported with its path and duration (R-010).

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

type Sink = Box<dyn Fn(String) + Send + Sync>;
type Stack = Vec<Open>;

/// Most inner parts an open part keeps; the smallest by own time go first.
const KEEP: usize = 64;

/// An open part: its start, the time of its direct inner parts, and the parts that ended inside it.
struct Open {
    name: String,
    start: Instant,
    kids: Duration,
    inner: Vec<(String, Duration)>,
}

/// Open parts per thread; a part ending after longer than `slow` goes to `sink` as one line.
pub struct Marker {
    stacks: Mutex<HashMap<ThreadId, Stack>>,
    turns: Mutex<HashSet<ThreadId>>,
    sums: Mutex<HashMap<String, Duration>>,
    journal: Mutex<Option<(u64, Instant)>>,
    slow: Duration,
    sink: Sink,
    clock: fn() -> Instant,
}

/// The start of the current minute and the process cpu at that start; empty until the first check.
#[derive(Default)]
pub struct MinuteState {
    start: Option<Instant>,
    cpu: Option<Duration>,
}

/// Guard of the calling thread's open part; dropping it ends the part.
#[must_use = "a part ends when its guard is dropped"]
pub struct Part<'a> {
    marker: &'a Marker,
    thread: ThreadId,
    turn: bool,
}

impl Marker {
    pub fn new(slow: Duration, sink: Sink) -> Self {
        Marker {
            stacks: Mutex::new(HashMap::new()),
            turns: Mutex::new(HashSet::new()),
            sums: Mutex::new(HashMap::new()),
            journal: Mutex::new(None),
            slow,
            sink,
            clock: Instant::now,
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
        Part {
            marker: self,
            thread,
            turn: false,
        }
    }

    /// Opens the outermost part of a serve turn and records the thread as a turn thread.
    pub fn turn(&self, name: &str) -> Part<'_> {
        let mut part = self.part(name);
        part.turn = true;
        self.turns.lock().unwrap_or_else(|e| e.into_inner()).insert(part.thread);
        part
    }

    /// Reports each turn older than `limit` with its path, unless `last` is less than `limit` old.
    pub fn watch_once(&self, now: Instant, limit: Duration, last: &mut Option<Instant>) {
        if last.is_some_and(|l| now.duration_since(l) < limit) {
            return;
        }
        let turns = self.turns.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let old: Vec<(String, Duration)> = {
            let stacks = self.lock();
            let open = stacks.iter().filter(|(t, _)| turns.contains(t));
            open.filter_map(|(_, s)| {
                let age = now.saturating_duration_since(s.first()?.start);
                let names: Vec<&str> = s.iter().map(|o| o.name.as_str()).collect();
                (age > limit).then(|| (names.join(" > "), age))
            })
            .collect()
        };
        for (path, age) in old {
            let secs = age.as_secs();
            (self.sink)(format!(
                "kapel serve: the turn has not ended after {secs} s, it stands in {path}"
            ));
            *last = Some(now);
        }
    }

    /// Starts one detached thread that calls `watch_once` every `interval`.
    pub fn spawn_watchdog(&'static self, interval: Duration, limit: Duration) {
        let run = move || {
            let mut last = None;
            let mut minute = MinuteState::default();
            loop {
                thread::sleep(interval);
                self.watch_once(Instant::now(), limit, &mut last);
                self.minute_check(Instant::now(), crate::cpuuse::process_cpu(), &mut minute);
            }
        };
        let _ = thread::Builder::new().name("turn-watchdog".into()).spawn(run);
    }

    /// Remembers the last journal seq seen and the time it last changed.
    pub fn note_journal(&self, seq: u64, now: Instant) {
        let mut seen = self.journal.lock().unwrap_or_else(|e| e.into_inner());
        if seen.is_none_or(|(last, _)| last != seq) {
            *seen = Some((seq, now));
        }
    }

    /// Once per 60 s: a quiet journal and more than 30 s of cpu in the minute write the largest parts as one line.
    /// Every minute clears the sums; a cpu of None never writes.
    pub fn minute_check(&self, now: Instant, cpu: Option<Duration>, state: &mut MinuteState) {
        let minute = Duration::from_secs(60);
        let Some(start) = state.start else {
            *state = MinuteState { start: Some(now), cpu };
            return;
        };
        let span = now.saturating_duration_since(start);
        if span < minute {
            return;
        }
        let sums = self.take_sums(5);
        let seen = *self.journal.lock().unwrap_or_else(|e| e.into_inner());
        let quiet = seen.is_none_or(|(_, at)| now.saturating_duration_since(at) >= minute);
        let busy = matches!((state.cpu, cpu), (Some(a), Some(b)) if b.saturating_sub(a) > minute / 2);
        if let Some(line) = sums_line(&sums, span).filter(|_| quiet && busy) {
            (self.sink)(line);
        }
        *state = MinuteState { start: Some(now), cpu };
    }

    /// Per thread with an open stack: its path and the time since its outermost part began.
    pub fn stand(&self) -> Vec<(String, Duration)> {
        let now = (self.clock)();
        let stacks = self.lock();
        stacks
            .values()
            .filter_map(|s| {
                let first = s.first()?;
                let names: Vec<&str> = s.iter().map(|o| o.name.as_str()).collect();
                Some((names.join(" > "), now.duration_since(first.start)))
            })
            .collect()
    }

    /// Like `stand`, but only the calling thread's open stack; empty when it has none.
    pub fn stand_here(&self) -> Vec<(String, Duration)> {
        let now = (self.clock)();
        let stacks = self.lock();
        let Some(s) = stacks.get(&thread::current().id()) else {
            return Vec::new();
        };
        let Some(first) = s.first() else {
            return Vec::new();
        };
        let names: Vec<&str> = s.iter().map(|o| o.name.as_str()).collect();
        vec![(names.join(" > "), now.duration_since(first.start))]
    }

    /// The largest `top` parts by own time summed over all parts that ended, largest first; clears the sums.
    pub fn take_sums(&self, top: usize) -> Vec<(String, Duration)> {
        let mut all: Vec<(String, Duration)> = self.sums.lock().unwrap_or_else(|e| e.into_inner()).drain().collect();
        all.sort_by_key(|(_, d)| std::cmp::Reverse(*d));
        all.truncate(top);
        all
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<ThreadId, Stack>> {
        self.stacks.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, thread: ThreadId, name: &str) {
        self.lock().entry(thread).or_default().push(Open {
            name: name.to_string(),
            start: (self.clock)(),
            kids: Duration::ZERO,
            inner: Vec::new(),
        });
    }

    fn pop(&self, thread: ThreadId) {
        let (path, took, own, top) = {
            let mut stacks = self.lock();
            let Some(stack) = stacks.get_mut(&thread) else {
                return;
            };
            let Some(mut open) = stack.pop() else {
                return;
            };
            let mut names: Vec<&str> = stack.iter().map(|o| o.name.as_str()).collect();
            names.push(&open.name);
            let path = names.join(" > ");
            let took = (self.clock)().saturating_duration_since(open.start);
            let own = took.saturating_sub(open.kids);
            let mut top = Vec::new();
            if let Some(parent) = stack.last_mut() {
                parent.kids += took;
                parent.inner.append(&mut open.inner);
                parent.inner.push((path.clone(), own));
                parent.inner.sort_by_key(|(_, d)| std::cmp::Reverse(*d));
                parent.inner.truncate(KEEP);
            } else {
                stacks.remove(&thread);
                top = open.inner;
            }
            (path, took, own, top)
        };
        *self
            .sums
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(path.clone())
            .or_default() += own;
        if took > self.slow {
            let secs = took.as_secs_f64();
            (self.sink)(format!("kapel serve: slow part {path} took {secs:.1} s"));
            if !top.is_empty() {
                let named: Vec<String> = top
                    .iter()
                    .take(5)
                    .map(|(p, d)| format!("{p} {:.1} s", d.as_secs_f64()))
                    .collect();
                (self.sink)(format!("kapel serve: {path} {secs:.1} s: {}", named.join(", ")));
            }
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
        if self.turn {
            self.marker
                .turns
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.thread);
        }
    }
}

/// The line that names the largest parts of a busy core with a quiet journal; None for an empty list.
pub fn sums_line(sums: &[(String, Duration)], span: Duration) -> Option<String> {
    if sums.is_empty() {
        return None;
    }
    let named: Vec<String> = sums
        .iter()
        .map(|(p, d)| format!("{p} {:.1} s", d.as_secs_f64()))
        .collect();
    Some(format!(
        "kapel serve: busy with a quiet journal, the largest parts over the last {:.1} s: {}",
        span.as_secs_f64(),
        named.join(", ")
    ))
}

/// Opens a part on the global marker.
pub fn part(name: &str) -> Part<'static> {
    Marker::global().part(name)
}

/// Opens a turn on the global marker.
pub fn turn(name: &str) -> Part<'static> {
    Marker::global().turn(name)
}

/// Starts the global watchdog once: poll 1 s, limit 60 s.
pub fn start_watchdog() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| Marker::global().spawn_watchdog(Duration::from_secs(1), Duration::from_secs(60)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::Arc;

    thread_local! {
        static PASSED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    }

    /// Stands still on each thread until that thread calls `pass`.
    fn test_clock() -> Instant {
        static START: OnceLock<Instant> = OnceLock::new();
        *START.get_or_init(Instant::now) + PASSED.get()
    }

    fn pass(ms: u64) {
        PASSED.set(PASSED.get() + Duration::from_millis(ms));
    }

    fn collecting(slow_ms: u64) -> (Marker, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let mut marker = Marker::new(
            Duration::from_millis(slow_ms),
            Box::new(move |l| sink.lock().unwrap().push(l)),
        );
        marker.clock = test_clock;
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
        let _outer = m.part("outer");
        {
            let _inner = m.part("inner");
            assert_eq!(m.stand()[0].0, "outer > inner");
            pass(60);
        }
        let got = lines.lock().unwrap().clone();
        assert_eq!(got.len(), 1);
        assert!(got[0].starts_with("kapel serve: slow part outer > inner took 0."));
    }

    #[test]
    fn next_ends_a_slow_first_part() {
        let (m, lines) = collecting(20);
        let mut p = m.part("one");
        pass(60);
        p.next("two");
        assert_eq!(lines.lock().unwrap().len(), 1);
        assert!(lines.lock().unwrap()[0].contains("slow part one took"));
        assert_eq!(m.stand()[0].0, "two");
    }

    #[test]
    fn threads_keep_their_own_stacks() {
        let (m, _) = collecting(10_000);
        let _a = m.part("main");
        thread::scope(|s| {
            s.spawn(|| {
                let _b = m.part("other");
                assert_eq!(m.stand().len(), 2);
            });
        });
        let stand = m.stand();
        assert_eq!(stand.len(), 1);
        assert_eq!(stand[0].0, "main");
    }

    #[test]
    fn stand_here_shows_only_the_calling_threads_part() {
        let (m, _) = collecting(10_000);
        assert!(m.stand_here().is_empty());
        let a = m.part("mine");
        thread::scope(|s| {
            s.spawn(|| {
                let _b = m.part("other");
                assert_eq!(m.stand_here()[0].0, "other");
            });
        });
        let here = m.stand_here();
        assert_eq!(here.len(), 1);
        assert_eq!(here[0].0, "mine");
        drop(a);
        assert!(m.stand_here().is_empty());
        let _held = m.part("held");
        thread::scope(|s| {
            s.spawn(|| assert!(m.stand_here().is_empty()));
        });
    }

    #[test]
    fn watchdog_names_the_part_of_a_long_turn() {
        let (mut m, lines) = collecting(10_000);
        m.clock = Instant::now;
        let m: &'static Marker = Box::leak(Box::new(m));
        m.spawn_watchdog(Duration::from_millis(20), Duration::from_millis(100));
        {
            let _turn = m.turn("turn");
            let _s = m.part("sleepy");
            thread::sleep(Duration::from_millis(350));
        }
        let n = lines.lock().unwrap().len();
        assert!(n >= 2, "{n} reports");
        assert!(
            lines
                .lock()
                .unwrap()
                .iter()
                .all(|l| l.ends_with("it stands in turn > sleepy"))
        );
        thread::sleep(Duration::from_millis(250));
        assert_eq!(lines.lock().unwrap().len(), n);
        drop(m.turn("fast"));
        thread::sleep(Duration::from_millis(250));
        assert_eq!(lines.lock().unwrap().len(), n);
    }

    fn timed_part(m: &Marker, name: &str, ms: u64) {
        let _p = m.part(name);
        pass(ms);
    }

    #[test]
    fn slow_outer_part_names_its_largest_inner_parts() {
        let (m, lines) = collecting(20);
        {
            let _outer = m.part("outer");
            timed_part(&m, "a", 30);
            timed_part(&m, "b", 90);
            timed_part(&m, "c", 60);
        }
        let got = lines.lock().unwrap().clone();
        let second = &got[got.len() - 1];
        assert!(second.starts_with("kapel serve: outer 0."), "{second}");
        let at = |p: &str| second.find(p).unwrap_or(usize::MAX);
        assert!(at("outer > b ") < at("outer > c "));
        assert!(at("outer > c ") < at("outer > a "));
    }

    #[test]
    fn inner_parts_are_ranked_by_own_time() {
        let (m, lines) = collecting(20);
        {
            let _outer = m.part("outer");
            {
                let _wrap = m.part("wrap");
                timed_part(&m, "deep", 120);
            }
            timed_part(&m, "flat", 60);
        }
        let got = lines.lock().unwrap().clone();
        let second = &got[got.len() - 1];
        let at = |p: &str| second.find(p).unwrap_or(usize::MAX);
        assert!(at("outer > wrap > deep ") < at("outer > flat "));
        assert!(at("outer > flat ") < at("outer > wrap 0."));
    }

    #[test]
    fn outer_part_without_inner_parts_writes_one_line() {
        let (m, lines) = collecting(20);
        timed_part(&m, "outer", 60);
        assert_eq!(lines.lock().unwrap().len(), 1);
    }

    #[test]
    fn fast_outer_part_with_inner_parts_writes_nothing() {
        let (m, lines) = collecting(10_000);
        {
            let _outer = m.part("outer");
            timed_part(&m, "a", 5);
        }
        assert!(lines.lock().unwrap().is_empty());
    }

    #[test]
    fn sums_add_up_every_part_and_take_clears() {
        let (m, lines) = collecting(10_000);
        for _ in 0..3 {
            timed_part(&m, "big", 30);
            timed_part(&m, "small", 10);
        }
        assert!(lines.lock().unwrap().is_empty());
        let top = m.take_sums(1);
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].0, "big");
        assert!(top[0].1 >= Duration::from_millis(90));
        assert!(m.take_sums(5).is_empty());
        timed_part(&m, "small", 10);
        timed_part(&m, "small", 10);
        let all = m.take_sums(5);
        assert_eq!(all.len(), 1);
        assert!(all[0].1 >= Duration::from_millis(20));
    }

    #[test]
    fn sums_line_names_parts_or_is_none() {
        let sums = vec![
            ("a > b".to_string(), Duration::from_millis(2300)),
            ("c".to_string(), Duration::from_millis(400)),
        ];
        assert_eq!(
            sums_line(&sums, Duration::from_secs(30)).as_deref(),
            Some(
                "kapel serve: busy with a quiet journal, the largest parts over the last 30.0 s: a > b 2.3 s, c 0.4 s"
            )
        );
        assert_eq!(sums_line(&[], Duration::from_secs(30)), None);
    }

    fn minute(change: Option<u64>, cpu_s: Option<u64>) -> (Marker, Arc<Mutex<Vec<String>>>, MinuteState, Instant) {
        let (m, lines) = collecting(10_000);
        let (t0, mut state) = (Instant::now(), MinuteState::default());
        m.note_journal(1, t0);
        m.minute_check(t0, Some(Duration::from_secs(100)), &mut state);
        for i in 0..7 {
            m.sums
                .lock()
                .unwrap()
                .insert(format!("p{i}"), Duration::from_secs(i + 1));
        }
        if let Some(at) = change {
            m.note_journal(2, t0 + Duration::from_secs(at));
        }
        let cpu = cpu_s.map(|s| Duration::from_secs(100 + s));
        m.minute_check(t0 + Duration::from_secs(60), cpu, &mut state);
        (m, lines, state, t0)
    }

    #[test]
    fn quiet_busy_minute_names_five_largest_and_clears() {
        let (m, lines, mut state, t0) = minute(None, Some(40));
        let got = lines.lock().unwrap().clone();
        assert_eq!(got.len(), 1);
        assert!(got[0].contains("p6 7.0 s, p5 6.0 s, p4 5.0 s, p3 4.0 s, p2 3.0 s"));
        assert!(!got[0].contains("p1"));
        assert!(m.take_sums(5).is_empty());
        m.minute_check(t0 + Duration::from_secs(90), Some(Duration::from_secs(200)), &mut state);
        m.minute_check(
            t0 + Duration::from_secs(120),
            Some(Duration::from_secs(200)),
            &mut state,
        );
        assert_eq!(lines.lock().unwrap().len(), 1);
    }

    #[test]
    fn no_line_for_low_cpu_changed_journal_or_unreadable_cpu() {
        for (change, cpu) in [(None, Some(10)), (Some(30), Some(40)), (None, None)] {
            let (m, lines, _, _) = minute(change, cpu);
            assert!(lines.lock().unwrap().is_empty());
            assert!(m.take_sums(5).is_empty());
        }
    }
}
