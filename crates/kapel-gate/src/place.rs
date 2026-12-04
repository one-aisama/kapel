//! Findings of a check with their place, read from its output (R-145).

/// Where a finding is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Line { file: String, line: u32 },
    File(String),
    Package(String),
    Unknown,
}

/// One finding of a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub place: Place,
    pub text: String,
}

/// Findings in the output of a check, in order: the lines `finding: <place> | <text>`.
/// Other lines are ignored. A finding line that lacks the place or the text has the
/// place `Unknown` and keeps what it says as the text.
pub fn findings(output: &str) -> Vec<Finding> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("finding:"))
        .map(finding_of)
        .collect()
}

fn finding_of(rest: &str) -> Finding {
    let (place, text) = rest.split_once('|').unwrap_or(("", rest));
    let (place, text) = match (place.trim(), text.trim()) {
        ("", text) => (Place::Unknown, text),
        (place, "") => (Place::Unknown, place),
        (place, text) => (place_of(place), text),
    };
    Finding {
        place,
        text: text.to_string(),
    }
}

/// The place a finding line names: `package <name>`, `file:line`, `file:line:column`
/// or a file. Line 0 is no line, and `package` without a name is no place.
fn place_of(place: &str) -> Place {
    if place == "package" {
        return Place::Unknown;
    }
    if let Some(name) = place.strip_prefix("package ") {
        return Place::Package(name.trim().to_string());
    }
    if let Some((head, last)) = numbered(place) {
        // With two numbers the last one is the column.
        let (file, line) = numbered(head).unwrap_or((head, last));
        let file = file.to_string();
        return match line {
            0 => Place::File(file),
            line => Place::Line { file, line },
        };
    }
    Place::File(place.to_string())
}

/// `<head>:<number>` split at the last colon, when the head is not empty.
fn numbered(place: &str) -> Option<(&str, u32)> {
    let (head, number) = place.rsplit_once(':')?;
    if head.is_empty() {
        return None;
    }
    Some((head, number.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(place: Place, text: &str) -> Finding {
        let text = text.to_string();
        Finding { place, text }
    }

    fn at(file: &str, line: u32) -> Place {
        let file = file.to_string();
        Place::Line { file, line }
    }

    #[test]
    fn each_kind_of_place_is_read_in_order() {
        let output = "finding: src/a.rs:12 | long line\n\
                      finding: src/b.rs | no purpose line\n\
                      finding: package serde | old version | see notes\n";
        let expected = vec![
            finding(at("src/a.rs", 12), "long line"),
            finding(Place::File("src/b.rs".to_string()), "no purpose line"),
            finding(Place::Package("serde".to_string()), "old version | see notes"),
        ];
        assert_eq!(findings(output), expected);
    }

    #[test]
    fn colon_without_a_line_number_stays_in_the_file() {
        let output = "finding: C:\\src\\a.rs | x\nfinding: C:\\src\\a.rs:7 | y\n";
        let expected = vec![
            finding(Place::File("C:\\src\\a.rs".to_string()), "x"),
            finding(at("C:\\src\\a.rs", 7), "y"),
        ];
        assert_eq!(findings(output), expected);
    }

    #[test]
    fn other_lines_are_ignored() {
        let output = "running 3 tests\n\nnote: finding: a.rs | x\nfindings: 0\n";
        assert_eq!(findings(output), Vec::new());
    }

    #[test]
    fn line_without_place_or_text_is_kept_as_unknown() {
        let output = "finding: something is off\nfinding:  | no place\n\
                      finding: a.rs:3 | \nfinding:\n";
        let expected = vec![
            finding(Place::Unknown, "something is off"),
            finding(Place::Unknown, "no place"),
            finding(Place::Unknown, "a.rs:3"),
            finding(Place::Unknown, ""),
        ];
        assert_eq!(findings(output), expected);
    }

    #[test]
    fn windows_line_ends_are_not_part_of_a_finding() {
        let output = "ok\r\nfinding: a.rs:1 | x\r\nfinding: package p | y\r\n";
        let expected = vec![
            finding(at("a.rs", 1), "x"),
            finding(Place::Package("p".to_string()), "y"),
        ];
        assert_eq!(findings(output), expected);
    }

    #[test]
    fn column_is_not_read_as_the_line() {
        let output = "finding: src/a.rs:12:5 | x\nfinding: C:\\src\\a.rs:7:1 | y\n";
        let expected = vec![finding(at("src/a.rs", 12), "x"), finding(at("C:\\src\\a.rs", 7), "y")];
        assert_eq!(findings(output), expected);
    }

    #[test]
    fn line_zero_leaves_the_file() {
        let output = "finding: a.rs:0 | x\nfinding: a.rs:0:4 | y\n";
        let file = Place::File("a.rs".to_string());
        let expected = vec![finding(file.clone(), "x"), finding(file, "y")];
        assert_eq!(findings(output), expected);
    }

    #[test]
    fn package_without_a_name_is_an_unknown_place() {
        let output = "finding: package | old version\nfinding: package   | y\n\
                      finding: package  | \n";
        let expected = vec![
            finding(Place::Unknown, "old version"),
            finding(Place::Unknown, "y"),
            finding(Place::Unknown, "package"),
        ];
        assert_eq!(findings(output), expected);
    }
}
