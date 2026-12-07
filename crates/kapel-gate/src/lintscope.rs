//! Judge a red linter by the files the unit changes (R-112).

/// True when the linter output names tracked files and none of the changed ones.
pub fn only_old_files(output: &str, tracked: &[String], changed: &[String]) -> bool {
    let text = output.replace('\\', "/");
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "\"'`()[]{}<>,:".contains(c))
        .filter(|word| !word.is_empty())
        .collect();
    let names_any = |files: &[String]| words.iter().any(|word| files.iter().any(|file| names(word, file)));
    names_any(tracked) && !names_any(changed)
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
