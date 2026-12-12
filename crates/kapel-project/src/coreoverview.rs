//! Decides whether a text of the rules core is a project overview, something the code already shows (R-113).

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use crate::description::Description;

const DESCRIPTION: &str = ".kapel/template/description.toml";
const SKIPPED: [&str; 7] = [
    ".git",
    ".kapel",
    "target",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
];
const MOST_ENTRIES: usize = 50_000;
const NAMES_OF_AN_OVERVIEW: usize = 3;
const REPEATED_WORDS: usize = 4;

/// Why a text is an overview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overview {
    Heading,
    Tree,
    Names(Vec<String>),
    Description,
}

impl fmt::Display for Overview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Heading => f.write_str("it holds a Markdown heading"),
            Self::Tree => f.write_str("it holds a tree drawing of files"),
            Self::Names(names) => write!(f, "it names files or folders of the repository: {}", names.join(", ")),
            Self::Description => f.write_str("it repeats the project description"),
        }
    }
}

/// What of a repository the decision needs: the names in it and its recovered description.
#[derive(Debug, Default)]
pub struct Repository {
    names: BTreeSet<String>,
    described: Vec<String>,
}

impl Repository {
    pub fn read(folder: &Path) -> Repository {
        let mut names = BTreeSet::new();
        collect(folder, "", &mut names);
        let described = std::fs::read_to_string(folder.join(DESCRIPTION))
            .ok()
            .and_then(|text| toml::from_str::<Description>(&text).ok())
            .map(|found| vec![words(&found.task), words(&found.goal)])
            .unwrap_or_default();
        Repository { names, described }
    }

    pub fn overview(&self, text: &str) -> Option<Overview> {
        if text.lines().any(is_heading) {
            return Some(Overview::Heading);
        }
        if is_tree(text) {
            return Some(Overview::Tree);
        }
        let named = self.named(text);
        if named.len() >= NAMES_OF_AN_OVERVIEW {
            return Some(Overview::Names(named));
        }
        self.repeats(text).then_some(Overview::Description)
    }

    fn named(&self, text: &str) -> Vec<String> {
        let apart = |c: char| c.is_whitespace() || ",;()[]{}<>\"'`".contains(c);
        let found: BTreeSet<&str> = text
            .split(apart)
            .map(|token| token.trim_end_matches(['.', ':', '!', '?']))
            .map(|token| token.strip_prefix("./").unwrap_or(token).trim_end_matches('/'))
            .filter(|token| self.names.contains(*token))
            .collect();
        let inside = |bare: &str| found.iter().any(|path| path.ends_with(&format!("/{bare}")));
        found
            .iter()
            .filter(|name| !inside(name))
            .map(|name| (*name).to_owned())
            .collect()
    }

    fn repeats(&self, text: &str) -> bool {
        let text = words(text);
        let long = |side: &str| side.split_whitespace().count() >= REPEATED_WORDS;
        let holds = |all: &str, part: &str| long(part) && format!(" {all} ").contains(&format!(" {part} "));
        self.described
            .iter()
            .any(|told| holds(&text, told) || holds(told, &text))
    }
}

fn collect(folder: &Path, under: &str, names: &mut BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if names.len() >= MOST_ENTRIES || SKIPPED.contains(&name.as_str()) {
            continue;
        }
        let path = format!("{under}{name}");
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            collect(&entry.path(), &format!("{path}/"), names);
        }
        names.insert(path);
        names.insert(name);
    }
}

fn words(text: &str) -> String {
    let lower = text.to_lowercase();
    let parts = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    parts.collect::<Vec<_>>().join(" ")
}

fn is_heading(line: &str) -> bool {
    let line = line.trim_start();
    let after = line.trim_start_matches('#');
    after.len() < line.len() && after.starts_with(' ')
}

fn is_tree(text: &str) -> bool {
    let drawn = text.chars().any(|c| ('\u{2500}'..='\u{257f}').contains(&c));
    drawn || text.lines().filter(|line| is_listed_path(line)).count() >= 2
}

fn is_listed_path(line: &str) -> bool {
    let entry = line.trim_start();
    if entry.len() == line.len() {
        return false;
    }
    let entry = entry
        .strip_prefix("- ")
        .or_else(|| entry.strip_prefix("* "))
        .unwrap_or(entry);
    let mut tokens = entry.split_whitespace();
    let Some(first) = tokens.next() else {
        return false;
    };
    let described = tokens.next().is_none_or(|next| ["#", "-", ":"].contains(&next));
    let file = first.rsplit_once('.').is_some_and(|(stem, end)| {
        !stem.is_empty() && (1..=5).contains(&end.len()) && end.chars().all(|c| c.is_ascii_alphabetic())
    });
    described && (first.contains('/') || file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_model::testdir::TestDir;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn repository() -> Result<(TestDir, Repository), Box<dyn std::error::Error>> {
        let dir = TestDir::new("core-overview")?;
        for folder in [
            "src/api",
            "src/store",
            "tests",
            ".kapel/template",
            "node_modules/hidden",
        ] {
            std::fs::create_dir_all(dir.join(folder))?;
        }
        std::fs::write(dir.join("src/store/db.py"), "")?;
        std::fs::write(dir.join("README.md"), "")?;
        let told = "task = 'a web shop for selling handmade soap'\ngoal = 'sell soap'\nin_scope = []\n\
                    out_of_scope = []\nscenarios = []\nconstraints = []\nunclear = []";
        std::fs::write(dir.join(DESCRIPTION), told)?;
        let read = Repository::read(&dir);
        Ok((dir, read))
    }

    #[test]
    fn headings_trees_names_and_the_description_are_overviews() -> Outcome {
        let (_dir, repo) = repository()?;
        let named = |names: &[&str]| Overview::Names(names.iter().map(|n| (*n).to_owned()).collect());
        let cases = [
            ("## Layout", Overview::Heading),
            ("src\n\u{251c}\u{2500}\u{2500} api", Overview::Tree),
            ("Layout:\n  app/main.py\n  app/store/", Overview::Tree),
            (
                "src/api serves, src/store keeps, tests check.",
                named(&["src/api", "src/store", "tests"]),
            ),
            ("`api`, `db.py` and README.md", named(&["README.md", "api", "db.py"])),
            ("This is a web shop for selling handmade soap.", Overview::Description),
        ];
        for (text, expected) in cases {
            assert_eq!(repo.overview(text), Some(expected), "{text}");
        }
        Ok(())
    }

    #[test]
    fn a_rule_that_names_one_or_two_places_is_not_an_overview() -> Outcome {
        let (_dir, repo) = repository()?;
        for text in [
            "All database access goes through one module.",
            "All database access goes through src/store/db.py, checked by tests.",
            "src/store and store are one place; hidden, nothing and nowhere do not count.",
            "Never log a password #1, sell soap politely.",
            "Run it twice:\n  first with an empty store\n  then again",
        ] {
            assert_eq!(repo.overview(text), None, "{text}");
        }
        Ok(())
    }
}
