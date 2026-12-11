//! Puts the UTC time at the start of every line the core writes to its log (R-116).

use std::io::{self, BufRead, Write};

/// The time as `YYYY-MM-DDTHH:MM:SSZ` for `secs` since the Unix epoch.
fn utc(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Civil date from the day count (proleptic Gregorian, era of 400 years).
    let z = days + 719_468;
    let (era, day_of_era) = (z / 146_097, z % 146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3_600, rest % 3_600 / 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Copies `reader` to `writer` line by line, each line after the time `clock` gives (seconds since the
/// epoch); an unfinished last line is written with its newline. Stops at the end of `reader`.
pub fn stamp(mut reader: impl BufRead, mut writer: impl Write, clock: impl Fn() -> u64) -> io::Result<()> {
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        if line.last() != Some(&b'\n') {
            line.push(b'\n');
        }
        write!(writer, "{} ", utc(clock()))?;
        writer.write_all(&line)?;
        writer.flush()?;
        line.clear();
    }
    Ok(())
}

/// The stamping of stderr; `finish` or the drop gives stderr back and lets the last lines reach the file.
#[cfg(unix)]
pub struct Stamped(std::os::fd::OwnedFd, std::thread::JoinHandle<()>);

/// Other systems keep their stderr as it is.
#[cfg(not(unix))]
pub struct Stamped;

/// Replaces stderr by a pipe whose reader thread writes every line, stamped, to the file stderr was.
#[cfg(unix)]
pub fn install() -> io::Result<Stamped> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let original = rustix::io::fcntl_dupfd_cloexec(io::stderr(), 0)?;
    let log = std::fs::File::from(rustix::io::fcntl_dupfd_cloexec(&original, 0)?);
    let (reader, writer) = io::pipe()?;
    rustix::stdio::dup2_stderr(&writer)?;
    let thread = std::thread::spawn(move || {
        let clock = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        };
        // The log is the only place left to report to.
        drop(stamp(io::BufReader::new(reader), log, clock));
    });
    Ok(Stamped(original, thread))
}

/// Other systems keep their stderr as it is.
#[cfg(not(unix))]
pub fn install() -> io::Result<Stamped> {
    Ok(Stamped)
}

impl Stamped {
    /// Puts the original stderr back and drains the pipe now; the drop does the same on a panic.
    pub fn finish(self) {
        drop(self);
    }
}

impl Drop for Stamped {
    /// Puts the original stderr back and waits (at most 2 s) until the pipe is read to its end.
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            rustix::stdio::dup2_stderr(&self.0).ok();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !self.1.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_gets_the_time_of_the_clock() -> io::Result<()> {
        let mut out = Vec::new();
        stamp(io::Cursor::new("one\ntwo\n"), &mut out, || 1_700_000_000)?;
        let want = "2023-11-14T22:13:20Z one\n2023-11-14T22:13:20Z two\n";
        assert_eq!(String::from_utf8_lossy(&out), want);
        Ok(())
    }

    #[test]
    fn an_unfinished_last_line_is_flushed() -> io::Result<()> {
        let mut out = Vec::new();
        stamp(io::Cursor::new("one\ntail"), &mut out, || 0)?;
        assert_eq!(
            String::from_utf8_lossy(&out),
            "1970-01-01T00:00:00Z one\n1970-01-01T00:00:00Z tail\n"
        );
        Ok(())
    }
}
