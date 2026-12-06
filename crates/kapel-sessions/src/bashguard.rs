//! Bash guard: a command may not name a path outside the write roots (R-057, R-016).

use kapel_device::card::Os;
use std::path::{Path, PathBuf};

use crate::writeguard::check_write_on;

/// Why a command was refused; holds the offending word.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BashRefused {
    #[error("path is home-relative: {0}")]
    Home(String),
    #[error("path is outside the worktrees: {0}")]
    Outside(String),
    #[error("path climbs above its start through ..: {0}")]
    Escape(String),
}

/// Characters that end a word, besides whitespace.
const SEPARATORS: &str = ";|&<>()`=,";

/// Whether the word starts with a drive letter, `:` and a separator.
fn starts_with_drive(word: &str) -> bool {
    matches!(word.as_bytes(), [d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic())
}

/// The drive form of a Git-Bash word: `/c/rest` or `/cygdrive/c/rest` becomes `C:/rest`.
fn git_bash_drive(word: &str) -> Option<String> {
    let rest = word.strip_prefix("/cygdrive").unwrap_or(word).strip_prefix('/')?;
    let (drive, tail) = rest.split_at_checked(1)?;
    let letter = drive.chars().next().filter(char::is_ascii_alphabetic)?;
    (tail.is_empty() || tail.starts_with('/')).then(|| {
        format!(
            "{}:{}",
            letter.to_ascii_uppercase(),
            if tail.is_empty() { "/" } else { tail }
        )
    })
}

/// The path glued to a short option, as in `-o/etc/a`; any other word is returned whole.
fn unglued(os: Os, word: &str) -> &str {
    let mut chars = word.chars();
    if chars.next() != Some('-') || !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return word;
    }
    let rest = chars.as_str().trim_start_matches(['{', '@']);
    let is_path = ["/", "~", "$HOME", "${HOME}", "..", "./"]
        .iter()
        .any(|start| rest.starts_with(start));
    // A Windows device also starts a path with a backslash, a drive and a separator, or `.\`.
    let is_path = is_path
        || (os == Os::Windows && (rest.starts_with('\\') || rest.starts_with(".\\") || starts_with_drive(rest)));
    if is_path { rest } else { word }
}

/// Whether the parts of a relative path ever climb above the place where it starts.
fn climbs_above_start(os: Os, word: &str) -> bool {
    let mut depth = 0_usize;
    for part in word.split(|c: char| c == '/' || (os == Os::Windows && c == '\\')) {
        match part {
            "" | "." => {}
            ".." => match depth.checked_sub(1) {
                Some(above) => depth = above,
                None => return true,
            },
            _ => depth += 1,
        }
    }
    false
}

/// Refuses a command whose text names a home-relative path, an absolute path outside the
/// roots (only exactly `/dev/null` is exempt), or a relative path that climbs above its start
/// through `..`: the working directory of the command is unknown, so any such climb is refused.
/// A path glued to a short option (`-o/etc/a`, `-C..`) is checked like a word of its own; on
/// Windows such a path may also start with a backslash, a drive (`-oC:\a`) or `.\`.
/// A comma separates words, leading `{` and `@` are removed from a word (`{/etc/a,b}`,
/// `@/etc/a`) and from the text glued to a short option (`-d@/etc/a`), and the `$` of a dollar
/// quote (`$'..'`, `$".."`) is dropped.
///
/// This is a lexical check of the command text, not a shell parser. It cannot see variables
/// other than `HOME`, paths computed by programs, links on disk, a path after `:` inside a
/// word (`PATH=a:/b`), escape sequences inside dollar quotes, or Windows drive-relative
/// words such as `C:x`.
///
/// The text and its paths are read by the rules of the OS of the session's device (R-057).
pub fn check_command_on(os: Os, command: &str, roots: &[PathBuf]) -> Result<(), BashRefused> {
    // On Windows the backslash separates paths, so it stays.
    let text: String = command
        .replace("$'", "'")
        .replace("$\"", "\"")
        .chars()
        .filter(|&c| !matches!(c, '\'' | '"') && (os == Os::Windows || c != '\\'))
        .collect();
    for word in text.split(|c: char| c.is_whitespace() || SEPARATORS.contains(c)) {
        let word = unglued(os, word.trim_start_matches(['{', '@']));
        if ["~", "$HOME", "${HOME}"].iter().any(|home| word.starts_with(home)) {
            return Err(BashRefused::Home(word.to_string()));
        }
        let rooted = match os {
            Os::Windows => starts_with_drive(word) || word.starts_with(['/', '\\']),
            Os::Linux | Os::Macos => word.starts_with('/'),
        };
        if rooted {
            let converted = git_bash_drive(word).filter(|_| os == Os::Windows);
            let checked = converted.as_deref().unwrap_or(word);
            if word != "/dev/null" && check_write_on(os, Path::new(checked), roots).is_err() {
                return Err(BashRefused::Outside(word.to_string()));
            }
        } else if climbs_above_start(os, word) {
            return Err(BashRefused::Escape(word.to_string()));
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

    /// `check_command_on` by the rules of the system the tests run on.
    fn check_command(command: &str, roots: &[PathBuf]) -> Result<(), BashRefused> {
        let os = if cfg!(windows) { Os::Windows } else { Os::Linux };
        check_command_on(os, command, roots)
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
            for os in [Os::Linux, Os::Macos] {
                let got = check_command_on(os, command, &[PathBuf::from("/repo/wt/U-1")]);
                assert_eq!(got, Err(BashRefused::Outside("/etc/a".into())), "{command}");
            }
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
    fn climbing_above_the_start_is_refused() {
        for word in ["..", "../x", "a/../../x", "./../x", ".//../x"] {
            let got = check_command(&format!("cat {word}"), &roots());
            assert_eq!(got, Err(BashRefused::Escape(word.into())), "{word}");
        }
    }

    #[test]
    fn dots_that_stay_below_the_start_pass() {
        for command in ["cat a/../b", "cat ./a/b/../../c", "git log main..HEAD", "ls ..."] {
            assert_eq!(check_command(command, &roots()), Ok(()), "{command}");
        }
    }

    fn windows(command: &str) -> Result<(), BashRefused> {
        check_command_on(Os::Windows, command, &[PathBuf::from(r"C:\repo")])
    }

    #[test]
    fn climbing_through_backslashes_is_refused_only_on_windows() {
        let got = windows(r"type a\..\..\x");
        assert_eq!(got, Err(BashRefused::Escape(r"a\..\..\x".into())));
        for os in [Os::Linux, Os::Macos] {
            assert_eq!(check_command_on(os, r"type a\..\..\x", &[]), Ok(()));
        }
    }

    #[test]
    fn windows_rooted_paths_are_checked_against_the_roots() {
        for command in [r"type C:\repo\a", "type c:/REPO/a"] {
            assert_eq!(windows(command), Ok(()), "{command}");
        }
        for word in [r"C:\other\a", "C:/other/a", r"\repo\a", "/repo/a", r"\\host\share\a"] {
            let got = windows(&format!("type {word}"));
            assert_eq!(got, Err(BashRefused::Outside(word.into())), "{word}");
        }
    }

    #[test]
    fn git_bash_forms_of_the_root_are_read_as_drive_paths() {
        let check = |command: &str| check_command_on(Os::Windows, command, &[PathBuf::from("C:/work/unit")]);
        for command in [
            "cat /c/work/unit/a",
            "cat /C/work/unit/a",
            "cat /cygdrive/c/work/unit/a",
            r"cat C:\work\unit\a",
            "cat /c/work/unit/../unit/a",
        ] {
            assert_eq!(check(command), Ok(()), "{command}");
        }
        for word in [
            "/c/work/other",
            "/d/work/unit",
            "/other/x",
            "/cygdrive/d/work/unit",
            "/c",
        ] {
            assert_eq!(
                check(&format!("cat {word}")),
                Err(BashRefused::Outside(word.into())),
                "{word}"
            );
        }
        assert_eq!(
            check_command_on(Os::Linux, "cat /c/work/unit/a", &[]),
            Err(BashRefused::Outside("/c/work/unit/a".into()))
        );
    }

    #[test]
    fn drive_and_backslash_words_are_not_rooted_outside_windows() {
        for os in [Os::Linux, Os::Macos] {
            for command in ["type C:/other/a", r"type C:\other\a", r"type \other"] {
                assert_eq!(check_command_on(os, command, &[]), Ok(()), "{command}");
            }
        }
    }

    #[test]
    fn path_glued_to_a_short_option_is_checked() {
        let outside = |word: &str| BashRefused::Outside(word.into());
        let home = |word: &str| BashRefused::Home(word.into());
        for (command, refused) in [
            ("cc -o/etc/a", outside("/etc/a")),
            ("tool -o~/a", home("~/a")),
            ("tool -o$HOME/a", home("$HOME/a")),
            ("tool -o${HOME}/a", home("${HOME}/a")),
            ("git -C.. log", BashRefused::Escape("..".into())),
        ] {
            assert_eq!(check_command(command, &roots()), Err(refused), "{command}");
        }
    }

    #[test]
    fn windows_paths_glued_to_a_short_option_are_checked() {
        let outside = |word: &str| BashRefused::Outside(word.into());
        let escape = |word: &str| BashRefused::Escape(word.into());
        for (command, refused) in [
            (r"tool -oC:\other\a", outside(r"C:\other\a")),
            (r"tool -o\other\a", outside(r"\other\a")),
            (r"tool -o..\x", escape(r"..\x")),
            (r"tool -o.\..\x", escape(r".\..\x")),
        ] {
            assert_eq!(windows(command), Err(refused), "{command}");
        }
        for command in [r"tool -oC:\repo\a", r"cc -Isrc\include"] {
            assert_eq!(windows(command), Ok(()), "{command}");
        }
    }

    #[test]
    fn other_dash_words_pass() {
        for command in ["cc -Isrc/include", "cc -I./a", "tool --o/etc/a", "tool -1/etc/a"] {
            assert_eq!(check_command(command, &roots()), Ok(()), "{command}");
        }
    }

    #[test]
    fn dot_slash_glued_to_a_short_option_is_checked() {
        let got = check_command("cc -o./../x", &roots());
        assert_eq!(got, Err(BashRefused::Escape("./../x".into())));
    }

    #[test]
    fn brace_lists_are_checked() {
        let got = check_command("cat {/etc/a,b}", &roots());
        assert_eq!(got, Err(BashRefused::Outside("/etc/a".into())));
        let got = check_command("cat {x,~/a}", &roots());
        assert_eq!(got, Err(BashRefused::Home("~/a}".into())));
    }

    #[test]
    fn at_file_arguments_are_checked() {
        let got = check_command("curl -d @/etc/a", &roots());
        assert_eq!(got, Err(BashRefused::Outside("/etc/a".into())));
        let got = check_command("curl -d @~/a", &roots());
        assert_eq!(got, Err(BashRefused::Home("~/a".into())));
        assert_eq!(check_command("npm i @types/node", &roots()), Ok(()));
    }

    #[test]
    fn at_and_brace_paths_glued_to_a_short_option_are_checked() {
        for command in ["curl -d@/etc/a", "tool -o{/etc/a,b}"] {
            let got = check_command(command, &roots());
            assert_eq!(got, Err(BashRefused::Outside("/etc/a".into())), "{command}");
        }
        let got = check_command("curl -d@~/a", &roots());
        assert_eq!(got, Err(BashRefused::Home("~/a".into())));
        for command in ["curl -d@data.json", "cc -I./a"] {
            assert_eq!(check_command(command, &roots()), Ok(()), "{command}");
        }
    }

    #[test]
    fn dollar_quotes_are_checked() {
        for command in ["cat $'/etc/a'", "cat $\"/etc/a\""] {
            let got = check_command(command, &roots());
            assert_eq!(got, Err(BashRefused::Outside("/etc/a".into())), "{command}");
        }
    }

    #[test]
    fn empty_roots_refuse_every_absolute_path() {
        let word = repo("wt/U-1/a.rs").display().to_string();
        let got = check_command(&format!("cat {word}"), &[]);
        assert_eq!(got, Err(BashRefused::Outside(word)));
    }
}
