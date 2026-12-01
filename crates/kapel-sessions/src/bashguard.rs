//! Bash guard: a command may not name a path outside the write roots (R-057, R-016).

use std::path::{Path, PathBuf};

use crate::writeguard::check_write;

/// Why a command was refused; holds the offending word.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BashRefused {
    #[error("path is home-relative: {0}")]
    Home(String),
    #[error("path is outside the worktrees: {0}")]
    Outside(String),
}

/// Characters that end a word, besides whitespace.
const SEPARATORS: &str = ";|&<>()`=";

/// Refuses a command whose text names a home-relative path, or an absolute path outside the
/// roots; only exactly `/dev/null` is exempt.
///
/// This is a lexical check of the command text, not a shell parser. It cannot see variables
/// other than `HOME`, paths computed by programs, or links on disk. Relative paths pass,
/// including those that leave the roots through `..`.
pub fn check_command(command: &str, roots: &[PathBuf]) -> Result<(), BashRefused> {
    // On Windows the backslash separates paths, so it stays.
    let text: String = command
        .chars()
        .filter(|&c| !matches!(c, '\'' | '"') && (cfg!(windows) || c != '\\'))
        .collect();
    for word in text.split(|c: char| c.is_whitespace() || SEPARATORS.contains(c)) {
        if ["~", "$HOME", "${HOME}"].iter().any(|home| word.starts_with(home)) {
            return Err(BashRefused::Home(word.to_string()));
        }
        let path = Path::new(word);
        let rooted = word.starts_with('/') || (cfg!(windows) && word.starts_with('\\')) || path.is_absolute();
        if rooted && word != "/dev/null" && check_write(path, roots).is_err() {
            return Err(BashRefused::Outside(word.to_string()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repository root of the tests, absolute on the current system.
    fn repo(rest: &str) -> PathBuf {
        Path::new(if cfg!(windows) { r"C:\repo" } else { "/repo" }).join(rest)
    }

    fn roots() -> Vec<PathBuf> {
        vec![repo("wt/U-1")]
    }

    #[test]
    fn relative_paths_and_url_pass() {
        for command in ["cargo test -p a", "cat src/a.rs ./b", "curl https://example.com/etc/a"] {
            assert_eq!(check_command(command, &roots()), Ok(()), "{command}");
        }
    }

    #[test]
    fn absolute_path_inside_a_root_passes() {
        let command = format!("cat {}", repo("wt/U-1/a.rs").display());
        assert_eq!(check_command(&command, &roots()), Ok(()));
    }

    #[test]
    fn absolute_path_outside_the_roots_is_refused() {
        let word = repo("a.rs").display().to_string();
        let got = check_command(&format!("cat {word}"), &roots());
        assert_eq!(got, Err(BashRefused::Outside(word)));
    }

    #[cfg(not(windows))]
    #[test]
    fn hidden_outside_paths_are_refused() {
        for command in [
            "echo x >/etc/a",
            "tool --out=/etc/a",
            "X=/etc/a",
            "cat '/etc/a'",
            "cat \"/etc/a\"",
            "cat /et''c/a",
            r"cat /et\c/a",
            "echo $(cat /etc/a)",
            "echo `cat /etc/a`",
            "true;/etc/a",
            "true|/etc/a",
            "true&&/etc/a",
            "cat </etc/a",
        ] {
            let got = check_command(command, &roots());
            assert_eq!(got, Err(BashRefused::Outside("/etc/a".into())), "{command}");
        }
    }

    #[test]
    fn home_relative_words_are_refused() {
        for word in ["~", "~/a", "$HOME/a", "${HOME}/a"] {
            let got = check_command(&format!("ls {word}"), &roots());
            assert_eq!(got, Err(BashRefused::Home(word.into())));
        }
    }

    #[test]
    fn only_exactly_dev_null_is_exempt() {
        assert_eq!(check_command("ls a 2>/dev/null", &roots()), Ok(()));
        let got = check_command("ls >/dev/null2", &roots());
        assert_eq!(got, Err(BashRefused::Outside("/dev/null2".into())));
    }

    #[test]
    fn empty_roots_refuse_every_absolute_path() {
        let word = repo("wt/U-1/a.rs").display().to_string();
        let got = check_command(&format!("cat {word}"), &[]);
        assert_eq!(got, Err(BashRefused::Outside(word)));
    }
}
