//! The test dependencies a Python project declares in tox.ini and setup.cfg, read as data.

use std::fs;
use std::io::Read;
use std::path::Path;

const MAX_BYTES: u64 = 4 << 20;

/// The requirement specs of the declared test dependencies, the first of each package.
pub fn test_requirements(folder: &Path) -> Vec<String> {
    let tox = read(&folder.join("tox.ini"));
    let cfg = read(&folder.join("setup.cfg"));
    let extra = |section: &str, key: &str| {
        section == "options.extras_require" && ["test", "tests", "testing", "dev"].contains(&key)
    };
    let found = [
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
    specs
}

/// The text of a regular file within the size limit, empty otherwise.
fn read(path: &Path) -> String {
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
        return String::new();
    }
    let mut bytes = Vec::new();
    let read = fs::File::open(path)
        .ok()
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok());
    if read.is_none() || bytes.len() as u64 > MAX_BYTES {
        return String::new();
    }
    String::from_utf8(bytes).unwrap_or_default()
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

    fn declared(test: &str, files: &[(&str, &str)]) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!("kapel-pytestdeps-{}-{test}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            fs::write(dir.join(file), text).unwrap();
        }
        let got = test_requirements(&dir);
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

    #[cfg(unix)]
    #[test]
    #[cfg(unix)]
    fn a_link_gives_nothing() {
        let dir = std::env::temp_dir().join(format!("kapel-pytestdeps-{}-link", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("real.ini"), "[testenv]\ndeps = pytest\n").unwrap();
        std::os::unix::fs::symlink("real.ini", dir.join("tox.ini")).unwrap();
        assert!(test_requirements(&dir).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_large_file_gives_nothing() {
        let cfg = format!("[options]\ntests_require = a\n{}", " ".repeat(5 << 20));
        assert!(declared("large", &[("setup.cfg", &cfg)]).is_empty());
    }
}
