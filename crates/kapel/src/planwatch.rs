//! Watches the plan file of a served project, so that an edit is read without a restart (R-031, R-098).

use kapel_plan::{PlanError, PlanFile, parse_plan};
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use crate::gatenotice::stable_hash;

/// A content of the plan file that does not parse.
#[derive(Debug)]
pub struct Broken {
    pub error: String,
    /// The same for the same content, across restarts.
    pub fingerprint: u64,
}

/// The path of the plan file and what was last read there.
pub struct PlanWatch {
    path: PathBuf,
    /// Modification time and length at the last read; `None` while the file cannot be read.
    stamp: Option<(SystemTime, u64)>,
    /// The content at the last read; `None` while the file cannot be read.
    text: Option<String>,
}

impl PlanWatch {
    /// Takes what the file holds now as already read.
    pub fn new(path: PathBuf) -> Self {
        let mut watch = Self {
            path,
            stamp: None,
            text: None,
        };
        if let Ok((stamp, text)) = watch.read() {
            (watch.stamp, watch.text) = (Some(stamp), Some(text));
        }
        watch
    }

    fn stamp(&self) -> std::io::Result<(SystemTime, u64)> {
        let meta = fs::metadata(&self.path)?;
        Ok((meta.modified()?, meta.len()))
    }

    fn read(&self) -> std::io::Result<((SystemTime, u64), String)> {
        // The stamp first: a write between the two is seen again at the next poll.
        Ok((self.stamp()?, fs::read_to_string(&self.path)?))
    }

    /// The plan of the file, or why it does not parse, when its content changed. A file that is gone gives
    /// `None`, and its error is printed once.
    pub fn poll(&mut self) -> Option<Result<PlanFile, Broken>> {
        if self.stamp.is_some() && self.stamp().ok() == self.stamp {
            return None;
        }
        let (stamp, text) = match self.read() {
            Ok(read) => read,
            Err(e) => {
                if self.text.take().is_some() {
                    eprintln!("kapel serve: the plan file {} is not read: {e}", self.path.display());
                }
                self.stamp = None;
                return None;
            }
        };
        self.stamp = Some(stamp);
        if self.text.as_ref() == Some(&text) {
            return None;
        }
        let parsed = parse_plan(&text).map_err(|PlanError::Parse(e)| {
            eprintln!("kapel serve: the plan file {} does not parse: {e}", self.path.display());
            Broken {
                error: e.to_string(),
                fingerprint: stable_hash(&text),
            }
        });
        self.text = Some(text);
        Some(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_changed_content_that_parses_is_given() -> std::io::Result<()> {
        let path = std::env::temp_dir().join(format!("kapel-planwatch-{}.toml", std::process::id()));
        fs::write(&path, "wave = 1")?;
        let mut watch = PlanWatch::new(path.clone());
        assert!(watch.poll().is_none());
        fs::write(&path, "wave = 12")?;
        assert_eq!(watch.poll().and_then(Result::ok).map(|p| p.wave), Some(12));
        assert!(watch.poll().is_none());
        fs::write(&path, "wave = [broken")?;
        assert!(matches!(watch.poll(), Some(Err(_))));
        fs::remove_file(&path)?;
        assert!(watch.poll().is_none());
        fs::write(&path, "wave = 3")?;
        assert_eq!(watch.poll().and_then(Result::ok).map(|p| p.wave), Some(3));
        fs::remove_file(&path)
    }
}
