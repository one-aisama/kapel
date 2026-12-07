//! The sensitive paths of a project: which changed files touch them and which names are refused.

/// Whether a changed path equals a sensitive path or lies under a sensitive folder prefix.
pub fn touches_sensitive(changed: &[String], sensitive: &[String]) -> bool {
    changed.iter().any(|path| {
        sensitive
            .iter()
            .any(|mark| path == mark || (mark.ends_with('/') && path.starts_with(mark.as_str())))
    })
}

/// Refuses a blank path, an absolute one and one with a `..` part; names the first refused path.
pub fn check_paths(paths: &[String]) -> Result<(), String> {
    for path in paths {
        let blank = path.trim().is_empty();
        if blank || path.starts_with(['/', '\\']) || path.split(['/', '\\']).any(|part| part == "..") {
            return Err(format!(
                "sensitive path {path:?} is not a relative path inside the project"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn a_folder_prefix_and_an_exact_file_are_touched() {
        let sensitive = list(&["src/auth/", "src/crypto.rs"]);
        assert!(touches_sensitive(&list(&["src/auth/login.rs"]), &sensitive));
        assert!(touches_sensitive(&list(&["a.rs", "src/crypto.rs"]), &sensitive));
    }

    #[test]
    fn a_sibling_with_the_same_name_start_and_no_lists_are_not_touched() {
        let sensitive = list(&["src/auth/", "src/crypto.rs"]);
        assert!(!touches_sensitive(
            &list(&["src/authors/x.rs", "src/crypto.rs.bak"]),
            &sensitive
        ));
        assert!(!touches_sensitive(&[], &sensitive));
        assert!(!touches_sensitive(&list(&["src/auth/x.rs"]), &[]));
    }

    #[test]
    fn bad_paths_are_refused_by_name() {
        assert_eq!(check_paths(&list(&["src/auth/", "src/crypto.rs"])), Ok(()));
        for bad in ["", "  ", "/etc/keys", "src/../x", "\\keys"] {
            let error = check_paths(&list(&["src/ok.rs", bad])).err().unwrap_or_default();
            assert!(error.contains(&format!("{bad:?}")), "{bad}: {error}");
        }
    }
}
