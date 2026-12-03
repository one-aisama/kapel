//! The verdict file of a unit, written by the program with the tip fingerprint (R-057).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use kapel_gate::mark::Fingerprint;
use kapel_gate::review::Verdict;
use serde_json::{Value, json};

/// Inside `.git`: git never lists it and no agent writes there.
fn verdict_path(repo: &Path, unit: &str) -> PathBuf {
    repo.join(".git/kapel/verdicts").join(format!("{unit}.json"))
}

/// Replaces the unit's verdict file atomically.
pub fn write(repo: &Path, unit: &str, commit: &str, verdict: &Verdict) -> io::Result<()> {
    // A missing `.git` is a fault, never a folder to make up.
    if !repo.join(".git").is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no .git folder in the repository",
        ));
    }
    let path = verdict_path(repo, unit);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let data = json!({
        "unit": unit,
        "commit": commit,
        "fingerprint": verdict.fingerprint().as_str(),
        "accepted": verdict.accepted(),
        "text": verdict.text(),
    });
    let part = path.with_extension("json.part");
    fs::write(&part, data.to_string())?;
    fs::rename(part, path)
}

/// Whether the unit's verdict file was written for this fingerprint; a missing or unreadable file is not current.
pub fn is_current(repo: &Path, unit: &str, tip: &Fingerprint) -> bool {
    let Ok(text) = fs::read_to_string(verdict_path(repo, unit)) else {
        return false;
    };
    serde_json::from_str::<Value>(&text).is_ok_and(|data| data["fingerprint"] == tip.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_gate::review::ReviewerFacts;
    use std::error::Error;

    #[test]
    fn a_written_verdict_is_current_until_the_tip_changes() -> Result<(), Box<dyn Error>> {
        let repo = TestDir::new("kapel-verdictfile", "tip")?;
        let facts = ReviewerFacts {
            reviewer_session: "2".to_owned(),
            executor_session: "1".to_owned(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let tip = Fingerprint::of("c1", "env-1");
        let verdict = Verdict::record(&facts, tip.clone(), true, "fine").map_err(|e| format!("{e:?}"))?;
        assert!(write(&repo, "U-1", "c1", &verdict).is_err());
        assert!(!is_current(&repo, "U-1", &tip));
        fs::create_dir(repo.join(".git"))?;
        write(&repo, "U-1", "c1", &verdict)?;
        let data: Value = serde_json::from_str(&fs::read_to_string(verdict_path(&repo, "U-1"))?)?;
        let expected =
            json!({"unit": "U-1", "commit": "c1", "fingerprint": tip.as_str(), "accepted": true, "text": "fine"});
        assert_eq!(data, expected);
        assert!(is_current(&repo, "U-1", &tip));
        assert!(!is_current(&repo, "U-1", &Fingerprint::of("c2", "env-1")));
        Ok(())
    }
}
