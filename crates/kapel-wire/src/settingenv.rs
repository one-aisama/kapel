//! Hands the values of a system's settings to its check scripts as environment exports (R-144, R-145).

/// One `export KAPEL_SETTING_<NAME>=<value>` line per pair; a value with a character outside letters, digits and
/// `_.,-` is skipped.
pub fn export_block(values: &[(String, String)]) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_.,-".contains(c);
    let mut block = String::new();
    for (name, value) in values.iter().filter(|(_, value)| value.chars().all(safe)) {
        let name: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect();
        block.push_str(&format!("export KAPEL_SETTING_{name}={value}\n"));
    }
    block
}

/// The script with the block inserted after its leading comment and blank lines; an empty block changes nothing.
pub fn with_exports(script: &str, block: &str) -> String {
    if block.is_empty() {
        return script.to_string();
    }
    let mut head = 0;
    for line in script.split_inclusive('\n') {
        if !(line.trim().is_empty() || line.trim_start().starts_with('#')) {
            break;
        }
        head += line.len();
    }
    let (first, rest) = script.split_at(head);
    let gap = if first.is_empty() || first.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{first}{gap}{block}{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_mangled_and_an_unsafe_value_is_skipped() {
        let pair = |n: &str, v: &str| (n.to_string(), v.to_string());
        let values = [
            pair("dependency-audit", "high"),
            pair("a b", "x;rm"),
            pair("n", "1.5,2"),
        ];
        let want = "export KAPEL_SETTING_DEPENDENCY_AUDIT=high\nexport KAPEL_SETTING_N=1.5,2\n";
        assert_eq!(export_block(&values), want);
    }

    #[test]
    fn the_block_goes_after_the_leading_comments() {
        let got = with_exports("#!/bin/sh\n#kapel step: gate\n\ntrue\n", "export A=1\n");
        assert_eq!(got, "#!/bin/sh\n#kapel step: gate\n\nexport A=1\ntrue\n");
        assert_eq!(with_exports("true", ""), "true");
        assert_eq!(with_exports("#c", "export A=1\n"), "#c\nexport A=1\n");
    }
}
