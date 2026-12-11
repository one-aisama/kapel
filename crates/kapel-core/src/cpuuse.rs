//! Process processor time: user plus system time of the whole process, read on Linux (R-010).

use std::time::Duration;

/// Clock ticks per second of the times in `/proc/self/stat`.
const TICKS_PER_SECOND: u64 = 100;

/// User plus system time of the whole process; `None` off Linux or when the file cannot be read.
pub fn process_cpu() -> Option<Duration> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    parse_stat(&std::fs::read_to_string("/proc/self/stat").ok()?)
}

/// Fields 14 and 15 (user and system ticks), counted after the last `)` that closes the command name.
fn parse_stat(text: &str) -> Option<Duration> {
    let rest = &text[text.rfind(')')? + 1..];
    let mut fields = rest.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    let ticks = user.checked_add(system)?;
    Some(Duration::from_millis(ticks.checked_mul(1000 / TICKS_PER_SECOND)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_line_gives_known_duration() {
        let line = "42 (we ird) x) S 1 2 3 4 5 6 7 8 9 10 250 50 0 0 20";
        assert_eq!(parse_stat(line), Some(Duration::from_secs(3)));
    }

    #[test]
    fn short_line_gives_none() {
        assert_eq!(parse_stat("42 (a) S 1 2 3"), None);
        assert_eq!(parse_stat("no parenthesis"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn process_cpu_does_not_go_down() {
        let first = process_cpu();
        assert!(first.is_some());
        let start = std::time::Instant::now();
        let mut n = 0u64;
        while start.elapsed() < Duration::from_millis(30) {
            n = std::hint::black_box(n.wrapping_add(1));
        }
        assert!(process_cpu() >= first);
    }
}
