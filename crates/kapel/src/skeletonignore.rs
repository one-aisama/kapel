//! The ignore lines of the stack's build leftovers, added to .gitignore before the Skeleton step commits (R-110).

use std::path::Path;

use kapel_project::localproject::parse_project;

use crate::remoteclone::core_git;

/// A language, the file name endings that show it, and the lines its leftovers need.
const STACKS: [(&str, &[&str], &[&str]); 3] = [
    ("python", &[".py", "pyproject.toml"], &["__pycache__/", ".venv/"]),
    ("rust", &[".rs", "Cargo.toml"], &["target/"]),
    ("typescript", &[".ts", ".tsx", "tsconfig.json"], &["node_modules/"]),
];

/// Appends the lines .gitignore lacks, for the declared languages and the languages of the files present.
pub(crate) fn add_ignore_lines(repo: &Path) -> Result<(), String> {
    // A project file that cannot be read is left to the step itself; the files still tell the stack.
    let declared = std::fs::read_to_string(repo.join(".kapel/project.toml"))
        .ok()
        .and_then(|text| parse_project(&text).ok())
        .map(|file| file.languages)
        .unwrap_or_default();
    let listed = core_git(repo, &["ls-files", "-z", "-co", "--exclude-standard"])?;
    let listed = String::from_utf8_lossy(&listed);
    let path = repo.join(".gitignore");
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    let mut text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(failed(error)),
    };
    let lacking: Vec<&str> = STACKS
        .iter()
        .filter(|(language, endings, _)| {
            declared.iter().any(|name| name.eq_ignore_ascii_case(language))
                || listed
                    .split('\0')
                    .any(|file| endings.iter().any(|end| file.ends_with(end)))
        })
        .flat_map(|(_, _, lines)| lines.iter().copied())
        .filter(|line| !text.lines().any(|have| have.trim_end() == *line))
        .collect();
    if lacking.is_empty() {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for line in lacking {
        text.push_str(line);
        text.push('\n');
    }
    std::fs::write(&path, text).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire_steps::tests::Dir;

    #[test]
    fn the_lacking_lines_of_the_stack_are_added_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("skeletonignore")?;
        core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        std::fs::write(dir.0.join(".gitignore"), "target/")?;
        let project = dir.0.join(".kapel/project.toml");
        let text = std::fs::read_to_string(&project)?;
        std::fs::write(&project, format!("languages = [\"Rust\", \"TypeScript\"]\n{text}"))?;
        std::fs::write(dir.0.join("main.py"), "")?;
        add_ignore_lines(&dir.0)?;
        add_ignore_lines(&dir.0)?;
        let ignored = std::fs::read_to_string(dir.0.join(".gitignore"))?;
        assert_eq!(ignored, "target/\n__pycache__/\n.venv/\nnode_modules/\n");
        Ok(())
    }
}
