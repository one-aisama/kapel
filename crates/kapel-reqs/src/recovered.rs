//! A requirement recovered from code carries one of three marks and links to the code (R-111).

use std::collections::HashSet;

/// How sure a recovered requirement is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Confirmed,
    Assumed,
    Gap,
}

/// One requirement recovered from code; `code` links look like `path:line` or `path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    pub id: String,
    pub text: String,
    pub mark: Mark,
    pub code: Vec<String>,
    /// The requirement of the requirements file the entry describes: the only link between them.
    pub requirement: Option<String>,
}

fn numbered(text: &str, prefix: &str, digits: usize) -> bool {
    text.strip_prefix(prefix)
        .is_some_and(|number| number.len() >= digits && number.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Names each problem of the items; an empty list means the items are sound.
pub fn check(items: &[Recovered]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        let id = &item.id;
        if !seen.insert(id.as_str()) {
            problems.push(format!("{id}: repeated id"));
        }
        if !numbered(id, "RC-", 1) {
            problems.push(format!(
                "{id}: a recovered id is RC-<number>, for example RC-001; name a requirement in requirement = \"R-NNN\""
            ));
        }
        if let Some(named) = item.requirement.as_ref().filter(|named| !numbered(named, "R-", 3)) {
            problems.push(format!("{id}: requirement '{named}' is not of the form R-NNN"));
        }
        if item.text.trim().is_empty() {
            problems.push(format!("{id}: blank text"));
        }
        if item.mark != Mark::Gap && item.code.is_empty() {
            problems.push(format!("{id}: no code link"));
        }
        for link in &item.code {
            let path = link.trim();
            if path.is_empty() || path.starts_with('/') || path.split(['/', ':']).any(|part| part == "..") {
                problems.push(format!("{id}: bad code link '{link}'"));
            }
        }
    }
    problems
}

/// Reads the items from TOML: an array of tables `req` with `id`, `text`, `mark`, `code` and `requirement`.
pub fn parse(text: &str) -> Result<Vec<Recovered>, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("not TOML: {e}"))?;
    let Some(reqs) = table.get("req").and_then(toml::Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut items = Vec::new();
    for req in reqs {
        let field = |name: &str| {
            req.get(name)
                .and_then(toml::Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let id = field("id");
        let mark = match field("mark").as_str() {
            "confirmed" => Mark::Confirmed,
            "assumed" => Mark::Assumed,
            "gap" => Mark::Gap,
            other => return Err(format!("{id}: unknown mark '{other}'")),
        };
        let code = req
            .get("code")
            .and_then(toml::Value::as_array)
            .map_or_else(Vec::new, |list| {
                list.iter()
                    .filter_map(toml::Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
        items.push(Recovered {
            id,
            text: field("text"),
            mark,
            code,
            requirement: req
                .get("requirement")
                .map(|named| named.as_str().map_or_else(|| named.to_string(), str::to_string)),
        });
    }
    Ok(items)
}

/// How many items are confirmed, assumed and gaps.
pub fn counts(items: &[Recovered]) -> (usize, usize, usize) {
    let of = |mark| items.iter().filter(|item| item.mark == mark).count();
    (of(Mark::Confirmed), of(Mark::Assumed), of(Mark::Gap))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, text: &str, mark: Mark, code: &[&str]) -> Recovered {
        Recovered {
            id: id.into(),
            text: text.into(),
            mark,
            code: code.iter().map(|c| c.to_string()).collect(),
            requirement: None,
        }
    }

    #[test]
    fn valid_file_parses_and_checks() {
        let src = "[[req]]\nid = \"RC-001\"\ntext = \"x\"\nmark = \"confirmed\"\ncode = [\"src/a.rs:3\"]\n\n[[req]]\nid = \"RC-002\"\ntext = \"y\"\nmark = \"gap\"\ncode = []\n";
        let items = parse(src).unwrap_or_default();
        assert_eq!(items.len(), 2);
        assert!(check(&items).is_empty());
        assert_eq!(counts(&items), (1, 0, 1));
    }

    #[test]
    fn blank_text_and_missing_link_and_repeat() {
        let items = [
            item("RC-001", " ", Mark::Assumed, &[]),
            item("RC-001", "t", Mark::Gap, &[]),
        ];
        let problems = check(&items);
        assert_eq!(problems.len(), 3);
        assert!(problems.iter().any(|p| p.contains("blank text")));
        assert!(problems.iter().any(|p| p.contains("no code link")));
        assert!(problems.iter().any(|p| p.contains("repeated id")));
    }

    #[test]
    fn bad_links() {
        for link in ["", "/etc/x", "../x.rs:1", "a/../b"] {
            assert_eq!(
                check(&[item("RC-001", "t", Mark::Confirmed, &[link])]).len(),
                1,
                "{link}"
            );
        }
    }

    #[test]
    fn unknown_mark_names_the_id() {
        let err = parse("[[req]]\nid = \"Z\"\ntext = \"t\"\nmark = \"maybe\"\n").unwrap_err();
        assert!(err.contains('Z'));
    }

    #[test]
    fn an_r_id_and_a_requirement_of_another_form_are_refused() {
        let refused = check(&[item("R-001", "t", Mark::Gap, &[])]);
        assert!(
            refused.len() == 1 && refused[0].contains("RC-001") && refused[0].contains("requirement = "),
            "{refused:?}"
        );
        for (named, sound) in [
            ("\"R-001\"", true),
            ("\"RC-001\"", false),
            ("\"R-1\"", false),
            ("1", false),
        ] {
            let text = format!("[[req]]\nid = \"RC-001\"\ntext = \"t\"\nmark = \"gap\"\nrequirement = {named}\n");
            let items = parse(&text).unwrap_or_default();
            assert_eq!(check(&items).is_empty(), sound, "{named}");
        }
    }
}
