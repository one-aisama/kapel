//! Watches the plan file of a served project, so that an edit is read without a restart (R-031, R-098).

use kapel_plan::{PlanError, PlanFile, parse_plan};
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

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

    /// The plan of the file when its content changed. A file that is gone or does not parse gives `None`,
    /// and its error is printed once.
    pub fn poll(&mut self) -> Option<PlanFile> {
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
        let parsed = parse_plan(&text);
        self.text = Some(text);
        parsed
            .map_err(|PlanError::Parse(e)| {
                eprintln!("kapel serve: the plan file {} does not parse: {e}", self.path.display());
            })
            .ok()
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
        assert_eq!(watch.poll().map(|p| p.wave), Some(12));
        assert!(watch.poll().is_none());
        fs::write(&path, "wave = [broken")?;
        assert!(watch.poll().is_none());
        fs::remove_file(&path)?;
        assert!(watch.poll().is_none());
        fs::write(&path, "wave = 3")?;
        assert_eq!(watch.poll().map(|p| p.wave), Some(3));
        fs::remove_file(&path)
    }
}
