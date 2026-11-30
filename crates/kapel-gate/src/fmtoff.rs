//! Refuses an edit that turns formatting off (R-035).

/// Marker parts; joined at run time so this file does not contain the markers.
const MARKERS: [(&str, &str); 5] = [
    ("rustfmt", "::"),
    ("#![rust", "fmt"),
    ("rustfmt", "-"),
    ("fmt", ": off"),
    ("fmt", ": skip"),
];

/// Added lines of a unified diff that turn formatting off.
pub fn formatting_off_lines(diff: &str) -> Vec<String> {
    let markers: Vec<String> = MARKERS.iter().map(|(a, b)| format!("{a}{b}")).collect();
    diff.lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .filter(|line| markers.iter().any(|m| line.contains(m.as_str())))
        .map(str::to_string)
        .collect()
}

/// Ok when the diff turns no formatting off, else the offending lines.
pub fn check_formatting(diff: &str) -> Result<(), Vec<String>> {
    let lines = formatting_off_lines(diff);
    if lines.is_empty() { Ok(()) } else { Err(lines) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skip_attr() -> String {
        format!("#[{}{}skip]", "rustfmt", "::")
    }

    #[test]
    fn added_skip_attribute_is_red() {
        let line = format!("+{}", skip_attr());
        let diff = format!("@@ -1 +1,2 @@\n fn a() {{}}\n{line}\n");
        assert_eq!(check_formatting(&diff), Err(vec![line]));
    }

    #[test]
    fn removed_and_context_lines_are_ignored() {
        let attr = skip_attr();
        let diff = format!("-{attr}\n {attr}\n+fn a() {{}}\n");
        assert_eq!(check_formatting(&diff), Ok(()));
    }

    #[test]
    fn clean_diff_passes() {
        assert_eq!(check_formatting("+let x = 1;\n+let y = 2;\n"), Ok(()));
    }

    #[test]
    fn header_is_ignored() {
        let diff = format!("+++ b/{}\n+let x = 1;\n", skip_attr());
        assert!(formatting_off_lines(&diff).is_empty());
    }
}
