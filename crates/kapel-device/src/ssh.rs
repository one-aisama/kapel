//! An ssh target of a device and the ssh command line that reaches it (R-005, R-061).

use std::fmt;
use std::path::PathBuf;

/// Why an ssh target was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetError {
    /// The user is empty, starts with '-' or holds a forbidden character.
    User,
    /// The address is empty, starts with '-' or holds a forbidden character.
    Address,
    /// The key path is not absolute or is not valid UTF-8.
    KeyPath,
    /// The port is 0.
    Port,
}

impl fmt::Display for TargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::User => "bad ssh user",
            Self::Address => "bad ssh address",
            Self::KeyPath => "the ssh key path must be absolute UTF-8",
            Self::Port => "the ssh port must not be 0",
        })
    }
}

impl std::error::Error for TargetError {}

/// A device reached over ssh. The key file is never opened: only its path is passed to ssh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshTarget {
    program: String,
    user: String,
    address: String,
    key: PathBuf,
    port: Option<u16>,
}

/// A word that cannot be taken for an option and holds only letters, digits, `. _ -` and `extra`.
fn plain_word(word: &str, extra: &[char]) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ['.', '_', '-'].contains(&c) || extra.contains(&c))
}

impl SshTarget {
    /// A checked target that uses the `ssh` program.
    pub fn new(user: &str, address: &str, key: PathBuf, port: Option<u16>) -> Result<Self, TargetError> {
        if !plain_word(user, &[]) {
            return Err(TargetError::User);
        }
        if !plain_word(address, &[':']) {
            return Err(TargetError::Address);
        }
        if !key.is_absolute() || key.to_str().is_none() {
            return Err(TargetError::KeyPath);
        }
        if port == Some(0) {
            return Err(TargetError::Port);
        }
        Ok(Self {
            program: "ssh".to_string(),
            user: user.to_string(),
            address: address.to_string(),
            key,
            port,
        })
    }

    /// The same target with another ssh program (tests, local config).
    pub fn with_program(mut self, program: &str) -> Self {
        self.program = program.to_string();
        self
    }

    /// The ssh program to run.
    pub fn program(&self) -> &str {
        &self.program
    }

    /// The arguments of the ssh program that run `command`, passed as one last word.
    pub fn args(&self, command: &str) -> Vec<String> {
        let mut args = Vec::new();
        for option in [
            "BatchMode=yes",
            "ConnectTimeout=20",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=4",
            "IdentitiesOnly=yes",
        ] {
            args.extend(["-o".to_string(), option.to_string()]);
        }
        // Lossless: `new` refuses a key path that is not UTF-8.
        args.extend(["-i".to_string(), self.key.to_string_lossy().into_owned()]);
        if let Some(port) = self.port {
            args.extend(["-p".to_string(), port.to_string()]);
        }
        args.extend([
            "--".to_string(),
            format!("{}@{}", self.user, self.address),
            command.to_string(),
        ]);
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path that is absolute on Linux and on Windows; no file is needed.
    fn key() -> PathBuf {
        std::env::temp_dir().join("test-key")
    }

    fn expected(port: &[&str]) -> Vec<String> {
        let key = key().to_string_lossy().into_owned();
        let mut words = vec!["-o", "BatchMode=yes", "-o", "ConnectTimeout=20"];
        words.extend(["-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4"]);
        words.extend(["-o", "IdentitiesOnly=yes", "-i", key.as_str()]);
        words.extend(port);
        words.extend(["--", "user@host", "uname -s && echo 'a b'"]);
        words.into_iter().map(String::from).collect()
    }

    #[test]
    fn the_whole_argument_list_without_a_port() {
        let target = SshTarget::new("user", "host", key(), None).unwrap();
        assert_eq!(target.program(), "ssh");
        assert_eq!(target.args("uname -s && echo 'a b'"), expected(&[]));
    }

    #[test]
    fn the_whole_argument_list_with_a_port_and_another_program() {
        let target = SshTarget::new("user", "host", key(), Some(2222)).unwrap();
        let target = target.with_program("fake-ssh");
        assert_eq!(target.program(), "fake-ssh");
        assert_eq!(target.args("uname -s && echo 'a b'"), expected(&["-p", "2222"]));
    }

    #[test]
    fn a_bad_user_or_address_is_refused() {
        for bad in ["", "-oX=y", "a b", "a@b", "a;b", "a/b", "\u{e9}"] {
            let user = SshTarget::new(bad, "host", key(), None);
            assert_eq!(user, Err(TargetError::User), "{bad:?}");
            let address = SshTarget::new("user", bad, key(), None);
            assert_eq!(address, Err(TargetError::Address), "{bad:?}");
        }
        let colon = SshTarget::new("a:b", "host", key(), None);
        assert_eq!(colon, Err(TargetError::User));
        assert!(SshTarget::new("a.b_c-1", "fe80::1", key(), None).is_ok());
    }

    #[test]
    fn a_relative_key_path_and_port_zero_are_refused() {
        let relative = SshTarget::new("user", "host", PathBuf::from("keys/id"), None);
        assert_eq!(relative, Err(TargetError::KeyPath));
        let zero = SshTarget::new("user", "host", key(), Some(0));
        assert_eq!(zero, Err(TargetError::Port));
    }
}
