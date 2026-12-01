//! Weakened types in a diff, found by recorded signs (R-052).

use std::path::Path;

use crate::diff::{FileDiff, Line};

/// A recorded sign: in files with this extension the pattern means a type was widened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeSign {
    pub extension: String,
    pub pattern: String,
}

/// An added line that widens a type; `line` is its number in the new file.
#[derive(Debug, PartialEq, Eq)]
pub struct TypeWeakening {
    pub path: String,
    pub line: u32,
    pub pattern: String,
}

/// The signs of the top type `any` of TypeScript.
pub fn default_signs() -> Vec<TypeSign> {
    let mut signs = Vec::new();
    for extension in ["ts", "tsx"] {
        for pattern in [": any", "as any", "<any>", "any[]"] {
            signs.push(TypeSign {
                extension: extension.to_string(),
                pattern: pattern.to_string(),
            });
        }
    }
    signs
}

/// The added lines that make a sign more frequent in their file than before.
pub fn weakened_types(diff: &[FileDiff], signs: &[TypeSign]) -> Vec<TypeWeakening> {
    let mut found = Vec::new();
    for file in diff {
        // A deleted file has no new path.
        let Some(path) = &file.new_path else {
            continue;
        };
        let extension = Path::new(path).extension();
        for sign in signs {
            if extension.is_none_or(|e| e != sign.extension.as_str()) {
                continue;
            }
            let count = |line: &Line| matches(&line.text, &sign.pattern);
            let added: usize = file.added.iter().map(count).sum();
            let removed: usize = file.removed.iter().map(count).sum();
            let net = added.saturating_sub(removed);
            let carriers: Vec<&Line> = file.added.iter().filter(|l| count(l) > 0).collect();
            let first = carriers.len().saturating_sub(net);
            found.extend(carriers.iter().skip(first).map(|line| TypeWeakening {
                path: path.clone(),
                line: line.number,
                pattern: sign.pattern.clone(),
            }));
        }
    }
    found
}

/// The exit code of the check: 0 when nothing was found, 1 otherwise.
pub fn type_check_exit(found: &[TypeWeakening]) -> i32 {
    i32::from(!found.is_empty())
}

/// Whole-token matches of the pattern in the line, up to a `//` comment; a blank pattern has none.
fn matches(text: &str, pattern: &str) -> usize {
    if pattern.trim().is_empty() {
        return 0;
    }
    let code = text.split_once("//").map_or(text, |(code, _)| code);
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$');
    code.match_indices(pattern)
        .filter(|&(at, _)| {
            let (before, rest) = code.split_at(at);
            let after = rest.strip_prefix(pattern).and_then(|a| a.chars().next());
            let extends_start = word(before.chars().next_back()) && word(pattern.chars().next());
            let extends_end = word(after) && word(pattern.chars().next_back());
            !extends_start && !extends_end
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::parse_diff;

    fn check(path: &str, old: &str, new: &str) -> Vec<TypeWeakening> {
        let diff = format!("--- a/{path}\n+++ b/{path}\n@@ -3 +7 @@\n-{old}\n+{new}\n");
        weakened_types(&parse_diff(&diff).unwrap(), &default_signs())
    }

    #[test]
    fn replacing_a_type_with_any_is_red() {
        let found = check("a.ts", "let x: number;", "let x: any;");
        let expected = TypeWeakening {
            path: "a.ts".to_string(),
            line: 7,
            pattern: ": any".to_string(),
        };
        assert_eq!(type_check_exit(&found), 1);
        assert_eq!(found, [expected]);
    }

    #[test]
    fn a_net_increase_reports_the_last_added_carriers() {
        let diff = "--- a/a.ts\n+++ b/a.ts\n@@ -3 +7,3 @@\n-let a: any;\n\
                    +let a: any;\n+let b: any;\n+let c: any;\n";
        let found = weakened_types(&parse_diff(diff).unwrap(), &default_signs());
        let at = |line| TypeWeakening {
            path: "a.ts".to_string(),
            line,
            pattern: ": any".to_string(),
        };
        assert_eq!(found, [at(8), at(9)]);
    }

    #[test]
    fn a_deleted_file_gives_no_findings_and_hides_none() {
        let deleted = "--- a/gone.ts\n+++ /dev/null\n@@ -1,2 +0,0 @@\n\
                       -let a: any;\n-let b: any;\n";
        let alone = weakened_types(&parse_diff(deleted).unwrap(), &default_signs());
        assert_eq!(alone, []);
        let both = format!("{deleted}--- a/a.ts\n+++ b/a.ts\n@@ -0,0 +1 @@\n+let c: any;\n");
        let found = weakened_types(&parse_diff(&both).unwrap(), &default_signs());
        let expected = TypeWeakening {
            path: "a.ts".to_string(),
            line: 1,
            pattern: ": any".to_string(),
        };
        assert_eq!(found, [expected]);
    }

    #[test]
    fn unchanged_moved_line_is_green() {
        let found = check("a.ts", "let x: any;", "  let x: any;");
        assert_eq!(type_check_exit(&found), 0);
    }

    #[test]
    fn anyone_is_no_match() {
        let new = "let x: anyone = y as anyType; has any; company[]; // z as any";
        assert_eq!(check("a.ts", "let x: number;", new), []);
    }

    #[test]
    fn an_empty_pattern_is_no_match() {
        let diff = parse_diff("--- a/a.ts\n+++ b/a.ts\n@@ -0,0 +1,2 @@\n+let x: any;\n+\n").unwrap();
        let sign = TypeSign {
            extension: "ts".to_string(),
            pattern: String::new(),
        };
        assert_eq!(weakened_types(&diff, &[sign]), []);
    }

    #[test]
    fn a_pattern_of_only_white_space_is_no_match() {
        let diff = "--- a/a.ts\n+++ b/a.ts\n@@ -0,0 +1,2 @@\n\
                    +    let x = 1;\n+\tlet y = 2;\n";
        let signs = [" ", "    ", "\t"].map(|pattern| TypeSign {
            extension: "ts".to_string(),
            pattern: pattern.to_string(),
        });
        assert_eq!(weakened_types(&parse_diff(diff).unwrap(), &signs), []);
    }

    #[test]
    fn another_extension_is_no_match() {
        assert_eq!(check("a.rs", "let x: u8;", "let x: any;"), []);
    }
}
