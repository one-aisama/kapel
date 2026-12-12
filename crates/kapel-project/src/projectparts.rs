//! The parts of a project that a list of unit files touches (R-113).

use std::collections::BTreeSet;

const CONTAINERS: [&str; 7] = ["crates", "packages", "apps", "services", "libs", "modules", "src"];
const TEST_FOLDERS: [&str; 3] = ["tests", "test", "__tests__"];
const UNCOUNTED_FILES: [&str; 10] = [
    "Cargo.toml",
    "Cargo.lock",
    "package.json",
    "package-lock.json",
    "pyproject.toml",
    "uv.lock",
    "requirements.txt",
    "setup.py",
    "setup.cfg",
    ".gitignore",
];

/// The name of the part of the files at the repository root.
pub const ROOT: &str = "the root files";

/// The counted parts of the files; a path ending in a slash is a folder.
pub fn parts<'a>(files: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    files.into_iter().filter_map(part).collect()
}

fn part(path: &str) -> Option<String> {
    let mut folders: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let file = if path.ends_with('/') { None } else { folders.pop() };
    let skipped = folders
        .iter()
        .any(|folder| TEST_FOLDERS.contains(folder) || *folder == "docs")
        || folders.first().is_some_and(|first| ["plan", ".kapel"].contains(first))
        || file.is_some_and(uncounted);
    if skipped {
        return None;
    }
    Some(match folders.as_slice() {
        [] => ROOT.to_owned(),
        [container, below, ..] if CONTAINERS.contains(container) => format!("{container}/{below}"),
        [first, ..] => (*first).to_owned(),
    })
}

fn uncounted(file: &str) -> bool {
    let stem = file.rsplit_once('.').map(|(stem, _)| stem);
    UNCOUNTED_FILES.contains(&file)
        || file.ends_with(".md")
        || (file.starts_with("test_"))
        || stem.is_some_and(|stem| stem.ends_with("_test"))
        || file.contains(".test.")
        || file.contains(".spec.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(files: &[&str]) -> Vec<String> {
        parts(files.iter().copied()).into_iter().collect()
    }

    #[test]
    fn a_flat_root_layout_with_its_test_file_is_one_part() {
        assert_eq!(of(&["app.py", "test_app.py", "util.py"]), [ROOT]);
    }

    #[test]
    fn a_package_under_src_with_its_tests_is_one_part() {
        assert_eq!(of(&["src/pkg/a.py", "src/pkg/b/c.py", "tests/test_a.py"]), ["src/pkg"]);
    }

    #[test]
    fn two_folders_under_a_container_are_two_parts() {
        assert_eq!(of(&["src/api/a.rs", "src/store/b.rs"]), ["src/api", "src/store"]);
        assert_eq!(of(&["crates/a/src/x.rs", "crates/b/"]), ["crates/a", "crates/b"]);
        assert_eq!(of(&["src/main.rs", "web/x.js"]), ["src", "web"]);
    }

    #[test]
    fn tests_documents_plans_and_manifests_are_not_counted() {
        let files = [
            "tests/a.rs",
            "web/test/b.js",
            "web/__tests__/c.js",
            "x/y_test.go",
            "web/d.test.ts",
            "web/e.spec.ts",
            "docs/f.html",
            "README.md",
            "plan/plan.toml",
            ".kapel/project.toml",
            "crates/a/Cargo.toml",
            "Cargo.lock",
            "package.json",
            "package-lock.json",
            "pyproject.toml",
            "uv.lock",
            "requirements.txt",
            "setup.py",
            "setup.cfg",
            ".gitignore",
        ];
        assert!(of(&files).is_empty(), "{:?}", of(&files));
    }
}
