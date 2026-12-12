//! The files a unit check names, and the checks whose file a later unit deletes (R-078, R-079).

use crate::{PlanFile, Unit};

/// A unit whose check names `file` while `later`, a unit that builds on it, deletes that file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckFileDeleted {
    pub unit: String,
    pub later: String,
    pub file: String,
}

/// The file words of a check command: words with a dot, quotes trimmed, a trailing `::test id` cut,
/// option words skipped.
pub fn named_files(check: &str) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for word in check.split_whitespace().filter(|word| !word.starts_with('-')) {
        let word = word.trim_matches(|c| c == '"' || c == '\'');
        let word = word.split("::").next().unwrap_or_default();
        let word = word.strip_prefix("./").unwrap_or(word);
        if word.contains('.') && !word.ends_with('.') && !files.iter().any(|known| known == word) {
            files.push(word.to_owned());
        }
    }
    files
}

fn builds_on(plan: &PlanFile, later: &Unit, earlier: &str) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    let mut open: Vec<&Unit> = vec![later];
    while let Some(unit) = open.pop() {
        for dep in &unit.deps {
            if dep == earlier {
                return true;
            }
            if !seen.contains(&dep.as_str()) {
                seen.push(dep);
                open.extend(plan.units.iter().filter(|other| other.id == *dep));
            }
        }
    }
    false
}

fn says_delete(unit: &Unit) -> bool {
    let what = unit.what.to_lowercase();
    what.contains("delete") || what.contains("remove")
}

/// Every pair of a unit and a later unit (depending on it, directly or through other units) where
/// the check of the first names a file that the second lists in its files and its text says to delete or remove.
pub fn check_files_deleted_later(plan: &PlanFile) -> Vec<CheckFileDeleted> {
    let mut found = Vec::new();
    for unit in &plan.units {
        let named = named_files(&unit.check);
        for later in plan.units.iter().filter(|later| says_delete(later)) {
            if later.id == unit.id || !builds_on(plan, later, &unit.id) {
                continue;
            }
            for file in named.iter().filter(|file| later.files.contains(file)) {
                found.push(CheckFileDeleted {
                    unit: unit.id.clone(),
                    later: later.id.clone(),
                    file: file.clone(),
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_plan;

    fn unit(id: &str, deps: &[&str], files: &[&str], what: &str, check: &str) -> String {
        format!(
            "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\ndeps = {deps:?}\nfiles = {files:?}\nsize = 1\nwhat = \"{what}\"\ncheck = \"{check}\"\n"
        )
    }

    fn flagged(units: &[String]) -> Vec<CheckFileDeleted> {
        let plan = parse_plan(&format!("wave = 1\n{}", units.concat())).unwrap_or_else(|e| panic!("{e:?}"));
        check_files_deleted_later(&plan)
    }

    #[test]
    fn named_files_are_the_words_with_a_dot() {
        let got = named_files("python3 -m pytest -q tests/test_a.py::test_one \"tests/b.py\" -x ./c.rs");
        assert_eq!(got, ["tests/test_a.py", "tests/b.py", "c.rs"]);
        assert!(named_files("cargo test -p kapel-plan").is_empty());
    }

    #[test]
    fn a_later_unit_that_deletes_the_file_is_flagged() {
        let units = [
            unit("U-1", &[], &["tests/a.py"], "add", "pytest -q tests/a.py"),
            unit("U-2", &["U-1"], &["tests/a.py"], "Delete the placeholder", ""),
        ];
        let want = CheckFileDeleted {
            unit: "U-1".into(),
            later: "U-2".into(),
            file: "tests/a.py".into(),
        };
        assert_eq!(flagged(&units), [want]);
    }

    #[test]
    fn a_unit_behind_other_units_is_flagged() {
        let units = [
            unit("U-1", &[], &[], "add", "pytest tests/a.py"),
            unit("U-2", &["U-1"], &["src/b.py"], "edit", ""),
            unit("U-3", &["U-2"], &["tests/a.py"], "remove it", ""),
        ];
        assert_eq!(flagged(&units).len(), 1);
    }

    #[test]
    fn an_edit_only_or_unrelated_later_unit_is_not_flagged() {
        let units = [
            unit("U-1", &[], &[], "add", "pytest tests/a.py"),
            unit("U-2", &["U-1"], &["tests/a.py"], "edit the test", ""),
            unit("U-3", &[], &["tests/a.py"], "delete the test", ""),
        ];
        assert!(flagged(&units).is_empty());
    }
}
