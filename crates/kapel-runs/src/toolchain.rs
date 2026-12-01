//! The project's toolchain pin, read as data: rustup never sees the file (R-077).

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::Path;

use serde::Deserialize;
use serde::de::IgnoredAny;

const MAX_BYTES: u64 = 64 * 1024;

/// What the project pins.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub channel: String,
    #[serde(default)]
    pub components: Vec<String>,
    #[serde(default)]
    pub targets: Vec<String>,
    /// Accepted in the file and ignored.
    #[serde(default, rename = "profile")]
    _profile: Option<IgnoredAny>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PinError {
    /// The pin file is a symlink or not a regular file.
    Linked,
    /// The pin file cannot be read or says something that is not allowed.
    Refused(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    toolchain: Pin,
}

/// Reads the pin that lies in `folder` itself; `Ok(None)` when there is none.
pub fn read_pin(folder: &Path) -> Result<Option<Pin>, PinError> {
    // rustup prefers the file without the extension.
    for (name, may_be_legacy) in [("rust-toolchain", true), ("rust-toolchain.toml", false)] {
        let path = folder.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() => return Err(PinError::Linked),
            Ok(_) => return parse(&read_text(&path)?, may_be_legacy).map(Some),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(refused(e)),
        }
    }
    Ok(None)
}

fn refused(reason: impl ToString) -> PinError {
    PinError::Refused(reason.to_string())
}

fn read_text(path: &Path) -> Result<String, PinError> {
    let file = File::open(path).map_err(refused)?;
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text).map_err(refused)?;
    if text.len() as u64 > MAX_BYTES {
        return Err(refused("the file is larger than 64 KiB"));
    }
    Ok(text)
}

fn parse(text: &str, may_be_legacy: bool) -> Result<Pin, PinError> {
    let pin = if may_be_legacy && text.lines().count() == 1 {
        Pin {
            channel: text.trim().to_owned(),
            components: Vec::new(),
            targets: Vec::new(),
            _profile: None,
        }
    } else {
        toml::from_str::<Document>(text).map_err(refused)?.toolchain
    };
    let bad = [&pin.channel]
        .into_iter()
        .chain(&pin.components)
        .chain(&pin.targets)
        .find(|name| !is_plain(name))
        .cloned();
    match bad {
        Some(bad) => Err(refused(format!("not a plain name: {bad:?}"))),
        None => Ok(pin),
    }
}

/// A name that can be neither an option nor a path.
fn is_plain(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

impl Pin {
    /// The rustup arguments that install what is pinned.
    pub fn install_args(&self) -> Vec<String> {
        let mut args = ["toolchain", "install", &self.channel, "--profile", "minimal"]
            .map(String::from)
            .to_vec();
        for (flag, names) in [("--component", &self.components), ("--target", &self.targets)] {
            for name in names {
                args.extend([flag.to_owned(), name.clone()]);
            }
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, files: &[(&str, &str)]) -> Result<Option<Pin>, PinError> {
        let dir = std::env::temp_dir().join(format!("kapel-pin-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            fs::write(dir.join(file), text).unwrap();
        }
        let got = read_pin(&dir);
        fs::remove_dir_all(&dir).unwrap();
        got
    }

    #[test]
    fn no_file_means_no_pin() {
        assert_eq!(read("none", &[]), Ok(None));
    }

    #[test]
    fn a_legacy_line_is_the_channel_and_wins_over_the_toml_file() {
        let other = ("rust-toolchain.toml", "[toolchain]\nchannel = \"beta\"\n");
        let alone = read("legacy", &[("rust-toolchain", "1.90.0\n")]);
        let both = read("both", &[("rust-toolchain", "1.90.0\n"), other]);
        assert_eq!(alone, both);
        assert_eq!(both.unwrap().unwrap().channel, "1.90.0");
    }

    #[test]
    fn a_full_toml_file_gives_the_install_arguments() {
        let text = "[toolchain]\nchannel = \"1.90.0\"\ncomponents = [\"clippy\", \"rustfmt\"]\n\
                    targets = [\"wasm32-wasip1\"]\nprofile = \"default\"\n";
        let pin = read("full", &[("rust-toolchain.toml", text)]).unwrap().unwrap();
        let expected = "toolchain install 1.90.0 --profile minimal \
                        --component clippy --component rustfmt --target wasm32-wasip1";
        assert_eq!(pin.install_args(), expected.split(' ').collect::<Vec<_>>());
    }

    #[test]
    fn a_path_key_and_smuggled_names_are_refused() {
        for (body, why) in [
            ("channel = \"stable\"\npath = \"tools\"", "path"),
            ("channel = \"a/b\"", "a/b"),
            ("channel = \"-stable\"", "-stable"),
            ("channel = \"stable\"\ncomponents = [\"--force\"]", "--force"),
        ] {
            let text = format!("[toolchain]\n{body}\n");
            let got = read("refused", &[("rust-toolchain.toml", &text)]);
            assert!(matches!(&got, Err(PinError::Refused(r)) if r.contains(why)), "{got:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("kapel-pin-{}-link", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("real"), "stable\n").unwrap();
        std::os::unix::fs::symlink("real", dir.join("rust-toolchain")).unwrap();
        let got = read_pin(&dir);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, Err(PinError::Linked));
    }
}
