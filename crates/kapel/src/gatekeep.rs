//! Removes the gate folders kept for red runs once a day has passed since their last change.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

const KEPT: Duration = Duration::from_secs(24 * 3600);

/// Removes every real folder `gate-*` of `units` last changed more than 24 hours before `now`; links and other
/// names stay. The age is the guard: a running gate keeps changing its folder. Problems go to stderr.
pub fn clean_kept_gates(units: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(units) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let named = entry.file_name().to_string_lossy().starts_with("gate-");
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let old = meta
            .modified()
            .ok()
            .and_then(|changed| now.duration_since(changed).ok())
            .is_some_and(|age| age > KEPT);
        if named
            && meta.is_dir()
            && old
            && let Err(error) = fs::remove_dir_all(&path)
        {
            eprintln!("kapel serve: removing {}: {error}", path.display());
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn folder(units: &Path, name: &str, age_hours: u64, now: SystemTime) -> std::io::Result<()> {
        let dir = units.join(name);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("file"), "x")?;
        fs::File::open(&dir)?.set_modified(now - Duration::from_secs(age_hours * 3600))
    }

    #[test]
    fn old_gate_folders_go_and_the_rest_stays() {
        let units = std::env::temp_dir().join(format!("kapel-gatekeep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&units);
        let now = SystemTime::now();
        folder(&units, "gate-old", 25, now).unwrap();
        folder(&units, "gate-young", 23, now).unwrap();
        folder(&units, "U-1-old", 48, now).unwrap();
        folder(&units, "target", 48, now).unwrap();
        std::os::unix::fs::symlink(units.join("target"), units.join("gate-link")).unwrap();
        clean_kept_gates(&units, now);
        assert!(!units.join("gate-old").exists());
        for kept in ["gate-young", "U-1-old", "target"] {
            assert!(units.join(kept).is_dir(), "{kept}");
        }
        assert!(units.join("gate-link").is_symlink());
        fs::remove_dir_all(&units).unwrap();
    }
}
