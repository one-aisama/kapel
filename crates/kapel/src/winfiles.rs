//! Replaces the JSON and prompt arguments of a Windows session by files for a cmd launcher.

use std::path::Path;

/// The new arguments and the (path, text) files to write.
type FileArgs = (Vec<String>, Vec<(String, String)>);

/// Returns the arguments with file paths in place of the texts, and the (path, text) files to write.
pub fn file_args(args: &[String], dir: &str, tag: &str) -> Result<FileArgs, String> {
    if dir.contains(['"', '%', '\r', '\n']) || dir.ends_with('\\') || tag.contains(['"', '%', '\r', '\n', '/', '\\']) {
        return Err("unsafe directory or tag for a Windows launcher".to_string());
    }
    let mut out = Vec::new();
    let mut files = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, name) = match arg.as_str() {
            "--settings" | "--agents" | "--mcp-config" => {
                (arg.clone(), format!("{tag}.{}.json", arg.trim_start_matches('-')))
            }
            "--append-system-prompt" => ("--append-system-prompt-file".to_string(), format!("{tag}.prompt.txt")),
            _ => {
                out.push(arg.clone());
                continue;
            }
        };
        let text = iter.next().ok_or_else(|| format!("{arg} has no value"))?;
        let path = format!("{dir}/{name}");
        out.push(flag);
        out.push(path.clone());
        files.push((path, text.clone()));
    }
    Ok((out, files))
}

/// The longest total of argument bytes passed inline: Windows allows 32767 characters and quoting
/// can double the text.
const INLINE_LIMIT: usize = 16000;

/// The arguments as they are when short; else with the texts written to files in `dir`.
pub fn short_args(args: &[String], dir: &Path, tag: &str) -> Result<Vec<String>, String> {
    if args.iter().map(String::len).sum::<usize>() <= INLINE_LIMIT {
        return Ok(args.to_vec());
    }
    let name = dir.to_str().ok_or("the folder for the argument files is not UTF-8")?;
    let (out, files) = file_args(args, name, tag)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {name}: {e}"))?;
    for (path, text) in files {
        std::fs::write(&path, text).map_err(|e| format!("cannot write {path}: {e}"))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{file_args, short_args};

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn four_flags_become_files() {
        let args = strings(&[
            "-p",
            "--settings",
            "{\"a\":1}",
            "--agents",
            "{}",
            "--mcp-config",
            "{\"m\":2}",
            "--append-system-prompt",
            "rules \"x\"",
            "--model",
            "opus",
        ]);
        let (out, files) = file_args(&args, "C:/w", "s1").unwrap_or_default();
        assert_eq!(
            out,
            strings(&[
                "-p",
                "--settings",
                "C:/w/s1.settings.json",
                "--agents",
                "C:/w/s1.agents.json",
                "--mcp-config",
                "C:/w/s1.mcp-config.json",
                "--append-system-prompt-file",
                "C:/w/s1.prompt.txt",
                "--model",
                "opus",
            ])
        );
        assert_eq!(files.len(), 4);
        assert_eq!(files[0], ("C:/w/s1.settings.json".to_string(), "{\"a\":1}".to_string()));
        assert_eq!(files[3].1, "rules \"x\"");
    }

    #[test]
    fn unsafe_dir_and_missing_value_are_refused() {
        let args = strings(&["--settings", "{}"]);
        for dir in ["C:/a\"b", "C:/100%", "C:/a\nb", "C:\\w\\"] {
            assert!(file_args(&args, dir, "s1").is_err());
        }
        assert!(file_args(&strings(&["--agents"]), "C:/w", "s1").is_err());
    }

    #[test]
    fn plain_arguments_give_no_files() {
        let args = strings(&["-p", "--model", "opus"]);
        assert_eq!(file_args(&args, "C:/w", "s1"), Ok((args.clone(), Vec::new())));
    }

    #[test]
    fn only_long_arguments_are_written_to_files() -> std::io::Result<()> {
        let root = kapel_model::testdir::TestDir::new("winfiles-long")?;
        let dir = root.join("args");
        let args = strings(&["-p", "--append-system-prompt", "rules"]);
        assert_eq!(short_args(&args, &dir, "s1"), Ok(args.clone()));
        assert!(!dir.exists());
        let text = "x".repeat(16001);
        let args = strings(&["--settings", "{}", "--append-system-prompt", &text]);
        let out = short_args(&args, &dir, "s1").unwrap_or_default();
        assert_eq!(out.len(), 4);
        assert_eq!(out[2], "--append-system-prompt-file");
        assert_eq!(std::fs::read_to_string(&out[1]).ok().as_deref(), Some("{}"));
        assert_eq!(std::fs::read_to_string(&out[3]).ok(), Some(text));
        Ok(())
    }
}
