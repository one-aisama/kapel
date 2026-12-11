//! What a Python project declares as third-party dependencies, read as data (R-077, R-110).

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};
use toml::{Table, Value};

const MAX_BYTES: u64 = 4 << 20;

/// Why the files cannot be used; each carries the name it is about.
#[derive(Debug, PartialEq, Eq)]
pub enum DepsError {
    /// A symlink or not a regular file.
    Linked(String),
    /// Unreadable, too large or not valid.
    Refused(String, String),
}

/// The fingerprint of the files in `folder` itself that decide its dependencies, fit for a
/// folder name; `Ok(None)` when the project declares none, so there is nothing to install.
pub fn fingerprint(folder: &Path) -> Result<Option<String>, DepsError> {
    let refused = |name: &str, why: String| DepsError::Refused(name.to_owned(), why);
    let unlisted = |error: std::io::Error| refused(".", error.to_string());
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).map_err(unlisted)? {
        let name = entry.map_err(unlisted)?.file_name().to_string_lossy().into_owned();
        let requirements = name.starts_with("requirements") && name.ends_with(".txt");
        let files = [
            "pyproject.toml",
            "uv.lock",
            "tox.ini",
            "setup.cfg",
            "setup.py",
            "Pipfile",
        ];
        if requirements || files.contains(&name.as_str()) {
            names.push(name);
        }
    }
    names.sort();
    let mut hash = Sha256::new();
    let mut declared = false;
    for name in names {
        let path = folder.join(&name);
        let meta = fs::symlink_metadata(&path).map_err(|e| refused(&name, e.to_string()))?;
        if !meta.is_file() {
            return Err(DepsError::Linked(name));
        }
        let mut bytes = Vec::new();
        File::open(&path)
            .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|e| refused(&name, e.to_string()))?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(refused(&name, "the file is larger than 4 MiB".to_owned()));
        }
        // The name and the length keep two different sets of files apart.
        hash.update(format!("{name}\0{}\0", bytes.len()));
        hash.update(&bytes);
        if name == "pyproject.toml" {
            let text = String::from_utf8(bytes).map_err(|e| refused(&name, e.to_string()))?;
            let document = text.parse::<Table>().map_err(|e| refused(&name, e.to_string()))?;
            declared |= pyproject_declares(&document);
        } else if name.starts_with("requirements") {
            declared |= String::from_utf8_lossy(&bytes)
                .lines()
                .map(str::trim)
                .any(|line| !line.is_empty() && !line.starts_with('#'));
        }
    }
    declared |= !crate::pytestdeps::test_requirements(folder).is_empty();
    Ok(declared.then(|| format!("{:x}", hash.finalize())))
}

fn pyproject_declares(document: &Table) -> bool {
    // A group that only includes another group names no package itself.
    let listed = |value: Option<&Value>| {
        let items = value.and_then(Value::as_array);
        items.is_some_and(|items| items.iter().any(Value::is_str))
    };
    let grouped = |value: Option<&Value>| {
        let groups = value.and_then(Value::as_table);
        groups.is_some_and(|groups| groups.values().any(|group| listed(Some(group))))
    };
    let project = document.get("project");
    let uv = document.get("tool").and_then(|tool| tool.get("uv"));
    listed(project.and_then(|p| p.get("dependencies")))
        || grouped(project.and_then(|p| p.get("optional-dependencies")))
        || grouped(document.get("dependency-groups"))
        || listed(uv.and_then(|uv| uv.get("dev-dependencies")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(test: &str, files: &[(&str, &str)]) -> Result<Option<String>, DepsError> {
        let dir = std::env::temp_dir().join(format!("kapel-pydeps-{}-{test}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            fs::write(dir.join(file), text).unwrap();
        }
        let got = fingerprint(&dir);
        fs::remove_dir_all(&dir).unwrap();
        got
    }

    #[test]
    fn nothing_declared_gives_none() {
        let empty = "[project]\ndependencies = []\n[dependency-groups]\ndev = []\n";
        let files = [
            ("pyproject.toml", empty),
            ("requirements.txt", "# none\n\n"),
            ("uv.lock", "x"),
        ];
        assert_eq!(read("nothing", &files), Ok(None));
        assert_eq!(read("bare", &[]), Ok(None));
    }

    #[test]
    fn every_place_of_a_declaration_counts() {
        for text in [
            "[project]\ndependencies = [\"a\"]\n",
            "[project.optional-dependencies]\nx = [\"a\"]\n",
            "[dependency-groups]\nx = [\"a\"]\n",
            "[tool.uv]\ndev-dependencies = [\"a\"]\n",
        ] {
            let got = read("places", &[("pyproject.toml", text)]);
            assert!(matches!(got, Ok(Some(_))), "{text}: {got:?}");
        }
        assert!(matches!(read("lines", &[("requirements-dev.txt", "a\n")]), Ok(Some(_))));
    }

    #[test]
    fn the_fingerprint_follows_the_deciding_files_only() {
        let base = ("requirements.txt", "a\n");
        let one = read("one", &[base]).unwrap().unwrap();
        assert!(one.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(read("other", &[base, ("notes.txt", "b")]), Ok(Some(one.clone())));
        assert_ne!(read("lock", &[base, ("uv.lock", "b")]), Ok(Some(one)));
    }

    #[test]
    fn test_deps_alone_give_a_fingerprint_that_follows_the_file() {
        let tox = |text| read("tox", &[("tox.ini", text)]);
        let one = tox("[testenv]\ndeps = pytest\n");
        assert!(matches!(one, Ok(Some(_))));
        assert_ne!(one, tox("[testenv]\ndeps = pytest\n    mock\n"));
        assert_eq!(tox("[testenv]\ncommands = x\n"), Ok(None));
    }

    #[test]
    fn a_large_or_broken_file_is_refused() {
        let large = " ".repeat(MAX_BYTES as usize + 1);
        for (name, text) in [("uv.lock", large.as_str()), ("pyproject.toml", "[")] {
            let got = read("refused", &[(name, text)]);
            assert!(matches!(&got, Err(DepsError::Refused(n, _)) if n == name), "{got:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_or_a_folder_is_an_error_with_its_name() {
        let dir = std::env::temp_dir().join(format!("kapel-pydeps-{}-link", std::process::id()));
        fs::create_dir_all(dir.join("requirements.txt")).unwrap();
        let folder = fingerprint(&dir);
        std::os::unix::fs::symlink("nowhere", dir.join("pyproject.toml")).unwrap();
        let link = fingerprint(&dir);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(folder, Err(DepsError::Linked("requirements.txt".to_owned())));
        assert_eq!(link, Err(DepsError::Linked("pyproject.toml".to_owned())));
    }
}
