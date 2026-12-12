//! Judge a red linter by the files the unit changes (R-112).

/// True when the linter output names tracked files and none of the changed ones.
pub fn only_old_files(output: &str, tracked: &[String], changed: &[String]) -> bool {
    let text = without_colours(output).replace('\\', "/");
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "\"'`()[]{}<>,:;=".contains(c))
        .map(|word| word.trim_end_matches('.'))
        .filter(|word| !word.is_empty())
        .collect();
    let names_any = |files: &[String]| words.iter().any(|word| files.iter().any(|file| names(word, file)));
    names_any(tracked) && !names_any(changed)
}

/// Remove terminal colour codes: ESC, `[`, numbers, `m`.
pub(crate) fn without_colours(output: &str) -> String {
    let mut parts = output.split("\x1b[");
    let mut text = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let rest = part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';' || c == ':');
        text.push_str(rest.strip_prefix('m').unwrap_or(rest));
    }
    text
}

fn names(word: &str, file: &str) -> bool {
    let ends_in = |long: &str, short: &str| long.strip_suffix(short).is_some_and(|head| head.ends_with('/'));
    word == file || ends_in(word, file) || ends_in(file, word)
}

#[cfg(test)]
mod tests {
    use super::only_old_files;

    fn judge(output: &str) -> bool {
        let tracked = ["src/old.rs".to_string(), "app/src/new.rs".to_string()];
        let changed = ["app/src/new.rs".to_string()];
        only_old_files(output, &tracked, &changed)
    }

    #[test]
    fn old_file_only_is_true() {
        assert!(judge("error: unused\n  --> src/old.rs:3:5"));
        assert!(judge("(\"C:\\work\\src\\old.rs\", line 3)"));
    }

    #[test]
    fn changed_file_is_false_however_it_is_named() {
        for name in ["app/src/new.rs", "/work/app/src/new.rs", "src/new.rs"] {
            assert!(!judge(&format!("src/old.rs:1: bad\n{name}:2: bad")));
        }
    }

    #[test]
    fn changed_file_is_found_next_to_punctuation_and_colours() {
        for text in [
            "see src/new.rs.",
            "file=src/new.rs",
            "src/new.rs; bad",
            "\x1b[1;31msrc/new.rs\x1b[0m",
            "src/\x1b[1mnew.rs\x1b[m",
        ] {
            assert!(!judge(&format!("src/old.rs:1: bad\n{text}")), "{text:?}");
        }
    }

    #[test]
    fn deleted_changed_file_is_false() {
        let tracked = ["src/old.rs".to_string()];
        let changed = ["src/gone.rs".to_string()];
        let output = "src/old.rs: cannot find src/gone.rs";
        assert!(!only_old_files(output, &tracked, &changed));
    }

    #[test]
    fn output_naming_no_file_is_false() {
        assert!(!judge("linter crashed: segmentation fault"));
        assert!(!judge(""));
    }
}
