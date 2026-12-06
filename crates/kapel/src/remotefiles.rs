//! The files of a remote device read over ssh, for the narrow code tools and the read guard (R-093, R-005).

use std::path::{Component, Path};
use std::sync::Arc;
use std::time::Duration;

use kapel_code::codemap::SourceFile;
use kapel_device::{Os, command_line, run};
use kapel_sessions::LineCounter;
use kapel_sessions::codetools::FileSource;

use crate::remoteclone::RemoteRepo;

/// The longest file text that is read.
const MAX_BYTES: usize = 1024 * 1024;
/// How long one read may take.
const LIMIT: Duration = Duration::from_secs(60);

/// The files below `folder` on a remote device.
#[derive(Debug, Clone)]
pub struct RemoteFiles {
    remote: Arc<RemoteRepo>,
    folder: String,
}

impl RemoteFiles {
    pub fn new(remote: Arc<RemoteRepo>, folder: String) -> Self {
        Self { remote, folder }
    }

    /// The text of the file `path`: relative without `..`, or absolute under the folder.
    fn text_of(&self, path: &str) -> Result<String, String> {
        let refused = || format!("{path}: refused, not a relative path without `..` or a path under the folder");
        let given = Path::new(path);
        let relative = if given.is_absolute() {
            given.strip_prefix(&self.folder).map_err(|_| refused())?
        } else {
            given
        };
        if !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(refused());
        }
        let full = format!("{}/{}", self.folder, relative.display());
        let line = if self.remote.os == Os::Windows {
            if full.contains(['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}']) {
                return Err(refused());
            }
            let script = format!("Get-Content -Raw -LiteralPath '{}'", full.replace('\'', "''"));
            command_line(Os::Windows, &[], &["powershell", "-NoProfile", "-Command", &script])
        } else {
            command_line(self.remote.os, &[], &["cat", "--", &full])
        };
        let line = line.map_err(|_| refused())?;
        let output = run(&self.remote.device.target, &line, b"", LIMIT).map_err(|error| error.to_string())?;
        if output.code != 0 {
            return Err(format!(
                "{path}: cannot be read on the device, exit code {}",
                output.code
            ));
        }
        if output.stdout.len() > MAX_BYTES {
            return Err(format!("{path}: larger than {MAX_BYTES} bytes"));
        }
        String::from_utf8(output.stdout).map_err(|_| format!("{path}: not text"))
    }

    /// The counter of lines for the read guard; `None` when the file cannot be read.
    pub fn line_counter(&self) -> LineCounter {
        let files = self.clone();
        LineCounter(Arc::new(move |path: &str| {
            files.text_of(path).ok().map(|text| text.lines().count())
        }))
    }
}

impl FileSource for RemoteFiles {
    fn read(&self, path: &str) -> Result<String, String> {
        self.text_of(path)
    }

    fn sources(&self) -> Result<(Vec<SourceFile>, bool), String> {
        Err("listing the files of a remote device is not available yet".to_string())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};

    #[test]
    fn a_relative_file_is_read_and_the_counter_counts_its_lines() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("files", LOCAL_SH);
        std::fs::write(fixture.0.join("it's a.txt"), "one\ntwo\nthree\n")?;
        let files = RemoteFiles::new(Arc::new(fixture.remote()), fixture.0.display().to_string());
        assert_eq!(files.read("it's a.txt"), Ok("one\ntwo\nthree\n".to_string()));
        let absolute = fixture.0.join("it's a.txt").display().to_string();
        assert_eq!(files.read(&absolute), files.read("it's a.txt"));
        let counter = files.line_counter();
        assert_eq!((counter.0)("it's a.txt"), Some(3));
        assert_eq!((counter.0)("missing.txt"), None);
        assert!(files.sources().is_err());
        Ok(())
    }

    #[test]
    fn a_parent_path_and_a_path_outside_the_folder_are_refused() {
        let fixture = Fixture::new("files-refused", LOCAL_SH);
        let files = RemoteFiles::new(Arc::new(fixture.remote()), fixture.0.join("repo").display().to_string());
        for bad in ["../ssh", "a/../../ssh", "/etc/hostname"] {
            let error = files.read(bad).unwrap_err();
            assert!(error.contains("refused"), "{bad}: {error}");
        }
    }
}
