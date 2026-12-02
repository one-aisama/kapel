//! The one command string that ssh hands to the shell of a device (R-061, R-133).

use std::fmt;

use crate::card::Os;

/// A non-interactive ssh shell has no user program folders.
const PATH_PREFIX: &str = r#"PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"; export PATH; "#;

/// Why a command line was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineError {
    /// There is no word to run.
    EmptyArgv,
    /// An env name is empty or holds something other than ASCII letters, digits and `_`.
    EnvName,
    /// Windows: the program is empty or cannot go unquoted.
    Program,
    /// Windows: cmd cannot quote a later word safely.
    Word,
    /// Windows: cmd cannot quote an env value safely.
    EnvValue,
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyArgv => "no command to run",
            Self::EnvName => "bad environment variable name",
            Self::Program => "the program name cannot be passed to cmd unquoted",
            Self::Word => "a word cannot be quoted safely for cmd",
            Self::EnvValue => "an environment value cannot be quoted safely for cmd",
        })
    }
}

impl std::error::Error for LineError {}

/// `word` single-quoted for sh.
pub fn quote_sh(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// The command string that runs `script` in sh, with the user program folders on PATH.
pub fn linux_script(script: &str) -> String {
    format!("sh -c {}", quote_sh(&format!("{PATH_PREFIX}{script}")))
}

/// The command string that runs `argv` with `env` on a device with the system `os`.
pub fn command_line(os: Os, env: &[(&str, &str)], argv: &[&str]) -> Result<String, LineError> {
    let Some((program, rest)) = argv.split_first() else {
        return Err(LineError::EmptyArgv);
    };
    let name_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if env
        .iter()
        .any(|(name, _)| name.is_empty() || !name.chars().all(name_char))
    {
        return Err(LineError::EnvName);
    }
    match os {
        Os::Linux | Os::Macos => {
            let mut script = "exec env".to_string();
            for (name, value) in env {
                script.push_str(&format!(" {name}={}", quote_sh(value)));
            }
            for word in argv {
                script.push(' ');
                script.push_str(&quote_sh(word));
            }
            Ok(linux_script(&script))
        }
        Os::Windows => cmd_line(env, program, rest),
    }
}

/// True when cmd keeps `text` as it is between double quotes.
fn cmd_safe(text: &str) -> bool {
    !text.contains(['"', '%', '\r', '\n', '\0']) && !text.ends_with('\\')
}

/// The Windows (cmd) form of `command_line`; the env names are already checked.
fn cmd_line(env: &[(&str, &str)], program: &str, rest: &[&str]) -> Result<String, LineError> {
    let program_char = |c: char| c.is_ascii_alphanumeric() || ['.', '_', '-'].contains(&c);
    if program.is_empty() || !program.chars().all(program_char) {
        return Err(LineError::Program);
    }
    let mut line = String::new();
    for (name, value) in env {
        if !cmd_safe(value) || value.contains(['&', '|', '<', '>', '^']) {
            return Err(LineError::EnvValue);
        }
        line.push_str(&format!("set \"{name}={value}\"&& "));
    }
    line.push_str(program);
    for word in rest {
        if !cmd_safe(word) {
            return Err(LineError::Word);
        }
        line.push_str(&format!(" \"{word}\""));
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_local_sh_gets_the_words_and_the_env_value_unchanged() {
        let value = "v 'a' \"b\" $HOME; c";
        let words = ["a b", "it's", "\"q\"", "$HOME", "x; false", ""];
        let mut argv = vec!["sh", "-c", r#"printf '%s\n' "$KAPEL_T" "$@""#, "sh"];
        argv.extend(words);
        let line = command_line(Os::Linux, &[("KAPEL_T", value)], &argv).unwrap();
        assert_eq!(command_line(Os::Macos, &[("KAPEL_T", value)], &argv), Ok(line.clone()));
        let output = std::process::Command::new("sh").args(["-c", &line]).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let expected = format!("{value}\n{}\n", words.join("\n"));
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }

    #[test]
    fn the_whole_windows_line() {
        let env = [("A_1", "x y"), ("B", "")];
        let argv = ["cargo.exe", "test", "a b & c|<>^", r"dir\file"];
        let line = command_line(Os::Windows, &env, &argv).unwrap();
        let expected = r#"set "A_1=x y"&& set "B="&& cargo.exe "test" "a b & c|<>^" "dir\file""#;
        assert_eq!(line, expected);
    }

    #[test]
    fn an_empty_argv_and_a_bad_env_name_are_refused_on_every_system() {
        for os in Os::ALL {
            assert_eq!(command_line(os, &[], &[]), Err(LineError::EmptyArgv));
            for name in ["", "A B", "A=B", "A;B", "A-B", "\u{e9}"] {
                let line = command_line(os, &[(name, "v")], &["run"]);
                assert_eq!(line, Err(LineError::EnvName), "{name:?}");
            }
        }
    }

    #[test]
    fn what_cmd_cannot_quote_is_refused() {
        for program in ["", "a b", r"dir\run", "dir/run", "a&b", "\"run\"", "\u{e9}"] {
            let line = command_line(Os::Windows, &[], &[program]);
            assert_eq!(line, Err(LineError::Program), "{program:?}");
        }
        let unquotable = ["a\"b", "%PATH%", "a\rb", "a\nb", "a\0b", "dir\\"];
        for bad in unquotable {
            let line = command_line(Os::Windows, &[], &["run", bad]);
            assert_eq!(line, Err(LineError::Word), "{bad:?}");
        }
        for bad in unquotable.into_iter().chain(["a&b", "a|b", "a<b", "a>b", "a^b"]) {
            let line = command_line(Os::Windows, &[("A", bad)], &["run"]);
            assert_eq!(line, Err(LineError::EnvValue), "{bad:?}");
        }
    }
}
