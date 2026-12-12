//! The test dependencies a Python project declares in tox.ini, setup.cfg, Pipfile and setup.py, read as data.

use std::io::ErrorKind;
use std::path::Path;

use toml::{Table, Value};

use crate::boundedread;

/// The `extras_require` keys that name test dependencies.
const GROUPS: [&str; 4] = ["test", "tests", "testing", "dev"];

/// The requirement specs of the declared test dependencies, the first of each package.
pub fn test_requirements(folder: &Path) -> Result<Vec<String>, String> {
    let tox = read(&folder.join("tox.ini"))?;
    let cfg = read(&folder.join("setup.cfg"))?;
    let extra = |section: &str, key: &str| section == "options.extras_require" && GROUPS.contains(&key);
    let found = [
        pipfile(&read(&folder.join("Pipfile"))?),
        setup_py(&read(&folder.join("setup.py"))?),
        values(&tox, &|section, key| section == "testenv" && key == "deps"),
        values(&tox, &|section, key| section.starts_with("testenv:") && key == "deps"),
        values(&cfg, &|section, key| section == "options" && key == "tests_require"),
        values(&cfg, &extra),
    ];
    let mut names = Vec::new();
    let mut specs = Vec::new();
    for line in found.iter().flatten() {
        let end = line.find(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c));
        let name = line[..end.unwrap_or(line.len())]
            .split(['-', '_', '.'])
            .collect::<Vec<_>>();
        let name = name.join("-").to_ascii_lowercase();
        let plain =
            line.starts_with(|c: char| c.is_ascii_alphanumeric()) && !line.contains(['{', '$', ':', '@', '/', '\\']);
        if plain && !names.contains(&name) {
            names.push(name);
            specs.push(line.clone());
        }
    }
    Ok(specs)
}

/// The `[dev-packages]` of a Pipfile: a name alone, or with a version that starts with an operator.
fn pipfile(text: &str) -> Vec<String> {
    let table = text.parse::<Table>().ok();
    let packages = table.as_ref().and_then(|table| table.get("dev-packages")?.as_table());
    let found = packages.into_iter().flatten().filter_map(|(name, value)| {
        let version = match value {
            Value::String(version) => version,
            Value::Table(table) => table.get("version")?.as_str()?,
            _ => return None,
        };
        match version.trim() {
            "*" => Some(name.clone()),
            version if version.starts_with(['<', '>', '=', '!', '~']) => Some(format!("{name}{version}")),
            _ => None,
        }
    });
    found.collect()
}

/// The literal lists of `tests_require` and of the test groups of `extras_require` in setup.py.
fn setup_py(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (key, open) in [("tests_require", '['), ("extras_require", '{')] {
        for (at, _) in text.match_indices(key) {
            let tail = text[at + key.len()..].trim_start().strip_prefix('=');
            let Some(body) = tail.and_then(|tail| tail.trim_start().strip_prefix(open)) else {
                continue;
            };
            let mut test_group = false;
            for (item, depth, inner) in literals(body) {
                if open == '[' && depth == 0 {
                    found.push(item);
                } else if open == '{' && depth == 0 {
                    test_group = GROUPS.contains(&item.as_str());
                } else if open == '{' && depth == 1 && inner == Some('[') && test_group {
                    found.push(item);
                }
            }
        }
    }
    found
}

/// The string literals of `body` up to its closing bracket, with their depth and innermost bracket.
fn literals(body: &str) -> Vec<(String, usize, Option<char>)> {
    let (mut found, mut open) = (Vec::new(), Vec::new());
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' | '\'' => {
                let mut item = String::new();
                while let Some(next) = chars.next().filter(|next| *next != c) {
                    let next = if next == '\\' { chars.next().unwrap_or(c) } else { next };
                    item.push(next);
                }
                found.push((item, open.len(), open.last().copied()));
            }
            '#' => chars.by_ref().take_while(|next| *next != '\n').for_each(drop),
            '[' | '(' | '{' => open.push(c),
            ']' | ')' | '}' if open.pop().is_none() => break,
            _ => {}
        }
    }
    found
}

/// The text of a manifest, empty when there is none or it is not text.
fn read(path: &Path) -> Result<String, String> {
    match boundedread::read_text(path) {
        Ok(text) => Ok(text),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => Ok(String::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// The value lines of every key `pick(section, key)` accepts, in file order.
fn values(text: &str, pick: &dyn Fn(&str, &str) -> bool) -> Vec<String> {
    let mut found = Vec::new();
    let (mut section, mut chosen) = (String::new(), false);
    for raw in text.lines() {
        let line = raw.split(" #").next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if !raw.starts_with([' ', '\t']) {
            if let Some(name) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
                section = name.trim().to_owned();
                chosen = false;
                continue;
            }
            let (key, value) = line.split_once(['=', ':']).unwrap_or((line, ""));
            chosen = pick(&section, key.trim());
            if chosen && !value.trim().is_empty() {
                found.push(value.trim().to_owned());
            }
        } else if chosen {
            found.push(line.to_owned());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn declared(test: &str, files: &[(&str, &str)]) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!("kapel-pytestdeps-{}-{test}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            fs::write(dir.join(file), text).unwrap();
        }
        let got = test_requirements(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        got
    }

    #[test]
    fn tox_deps_come_from_testenv_first_then_the_named_ones() {
        let tox =
            "[testenv:coverage]\ndeps =\n    pytest-cov\n    mock\n[testenv]\ndeps = pytest\n    mock\n    mypy\n";
        assert_eq!(
            declared("tox", &[("tox.ini", tox)]),
            ["pytest", "mock", "mypy", "pytest-cov"]
        );
    }

    #[test]
    fn lines_that_are_not_plain_requirements_are_skipped() {
        let tox = "[testenv]\ndeps =\n    -r requirements.txt\n    {posargs}\n    $X\n    py27: mock\n    # note\n    ./local\n    pkg @ https://x.org/p.zip\n    Foo_Bar>=1  # why\n    foo.bar==2\n    ok[extra]<3\n";
        assert_eq!(declared("skip", &[("tox.ini", tox)]), ["Foo_Bar>=1", "ok[extra]<3"]);
    }

    #[test]
    fn setup_cfg_groups_are_read() {
        let cfg = "[options]\ntests_require =\n    nose\n[options.extras_require]\ndocs =\n    sphinx\ntesting =\n    pytest\n    nose\ndev = black\n";
        assert_eq!(declared("cfg", &[("setup.cfg", cfg)]), ["nose", "pytest", "black"]);
    }

    #[test]
    fn pipfile_and_setup_py_are_read_and_computed_values_give_nothing() {
        let pipfile = "[packages]\nreq = \"*\"\n[dev-packages]\npytest = \"*\"\nmock = \">=2\"\nblack = {version = \"==23\"}\n\
                       lib = {git = \"https://x.org/l.git\"}\nold = \"2.0\"\n";
        assert_eq!(
            declared("pipfile", &[("Pipfile", pipfile)]),
            ["black==23", "mock>=2", "pytest"]
        );
        let setup = "setup(\n tests_require=['nose', \"mock>=1\"],\n extras_require={'docs': ['sphinx'], 'test': ['pytest'], 'dev': ['black']},\n)\n";
        assert_eq!(
            declared("setup", &[("setup.py", setup)]),
            ["nose", "mock>=1", "pytest", "black"]
        );
        let computed = "setup(tests_require=TESTS, extras_require=extras())\nextras_require={'test': load()}\n";
        assert!(declared("computed", &[("setup.py", computed)]).is_empty());
    }

    #[cfg(unix)]
    #[test]
    #[cfg(unix)]
    fn a_link_is_refused_by_name() {
        let dir = std::env::temp_dir().join(format!("kapel-pytestdeps-{}-link", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("real.ini"), "[testenv]\ndeps = pytest\n").unwrap();
        std::os::unix::fs::symlink("real.ini", dir.join("tox.ini")).unwrap();
        assert!(test_requirements(&dir).is_err_and(|why| why == "tox.ini is not a plain file"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_large_file_is_an_error_naming_it() {
        let dir = std::env::temp_dir().join(format!("kapel-pytestdeps-{}-large", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let cfg = format!("[options]\ntests_require = a\n{}", " ".repeat(5 << 20));
        fs::write(dir.join("setup.cfg"), cfg).unwrap();
        assert!(test_requirements(&dir).is_err_and(|why| why == "setup.cfg is larger than 4 MiB"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
