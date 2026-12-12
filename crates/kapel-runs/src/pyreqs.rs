//! The pip requirement list of a Python project, written from its declared lists (R-077, R-110).

use std::fs;
use std::path::Path;

use toml::{Table, Value};

use crate::boundedread;

/// Name endings that pip takes for a local archive.
const ARCHIVES: &str = ".zip .whl .tar.gz .tgz .tar .tar.bz2 .tbz .tar.xz .txz .tlz .tar.lz .tar.lzma";

/// The requirements file made of everything `folder` declares.
pub fn list(folder: &Path) -> Result<String, String> {
    let unread = |error: std::io::Error| format!("cannot read the declared lists: {error}");
    let (names, mut list) = files(folder, true)?;
    let path = folder.join("pyproject.toml");
    if fs::symlink_metadata(&path).is_err() {
        return with_tests(folder, &names, list);
    }
    let text = boundedread::read_text(&path).map_err(unread)?;
    let document: Table = text.parse().map_err(|_| "pyproject.toml is not valid")?;
    let project = document.get("project");
    let uv = document.get("tool").and_then(|tool| tool.get("uv"));
    // A source would be silently replaced by the package of that name in the index.
    if uv.and_then(|uv| uv.get("sources")).is_some() {
        return Err("pyproject.toml: tool.uv.sources needs uv".to_owned());
    }
    // Names are compared as PEP 503 normalizes them.
    let normal = |name: &str| {
        let parts = name.split(['-', '_', '.']).filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join("-").to_ascii_lowercase()
    };
    let own = project.and_then(|project| project.get("name")?.as_str()).map(normal);
    let groups = [
        project.and_then(|project| project.get("optional-dependencies")),
        document.get("dependency-groups"),
    ];
    let groups = groups.into_iter().flatten().filter_map(Value::as_table);
    let arrays = [
        project.and_then(|project| project.get("dependencies")),
        uv.and_then(|uv| uv.get("dev-dependencies")),
    ];
    let arrays = arrays.into_iter().flatten().chain(groups.flat_map(Table::values));
    let items = arrays.filter_map(Value::as_array).flatten();
    for (index, item) in items.filter_map(Value::as_str).enumerate() {
        let end = item.find(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c));
        if own != Some(normal(&item[..end.unwrap_or(item.len())])) {
            let refused = || format!("pyproject.toml: requirement {} cannot be used", index + 1);
            list.push_str(&entry(folder, &names, item).ok_or_else(refused)?);
        }
    }
    with_tests(folder, &names, list)
}

/// Only what pyproject.toml does not hold: the requirements files and the declared test
/// dependencies; a line that cannot be used is skipped here.
pub fn beside_pyproject(folder: &Path) -> Result<String, String> {
    let (names, list) = files(folder, false)?;
    with_tests(folder, &names, list)
}

/// The requirements files of `folder`: their names and their lines; a line that cannot be used
/// is an error only when `strict`.
fn files(folder: &Path, strict: bool) -> Result<(Vec<String>, String), String> {
    let unread = |error: std::io::Error| format!("cannot read the declared lists: {error}");
    let mut names = Vec::new();
    for entry in fs::read_dir(folder).map_err(unread)? {
        let name = entry.map_err(unread)?.file_name().to_string_lossy().into_owned();
        if name.starts_with("requirements") && name.ends_with(".txt") {
            names.push(name);
        }
    }
    names.sort();
    let mut list = String::new();
    for name in &names {
        let text = boundedread::read_text(&folder.join(name)).map_err(unread)?;
        let mut lines = text.lines().enumerate();
        while let Some((number, first)) = lines.next() {
            let mut line = first.to_owned();
            while line.ends_with('\\') && !line.trim_start().starts_with('#') {
                line.pop();
                line.push_str(lines.next().map_or("", |(_, next)| next));
            }
            match entry(folder, &names, &line) {
                Some(added) => list.push_str(&added),
                None if strict => return Err(format!("{name}: line {} cannot be used", number + 1)),
                None => {}
            }
        }
    }
    Ok((names, list))
}

/// `list` and the declared test dependencies whose package it does not name yet.
fn with_tests(folder: &Path, names: &[String], mut list: String) -> Result<String, String> {
    let package = |line: &str| {
        let end = line.find(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c));
        let parts = line[..end.unwrap_or(line.len())].split(['-', '_', '.']);
        parts.collect::<Vec<_>>().join("-").to_ascii_lowercase()
    };
    for spec in crate::pytestdeps::test_requirements(folder)? {
        let listed = list.lines().any(|line| package(line) == package(&spec));
        if let Some(added) = entry(folder, names, &spec).filter(|_| !listed) {
            list.push_str(&added);
        }
    }
    Ok(list)
}

/// What one line adds to our list, empty if it is skipped; `None` if it cannot be used.
fn entry(folder: &Path, names: &[String], line: &str) -> Option<String> {
    let words = line.split_whitespace().take_while(|word| !word.starts_with('#'));
    let (hashes, words): (Vec<_>, Vec<_>) = words.partition(|word| word.starts_with("--hash="));
    let spec = words.join(" ");
    // pip also splits lines at some control characters and expands `${NAME}`.
    if spec
        .chars()
        .chain(hashes.concat().chars())
        .any(|c| c.is_control() || c == '$')
    {
        return None;
    }
    match words[..] {
        [] if hashes.is_empty() => return Some(String::new()),
        [own] if own == "." || own.starts_with(".[") => return Some(String::new()),
        ["-e", own] if own == "." || own.starts_with(".[") => return Some(String::new()),
        ["-r" | "--requirement", other] if names.iter().any(|name| name == other) => {
            return Some(String::new());
        }
        _ => {}
    }
    if words.iter().any(|word| word.starts_with('-')) {
        return None;
    }
    let named = spec.split(';').next()?.trim();
    let spec = if named.ends_with(".whl") && !named.contains("://") && Path::new(named).is_relative() {
        let wheel = fs::canonicalize(folder.join(named)).ok()?;
        let inside = wheel.starts_with(fs::canonicalize(folder).ok()?) && named == spec;
        inside.then(|| wheel.to_str().map(str::to_owned))??
    } else {
        let lower = named.to_ascii_lowercase();
        // pip removes extras before it looks for an archive.
        let parts = lower.split('[');
        let bare: String = parts
            .map(|part| part.split_once(']').map_or(part, |(_, rest)| rest))
            .collect();
        // A ':' makes a URL for pip, even without a slash.
        let path =
            named.contains(['/', '\\', '@', ':']) || ARCHIVES.split(' ').any(|end| bare.trim_end().ends_with(end));
        let name = named.starts_with(|c: char| c.is_ascii_alphanumeric());
        (name && !path).then_some(spec)?
    };
    Some(format!("{spec} {}\n", hashes.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(test: &str, requirements: &str) -> std::io::Result<PathBuf> {
        let root = std::env::temp_dir().join(format!("kapel-pyreqs-{}-{test}", std::process::id()));
        fs::create_dir_all(root.join("unit"))?;
        fs::write(root.join("unit/requirements.txt"), requirements)?;
        Ok(root)
    }

    #[test]
    fn other_options_urls_and_paths_are_refused_by_line() -> std::io::Result<()> {
        for line in [
            "--index-url=x",
            "a --global-option=x",
            "-r other.txt",
            "a @ https://example.org/a.whl",
            "./sub",
            "..",
            "../x.whl",
            "file:%2Ftmp%2Fx",
            "x.tgz",
            "x.tar.gz[a]",
            "a\u{1c}--pre",
        ] {
            let root = temp("refused", &format!("b\n{line}\n"))?;
            let expected = "requirements.txt: line 2 cannot be used".to_owned();
            assert_eq!(list(&root.join("unit")), Err(expected), "{line}");
            fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    fn test_requirements_are_appended_once_and_beside_pyproject_skips_bad_lines() -> std::io::Result<()> {
        let root = temp("tests", "a>1\n-r other.txt\n")?;
        fs::write(root.join("unit/tox.ini"), "[testenv]\ndeps =\n    pytest\n    A\n")?;
        let unit = root.join("unit");
        assert_eq!(beside_pyproject(&unit), Ok("a>1 \npytest \n".to_owned()));
        assert!(list(&unit).is_err());
        fs::write(unit.join("requirements.txt"), "")?;
        assert_eq!(list(&unit), Ok("pytest \nA \n".to_owned()));
        fs::remove_dir_all(root)
    }

    #[cfg(unix)]
    #[test]
    fn a_large_or_linked_manifest_is_an_error_naming_it_and_gives_no_list() -> std::io::Result<()> {
        let large = "a\n".repeat(boundedread::MAX_BYTES as usize);
        for name in [
            "requirements.txt",
            "pyproject.toml",
            "tox.ini",
            "setup.cfg",
            "Pipfile",
            "setup.py",
        ] {
            let root = temp("bounded", "a\n")?;
            let (unit, file) = (root.join("unit"), root.join("unit").join(name));
            fs::write(&file, &large)?;
            let large = format!("{name} is larger than 4 MiB");
            assert!(list(&unit).is_err_and(|why| why.ends_with(&large)), "{name}");
            if name != "pyproject.toml" {
                assert!(
                    beside_pyproject(&unit).is_err_and(|why| why.ends_with(&large)),
                    "{name}"
                );
            }
            fs::remove_file(&file)?;
            fs::write(root.join("outside"), "a\n")?;
            std::os::unix::fs::symlink(root.join("outside"), &file)?;
            let linked = format!("{name} is not a plain file");
            assert!(list(&unit).is_err_and(|why| why.ends_with(&linked)), "{name}");
            fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    fn pyproject_lists_are_taken_without_the_project_itself() -> std::io::Result<()> {
        let root = temp("project", "")?;
        let project = "[project]\nname = \"my_app\"\ndependencies = [\"a\"]\n\
                       [dependency-groups]\ndev = [\"My-App[x]\", \"b>1\", { include-group = \"y\" }]\n";
        fs::write(root.join("unit/pyproject.toml"), project)?;
        assert_eq!(list(&root.join("unit")), Ok("a \nb>1 \n".to_owned()));
        fs::remove_dir_all(root)
    }
}
