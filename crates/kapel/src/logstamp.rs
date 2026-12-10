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

/// Replaces stderr by a pipe whose reader thread writes every line, stamped, to the file stderr was.
#[cfg(unix)]
pub fn install() -> io::Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let log = std::fs::File::from(rustix::io::dup(io::stderr())?);
    let (reader, writer) = io::pipe()?;
    rustix::stdio::dup2_stderr(&writer)?;
    std::thread::spawn(move || {
        let clock = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        };
        // The log is the only place left to report to.
        drop(stamp(io::BufReader::new(reader), log, clock));
    });
    Ok(())
}

/// Other systems keep their stderr as it is.
#[cfg(not(unix))]
pub fn install() -> io::Result<()> {
    Ok(())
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
