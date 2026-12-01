//! The text of the local machine config of `kapel serve` (R-053, R-106).

use std::io::ErrorKind;
use std::path::PathBuf;

/// The text of the local config under `$XDG_CONFIG_HOME`, else `$HOME/.config`; empty with no file or no home.
pub fn local_config_text(env: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let set = |name| env(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let base = set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|home| home.join(".config")));
    let Some(path) = base.map(|base| base.join("kapel/config.toml")) else {
        return Ok(String::new());
    };
    match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        text => text.map_err(|error| format!("{}: {error}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn the_local_config_is_the_xdg_file_or_empty() -> Outcome {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-localconfig-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let root = dir.0.to_string_lossy().into_owned();
        let env = |name: &str| (name == "XDG_CONFIG_HOME").then(|| root.clone());
        assert_eq!(local_config_text(&env)?, "");
        std::fs::create_dir_all(dir.0.join("kapel"))?;
        std::fs::write(dir.0.join("kapel/config.toml"), "limiter = []")?;
        assert_eq!(local_config_text(&env)?, "limiter = []");
        assert_eq!(local_config_text(&|_| None)?, "");
        Ok(())
    }
}
