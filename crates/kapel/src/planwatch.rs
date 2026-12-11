//! Watches the plan file of a served project, so that an edit is read without a restart (R-031, R-098).

use kapel_plan::{PlanError, PlanFile, parse_plan};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::gatenotice::stable_hash;
use crate::remoteclone::RemoteRepo;
use crate::remotefile;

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
    /// Set for the plan file of an ssh device.
    device: Option<Device>,
    /// The time the device interval is counted by; tests set it, `None` is the real clock.
    pub clock: Option<Instant>,
}

/// The plan file on an ssh device and when it was asked last.
struct Device {
    remote: Arc<RemoteRepo>,
    path: String,
    every: Duration,
    asked: Option<Instant>,
    /// Why the last ask gave no text; `None` after a good read. A line is printed when it changes.
    unread: Option<String>,
}

impl PlanWatch {
    /// Takes what the file holds now as already read.
    pub fn new(path: PathBuf) -> Self {
        let mut watch = Self {
            path,
            stamp: None,
            text: None,
            device: None,
            clock: None,
        };
        if let Ok((stamp, text)) = watch.read() {
            (watch.stamp, watch.text) = (Some(stamp), Some(text));
        }
        watch
    }

    /// Watches the plan file `path` on a device, asking it at most once in `every`; nothing is read yet.
    pub fn device(remote: Arc<RemoteRepo>, path: String, every: Duration) -> Self {
        let device = Device {
            remote,
            path,
            every,
            asked: None,
            unread: None,
        };
        Self {
            path: PathBuf::new(),
            stamp: None,
            text: None,
            device: Some(device),
            clock: None,
        }
    }

    fn poll_device(&mut self) -> Option<Result<PlanFile, Broken>> {
        let now = self.clock.unwrap_or_else(Instant::now);
        let device = self.device.as_mut()?;
        if device
            .asked
            .is_some_and(|at| now.saturating_duration_since(at) < device.every)
        {
            return None;
        }
        device.asked = Some(now);
        let read = match remotefile::get(&device.remote, &device.path) {
            Ok(Some(bytes)) => String::from_utf8(bytes).map_err(|_| "the file is not text".to_string()),
            Ok(None) => Err("the file is missing".to_string()),
            Err(e) => Err(e),
        };
        let name = device.path.clone();
        let text = match read {
            Ok(text) => text,
            Err(e) => {
                if device.unread.as_ref() != Some(&e) {
                    eprintln!("kapel serve: the plan file {name} is not read: {e}");
                    device.unread = Some(e);
                }
                self.text = None;
                return None;
            }
        };
        device.unread = None;
        if self.text.as_ref() == Some(&text) {
            return None;
        }
        let parsed = judge(&text, &name);
        self.text = Some(text);
        Some(parsed)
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
        if self.device.is_some() {
            return self.poll_device();
        }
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
        let parsed = judge(&text, &self.path.display().to_string());
        self.text = Some(text);
        Some(parsed)
    }
}

/// The plan of `text`; a content that does not parse is reported once by its caller's change.
fn judge(text: &str, name: &str) -> Result<PlanFile, Broken> {
    parse_plan(text).map_err(|PlanError::Parse(e)| {
        eprintln!("kapel serve: the plan file {name} does not parse: {e}");
        Broken {
            error: e.to_string(),
            fingerprint: stable_hash(text),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_changed_content_that_parses_is_given() -> std::io::Result<()> {
        let dir = kapel_model::testdir::TestDir::new("planwatch")?;
        let path = dir.join("plan.toml");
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

    #[cfg(unix)]
    mod device {
        use super::*;
        use crate::remoteclone::tests::Fixture;

        #[test]
        fn a_device_plan_is_read_at_the_interval_and_a_broken_edit_is_given() -> std::io::Result<()> {
            let fixture = Fixture::new("planwatch", r#"cat "$0.plan""#);
            let plan = fixture.0.join("ssh.plan");
            fs::write(&plan, "wave = 1")?;
            let every = Duration::from_secs(10);
            let mut watch = PlanWatch::device(Arc::new(fixture.remote()), "plan.toml".into(), every);
            let start = Instant::now();
            watch.clock = Some(start);
            assert_eq!(watch.poll().and_then(Result::ok).map(|p| p.wave), Some(1));
            fs::write(&plan, "wave = 2")?;
            watch.clock = Some(start + every - Duration::from_secs(1));
            assert!(watch.poll().is_none());
            watch.clock = Some(start + every);
            assert_eq!(watch.poll().and_then(Result::ok).map(|p| p.wave), Some(2));
            watch.clock = Some(start + every * 2);
            assert!(watch.poll().is_none());
            fs::write(&plan, "wave = [broken")?;
            watch.clock = Some(start + every * 3);
            let broken = watch.poll().and_then(Result::err);
            assert_eq!(broken.map(|b| b.fingerprint), Some(stable_hash("wave = [broken")));
            fs::remove_file(&plan)?;
            watch.clock = Some(start + every * 4);
            assert!(watch.poll().is_none());
            let first = watch.device.as_ref().and_then(|d| d.unread.clone());
            assert!(first.is_some());
            watch.clock = Some(start + every * 5);
            assert!(watch.poll().is_none());
            assert_eq!(watch.device.as_ref().and_then(|d| d.unread.clone()), first);
            Ok(())
        }
    }
}
