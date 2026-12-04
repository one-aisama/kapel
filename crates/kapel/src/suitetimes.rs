//! The times of tests, kept in the units folder and fed by the parts of a listed suite (R-071).

#![allow(dead_code, reason = "the split of a suite into parts calls this in a later unit")]

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

/// In the units folder: a line per test, its name and seconds.
const TIMES: &str = "suite.times";

/// In the gate folder: a line per green part, its milliseconds and test names.
pub(crate) const DURATIONS: &str = ".kapel-suite.durations";

/// The estimate of a test never timed.
const UNTIMED_SECS: u64 = 10;

/// Held from the read of the times file to its replacement, so no fold of this process is lost.
static FOLD: Mutex<()> = Mutex::new(());

/// The times kept in the units folder `units`; empty while there is no file yet.
pub(crate) fn read_times(units: &Path) -> Result<BTreeMap<String, u64>, String> {
    let text = match fs::read_to_string(units.join(TIMES)) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("the times file cannot be read: {error}")),
    };
    let line = |line: &str| {
        let (name, secs) = line.split_once(' ')?;
        Some((name.to_owned(), secs.parse().ok()?))
    };
    Ok(text.lines().filter_map(line).collect())
}

/// The seconds the test `name` is expected to take.
pub(crate) fn estimate(times: &BTreeMap<String, u64>, name: &str) -> u64 {
    times.get(name).copied().unwrap_or(UNTIMED_SECS)
}

/// Folds the durations file of the gate folder `folder` into the times file of `units`: the time of
/// a part is shared equally by its tests. A gate without a green part has no durations file.
pub(crate) fn fold_durations(folder: &Path, units: &Path) -> Result<(), String> {
    let file = folder.join(DURATIONS);
    match file.symlink_metadata() {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        // A link the commit or a test put there could lead anywhere.
        Ok(found) if found.is_file() => {}
        _ => return Err("the durations file is not a regular file".to_owned()),
    }
    let text = fs::read_to_string(&file).map_err(|error| format!("the durations cannot be read: {error}"))?;
    // The lock guards no data of its own, so a panic elsewhere leaves nothing to distrust.
    let _held = FOLD.lock().unwrap_or_else(PoisonError::into_inner);
    let mut times = read_times(units)?;
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(Ok(millis)) = words.next().map(str::parse::<u64>) else {
            continue;
        };
        let names: Vec<&str> = words.collect();
        // A line without names shares its time with nobody.
        let share = millis.div_ceil(1000 * names.len().max(1) as u64).max(1);
        times.extend(names.iter().map(|name| ((*name).to_owned(), share)));
    }
    let lines: String = times.iter().map(|(name, secs)| format!("{name} {secs}\n")).collect();
    replace_times(units, &lines).map_err(|error| format!("the times file cannot be written: {error}"))
}

/// Replaces the times file whole: a crash leaves either the old file or the new one.
fn replace_times(units: &Path, lines: &str) -> io::Result<()> {
    // Named by the process, so another process folding here does not write into it.
    let part = units.join(format!("{TIMES}.{}.part", std::process::id()));
    let mut file = File::create(&part)?;
    file.write_all(lines.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(part, units.join(TIMES))
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn folded_parts_are_read_back_and_an_untimed_test_counts_ten_seconds() -> io::Result<()> {
        let folder = TestDir::new("kapel-suitetimes", "fold")?;
        assert_eq!(read_times(&folder), Ok(BTreeMap::new()));
        assert_eq!(fold_durations(&folder, &folder), Ok(()));
        fs::write(folder.join(DURATIONS), "9001 a b c\n0 d\n")?;
        assert_eq!(fold_durations(&folder, &folder), Ok(()));
        // A later fold replaces what it timed again and keeps the rest.
        fs::write(folder.join(DURATIONS), "20000 a\n")?;
        assert_eq!(fold_durations(&folder, &folder), Ok(()));
        let times = read_times(&folder).map_err(io::Error::other)?;
        let found = ["a", "b", "c", "d", "new"].map(|name| estimate(&times, name));
        assert_eq!(found, [20, 4, 4, 1, 10]);
        Ok(())
    }

    #[test]
    fn folds_from_two_threads_keep_both() -> io::Result<()> {
        let units = TestDir::new("kapel-suitetimes", "threads")?;
        let gates = ["left", "right"].map(|gate| (gate, units.join(gate)));
        for (_, folder) in &gates {
            fs::create_dir(folder)?;
        }
        let fold = |gate: &str, folder: &Path| -> io::Result<()> {
            for round in 0..50 {
                fs::write(folder.join(DURATIONS), format!("1000 {gate}{round}\n"))?;
                fold_durations(folder, &units).map_err(io::Error::other)?;
            }
            Ok(())
        };
        thread::scope(|scope| {
            let running = gates
                .each_ref()
                .map(|(gate, folder)| scope.spawn(move || fold(gate, folder)));
            running.into_iter().try_for_each(|thread| {
                let ended = thread.join().map_err(|_| io::Error::other("a fold panicked"));
                ended.and_then(|folded| folded)
            })
        })?;
        let times = read_times(&units).map_err(io::Error::other)?;
        assert_eq!(times.len(), 100);
        // Nothing but the two gate folders and the times file stays behind.
        assert_eq!(fs::read_dir(&*units)?.count(), 3);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_link_at_the_durations_file_is_refused() -> io::Result<()> {
        let folder = TestDir::new("kapel-suitetimes", "link")?;
        fs::write(folder.join("other"), "1000 a\n")?;
        std::os::unix::fs::symlink(folder.join("other"), folder.join(DURATIONS))?;
        let error = fold_durations(&folder, &folder).err().unwrap_or_default();
        assert!(error.contains("not a regular file"), "{error}");
        assert_eq!(read_times(&folder), Ok(BTreeMap::new()));
        Ok(())
    }
}
