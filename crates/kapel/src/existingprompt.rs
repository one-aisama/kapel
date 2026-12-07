//! What the creation session of an added existing project is told first (R-111).

/// The opening of the first prompt for the existing project `name` in `folder`.
pub(crate) fn existing_prompt(name: &str, folder: &str) -> String {
    format!(
        r#"The project "{name}" in the folder {folder} is an existing project: change no code. Read the code and its history, and recover the description and the requirements from the code.
Besides docs/requirements.md write the file .kapel/recovered.toml, an array of tables `req` with id, text, mark (confirmed, assumed or gap) and code (a list of relative file paths, not needed for a gap). An example of the format, not of the content:
```toml
[[req]]
id = "R-001"
text = "a task is added"
mark = "confirmed"
code = ["src/tasks.rs"]

[[req]]
id = "R-002"
text = "what happens to a repeated task is not defined"
mark = "gap"
```
Your retelling is the recovered view that the owner confirms. For the stack, structure, skeleton and plan record what the repository already uses; the skeleton names its real build, linter and test commands."#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_reqs::recovered::{check, counts, parse};

    #[test]
    fn the_text_forbids_code_changes_and_its_example_is_sound() -> Result<(), Box<dyn std::error::Error>> {
        let text = existing_prompt("demo", "/work/demo");
        for part in [
            "\"demo\"",
            "/work/demo",
            "change no code",
            "history",
            "docs/requirements.md",
            ".kapel/recovered.toml",
            "owner confirms",
            "test commands",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        let example = text.split("```toml\n").nth(1).and_then(|rest| rest.split("```").next());
        let items = parse(example.ok_or("no example")?)?;
        assert_eq!(check(&items), Vec::<String>::new());
        assert_eq!(counts(&items), (1, 0, 1));
        Ok(())
    }
}
