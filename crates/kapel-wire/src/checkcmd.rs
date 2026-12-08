//! Decides whether a unit's check is a command the core can start (R-058, R-051).

use std::path::Path;
#[cfg(unix)]
use std::process::Command;

/// The one place that decides what a check is: a non-blank line that `bash -n` parses, whose
/// first command word (after leading `VAR=value` assignments and `(`, `{`, `!`) is a bash builtin, keyword, function or
/// program on the PATH, or (with a slash) an existing executable file.
pub fn startable(check: &str) -> Result<(), String> {
    startable_in(check, None)
}

/// Like [`startable`], but a first word with a slash that is not absolute is looked up in `project_folder`; with no
/// local folder such a word is accepted and the gate judges it.
pub fn startable_in(check: &str, project_folder: Option<&Path>) -> Result<(), String> {
    if check.trim().is_empty() {
        return Err("A check must be a command, but this check is blank.".to_string());
    }
    #[cfg(unix)]
    {
        let parsed = Command::new("bash").arg("-n").arg("-c").arg(check).output();
        if !parsed.is_ok_and(|out| out.status.success()) {
            return Err(format!(
                "The check `{check}` is not valid shell syntax: a check must be a command, and prose belongs to the text of the unit."
            ));
        }
    }
    let word = first_word(check);
    if word.contains('/') && !Path::new(word).is_absolute() {
        let Some(folder) = project_folder else {
            return Ok(());
        };
        return match known_word(&folder.join(word).to_string_lossy()) {
            true => Ok(()),
            false if folder.join(word).is_file() => Err(format!(
                "The first word `{word}` of the check is a file of the project that is not executable: start it through its interpreter, for example `bash {word} ...`"
            )),
            false => Err(format!(
                "The first word `{word}` of the check: no such file in the project."
            )),
        };
    }
    if known_word(word) {
        return Ok(());
    }
    let mut refusal = format!(
        "The first word `{word}` of the check is not a program, so a check must be a command, and prose belongs to the text of the unit. Programs on this device: {}.",
        device_programs()
    );
    let versioned = format!("{word}3");
    if known_word(&versioned) {
        refusal.push_str(&format!(" The device has no `{word}`: use `{versioned}` instead."));
    }
    Err(refusal)
}

/// The common build programs found on the PATH of this device, as one comma separated line.
pub fn device_programs() -> String {
    const COMMON: [&str; 15] = [
        "python3", "python", "node", "npm", "cargo", "go", "make", "pytest", "pip", "pip3", "deno", "bun", "mvn",
        "gradle", "dotnet",
    ];
    let found: Vec<&str> = COMMON.into_iter().filter(|name| known_word(name)).collect();
    found.join(", ")
}

fn first_word(check: &str) -> &str {
    let mut rest = check;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || "({!".contains(c));
        let (word, tail) = rest.split_at(word_end(rest));
        if !is_assignment(word) {
            return word;
        }
        rest = tail.trim_start_matches(|c: char| c.is_whitespace() || ";&|)".contains(c));
    }
}

/// Where the word at the start of `text` ends: quotes, escapes, `$(..)` and `=(..)` stay inside.
fn word_end(text: &str) -> usize {
    let mut quote = None;
    let mut depth = 0usize;
    let mut previous = ' ';
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => {
                chars.next();
            }
            (Some(open), _) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(c),
            (None, '(') if depth > 0 || matches!(previous, '$' | '=') => depth += 1,
            (None, ')') if depth > 0 => depth -= 1,
            (None, _) if depth == 0 && (c.is_whitespace() || ";&|()<>".contains(c)) => return at,
            (None, _) => {}
        }
        previous = c;
    }
    text.len()
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

#[cfg(unix)]
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn known_word(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    if word.contains(['/', '\\']) {
        return std::path::Path::new(word).is_file();
    }
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".exe;.cmd;.bat;.com".to_string());
    let mut names = vec![word.to_string()];
    names.extend(
        pathext
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| format!("{word}{e}")),
    );
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| names.iter().any(|n| dir.join(n).is_file()))
}

#[cfg(unix)]
fn known_word(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    if word.contains('/') {
        return std::fs::metadata(word).is_ok_and(|m| m.is_file() && is_executable(&m));
    }
    Command::new("bash")
        .args(["-c", "type -t \"$1\"", "_", word])
        .output()
        .is_ok_and(|out| out.status.success() && !out.stdout.trim_ascii().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn prose_with_bad_syntax_is_refused() {
        let err = startable("Fix the parser so that it doesn't fail").unwrap_err();
        assert!(err.contains("syntax"));
    }

    #[test]
    fn prose_with_unknown_first_word_is_refused() {
        let err = startable("Make sure the parser handles empty input").unwrap_err();
        assert!(err.contains("`Make`") && err.contains("prose"));
    }

    #[test]
    fn refusal_names_the_programs_of_the_device() {
        let line = device_programs();
        assert!(line.split(", ").any(|name| name == "cargo"));
        let err = startable("no-such-program-here test").unwrap_err();
        assert!(err.contains(&format!("Programs on this device: {line}.")));
        assert!(!err.contains("instead"));
    }

    #[cfg(unix)]
    #[test]
    fn refusal_points_to_the_word_followed_by_3() -> std::io::Result<()> {
        use crate::testdir::TestDir;
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("checkcmd", "three")?;
        let script = dir.join("tool3");
        std::fs::write(&script, "#!/bin/sh\n")?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        let word = dir.join("tool").to_string_lossy().into_owned();
        let err = startable(&word).unwrap_err();
        assert!(err.contains(&format!("use `{word}3` instead")));
        Ok(())
    }

    #[test]
    fn blank_is_refused() {
        assert!(startable("  \n ").is_err());
    }

    #[test]
    fn real_commands_are_accepted() {
        assert!(startable("FOO=1 cargo test -p x -- y").is_ok());
        #[cfg(unix)]
        assert!(startable("grep -q a b || true").is_ok());
        assert!(startable("cargo test").is_ok());
    }

    #[test]
    fn quoted_assignment_is_skipped() {
        assert!(startable("RUSTFLAGS=\"-D warnings\" cargo test").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn subshell_and_joined_operator_are_accepted() {
        assert!(startable("(cd x && cargo test)").is_ok());
        assert!(startable("true&&cargo test").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn executable_path_is_accepted_only_when_executable() -> std::io::Result<()> {
        use crate::testdir::TestDir;
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("checkcmd", "script")?;
        let script = dir.join("run.sh");
        std::fs::write(&script, "#!/bin/sh\n")?;
        let path = script.to_string_lossy().into_owned();
        assert!(startable(&path).is_err());
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        assert!(startable(&path).is_ok());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn relative_word_is_looked_up_in_the_project_folder() -> std::io::Result<()> {
        use crate::testdir::TestDir;
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("checkcmd", "relative")?;
        let script = dir.join("run_tests.sh");
        std::fs::write(&script, "#!/bin/sh\n")?;
        let folder = Some(&*dir.join(""));
        let err = startable_in("./run_tests.sh", folder).unwrap_err();
        assert!(err.contains("is a file of the project that is not executable"));
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        assert!(startable_in("./run_tests.sh", folder).is_ok());
        let err = startable_in("./missing.sh", folder).unwrap_err();
        assert!(err.contains("no such file in the project"));
        assert!(startable_in("./missing.sh", None).is_ok());
        assert!(startable("./run_tests.sh").is_ok());
        let absolute = script.to_string_lossy().into_owned();
        assert!(startable_in(&absolute, Some(Path::new("/nonexistent"))).is_ok());
        assert!(startable_in("/nonexistent/x.sh", folder).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn non_executable_file_is_refused_with_the_interpreter_hint() -> std::io::Result<()> {
        use crate::testdir::TestDir;
        let dir = TestDir::new("checkcmd", "not-executable")?;
        std::fs::write(dir.join("check.sh"), "echo hi\n")?;
        let folder = Some(&*dir.join(""));
        let err = startable_in("./check.sh --all", folder).unwrap_err();
        assert!(err.contains("`./check.sh` of the check is a file of the project that is not executable"));
        assert!(err.contains("for example `bash ./check.sh ...`"));
        assert!(!err.contains("no such file"));
        Ok(())
    }
}
