//! Project kinds found by the analysis of an existing project, each marked confirmed or assumed (R-111).

use std::collections::HashSet;

use crate::recovered::Mark;

const KNOWN: [&str; 4] = ["ui", "database", "api", "web"];

/// One kind found in the project; `evidence` lists relative paths (`path` or `path:line`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindFinding {
    pub kind: String,
    pub mark: Mark,
    pub evidence: Vec<String>,
}

/// Names each problem of the findings; an empty list means the findings are sound.
pub fn check(findings: &[KindFinding]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = HashSet::new();
    for item in findings {
        let kind = &item.kind;
        if !KNOWN.contains(&kind.as_str()) {
            problems.push(format!("{kind}: unknown kind"));
        }
        if !seen.insert(kind.as_str()) {
            problems.push(format!("{kind}: repeated kind"));
        }
        if item.mark == Mark::Gap {
            problems.push(format!("{kind}: gap mark, a kind is found or not listed"));
        } else if item.evidence.is_empty() {
            problems.push(format!("{kind}: no evidence path"));
        }
        for link in &item.evidence {
            let path = link.trim();
            if path.is_empty() || path.starts_with('/') || path.split(['/', ':']).any(|part| part == "..") {
                problems.push(format!("{kind}: bad evidence path '{link}'"));
            }
        }
    }
    problems
}

/// Reads the findings from the text of `.kapel/kinds-found.toml` (array of tables `kind`).
pub fn parse(text: &str) -> Result<Vec<KindFinding>, String> {
    let doc: toml::Table = text.parse().map_err(|err| format!("bad kinds file: {err}"))?;
    let Some(list) = doc.get("kind") else {
        return Ok(Vec::new());
    };
    let list = list.as_array().ok_or("'kind' must be an array of tables")?;
    let mut findings = Vec::new();
    for entry in list {
        let name = entry.get("name").and_then(toml::Value::as_str).unwrap_or_default();
        let mark = match entry.get("mark").and_then(toml::Value::as_str).unwrap_or_default() {
            "confirmed" => Mark::Confirmed,
            "assumed" => Mark::Assumed,
            "gap" => Mark::Gap,
            other => return Err(format!("{name}: unknown mark '{other}'")),
        };
        let evidence = entry
            .get("evidence")
            .and_then(toml::Value::as_array)
            .map_or_else(Vec::new, |paths| {
                paths
                    .iter()
                    .filter_map(toml::Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
        findings.push(KindFinding {
            kind: name.to_string(),
            mark,
            evidence,
        });
    }
    Ok(findings)
}

/// Sorted names of the confirmed kinds; assumed ones wait for the owner's confirmation.
pub fn kinds_to_set(findings: &[KindFinding]) -> Vec<String> {
    let mut kinds: Vec<String> = findings
        .iter()
        .filter(|item| item.mark == Mark::Confirmed)
        .map(|item| item.kind.clone())
        .collect();
    kinds.sort();
    kinds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(kind: &str, mark: Mark, evidence: &[&str]) -> KindFinding {
        KindFinding {
            kind: kind.to_string(),
            mark,
            evidence: evidence.iter().map(|path| path.to_string()).collect(),
        }
    }

    #[test]
    fn valid_file_parses_and_checks() {
        let text = "[[kind]]\nname = \"web\"\nmark = \"confirmed\"\nevidence = [\"src/app.ts:3\"]\n\n[[kind]]\nname = \"api\"\nmark = \"assumed\"\nevidence = [\"src/routes\"]\n";
        let found = parse(text).unwrap_or_default();
        assert_eq!(found.len(), 2);
        assert!(check(&found).is_empty());
        assert_eq!(found[1], finding("api", Mark::Assumed, &["src/routes"]));
    }

    #[test]
    fn each_problem_is_named() {
        let unknown = check(&[finding("cli", Mark::Confirmed, &["a"])]);
        assert!(unknown[0].contains("unknown kind"));
        let twice = check(&[
            finding("ui", Mark::Confirmed, &["a"]),
            finding("ui", Mark::Assumed, &["b"]),
        ]);
        assert!(twice.iter().any(|p| p.contains("repeated kind")));
        let bare = check(&[finding("ui", Mark::Assumed, &[])]);
        assert!(bare[0].contains("no evidence path"));
        let gap = check(&[finding("ui", Mark::Gap, &[])]);
        assert!(gap[0].contains("gap mark"));
        assert!(check(&[finding("ui", Mark::Confirmed, &["../x"])])[0].contains("bad evidence path"));
        assert!(check(&[finding("ui", Mark::Confirmed, &["/etc/x"])])[0].contains("bad evidence path"));
    }

    #[test]
    fn bad_mark_is_an_error() {
        assert!(parse("[[kind]]\nname = \"ui\"\nmark = \"maybe\"\n").is_err());
    }

    #[test]
    fn only_confirmed_kinds_are_set() {
        let found = [
            finding("web", Mark::Confirmed, &["a"]),
            finding("api", Mark::Assumed, &["b"]),
            finding("database", Mark::Confirmed, &["c"]),
        ];
        assert_eq!(kinds_to_set(&found), vec!["database", "web"]);
    }

    #[test]
    fn empty_file_gives_no_kinds() {
        let found = parse("").unwrap_or_default();
        assert!(found.is_empty());
        assert!(kinds_to_set(&found).is_empty());
    }
}
