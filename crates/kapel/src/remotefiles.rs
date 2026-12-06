//! The files of a remote device read over ssh, for the narrow code tools and the read guard (R-093, R-005).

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
        let windows = self.remote.os == Os::Windows;
        let unified = |text: &str| {
            if windows {
                text.replace('\\', "/")
            } else {
                text.to_string()
            }
        };
        let (given, base) = (unified(path), unified(&self.folder));
        let same = |a: &str, b: &str| if windows { a.eq_ignore_ascii_case(b) } else { a == b };
        let absolute = given.starts_with('/') || (windows && given.as_bytes().get(1) == Some(&b':'));
        let mut parts: Vec<&str> = given.split('/').filter(|part| !part.is_empty()).collect();
        if absolute {
            let base: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
            if parts.len() < base.len() || !base.iter().zip(&parts).all(|(a, b)| same(a, b)) {
                return Err(refused());
            }
            parts.drain(..base.len());
        }
        parts.retain(|part| *part != ".");
        let bad = |part: &&str| *part == ".." || (windows && (part.contains(':') || part.ends_with(['.', ' '])));
        if parts.iter().any(bad) {
            return Err(refused());
        }
        let full = format!("{}/{}", self.folder, parts.join("/"));
        let line = if windows {
            if full.contains(['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}']) {
                return Err(refused());
            }
            let script = format!(
                "$p='{}'; if (-not (Test-Path -LiteralPath $p -PathType Leaf)) {{ exit 1 }}; \
                 $b = New-Object byte[] {}; $n = [IO.File]::OpenRead($p).Read($b, 0, $b.Length); \
                 [Console]::OpenStandardOutput().Write($b, 0, $n)",
                full.replace('\'', "''"),
                MAX_BYTES + 1
            );
            command_line(Os::Windows, &[], &["powershell", "-NoProfile", "-Command", &script])
        } else {
            let script = format!("test -f \"$1\" && exec head -c {} -- \"$1\"", MAX_BYTES + 1);
            command_line(self.remote.os, &[], &["sh", "-c", &script, "sh", &full])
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

    #[test]
    fn a_file_over_the_limit_is_an_error() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("files-big", LOCAL_SH);
        std::fs::write(fixture.0.join("big.txt"), vec![b'a'; MAX_BYTES + 5])?;
        let files = RemoteFiles::new(Arc::new(fixture.remote()), fixture.0.display().to_string());
        assert!(files.read("big.txt").unwrap_err().contains("larger"));
        Ok(())
    }

    #[test]
    fn a_windows_device_is_checked_by_its_own_rules() -> Result<(), Box<dyn std::error::Error>> {
        let logging = r#"printf '%s' "$(for last; do :; done; echo "$last")" > "$(dirname "$0")/log"; printf hi"#;
        let fixture = Fixture::new("files-windows", logging);
        let mut remote = fixture.remote();
        remote.os = Os::Windows;
        let files = RemoteFiles::new(Arc::new(remote), "C:/w/U-1".to_string());
        for bad in [
            "..\\..\\x",
            ".. /x",
            "a/../../x",
            "C:/w/U-12/a",
            "D:\\w\\U-1\\a",
            "a:b",
            "a.",
            "//h/s/a",
        ] {
            assert!(files.read(bad).unwrap_err().contains("refused"), "{bad}");
        }
        assert_eq!(files.read("c:\\W\\u-1\\src\\a.rs"), Ok("hi".to_string()));
        let line = std::fs::read_to_string(fixture.0.join("log"))?;
        assert!(line.contains("Test-Path -LiteralPath $p -PathType Leaf"), "{line}");
        assert!(
            line.contains("$p=''C:/w/U-1/src/a.rs''") || line.contains("C:/w/U-1/src/a.rs"),
            "{line}"
        );
        Ok(())
    }
}
