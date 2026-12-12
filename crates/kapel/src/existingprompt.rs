//! What the creation session of an added existing project is told first (R-111).

/// The opening of the first prompt for the existing project `name` in `folder`.
pub(crate) fn existing_prompt(name: &str, folder: &str) -> String {
    format!(
        r#"The project "{name}" in the folder {folder} is an existing project: change no code. Read the code and its history, and recover the description and the requirements from the code.
Besides docs/requirements.md write the file .kapel/recovered.toml, an array of tables `req` with id, text, mark (confirmed, assumed or gap), code (a list of relative file paths, not needed for a gap) and, only for an entry that describes a requirement of docs/requirements.md, requirement = "R-NNN" naming it. The entries are numbered RC-001, RC-002 and on, their own numbering, never R- numbers. An example of the format, not of the content:
```toml
[[req]]
id = "RC-001"
text = "a task is added"
mark = "confirmed"
code = ["src/tasks.rs"]
requirement = "R-001"

[[req]]
id = "RC-002"
text = "what happens to a repeated task is not defined"
mark = "gap"
```
Also write the file .kapel/old-rules.toml with the text rules you find in the repository (agent instruction files, contributing and style documents), an array of tables `rule`. Every rule has all these fields and no others: id, text, no_exceptions (it must never be broken), checkable_after_fact (a program can check the result), judgment (following it needs judgment), outdated (it no longer fits the code), owner_view (it states a view of the owner). An example of the format, not of the content:
```toml
[[rule]]
id = "OR-001"
text = "every public function has a test"
no_exceptions = false
checkable_after_fact = true
judgment = false
outdated = false
owner_view = false
```
Your retelling is the recovered view that the owner confirms. For the stack, structure, skeleton and plan record what the repository already uses; the skeleton names its real build, linter and test commands. The test command prints one line `test-outcome: <name> | pass` or `| fail` per test, so tests that fail today are recorded as known red; the code stays unchanged.
Gate steps run as `bash -c <command>` without pipefail: when the command filters the runner's output it starts with `set -o pipefail;` so the exit status stays. An example for pytest:
```bash
set -o pipefail; python3 -m pytest -rA | sed -E '/^=+ short test summary info =+$/,$ {{ s/^PASSED (.*)/test-outcome: \1 | pass/; /^(FAILED|ERROR) /{{ s/ - .*//; s/^[A-Z]+ (.*)/test-outcome: \1 | fail/; }}; }}'
```"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rulesortstart::parse_rules;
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
        let named: Vec<_> = items.iter().map(|item| item.requirement.as_deref()).collect();
        assert_eq!(named, [Some("R-001"), None]);
        Ok(())
    }
    #[test]
    fn the_old_rules_example_parses_with_the_reader_of_the_sorting() -> Result<(), Box<dyn std::error::Error>> {
        let text = existing_prompt("demo", "/work/demo");
        for part in [".kapel/old-rules.toml", "contributing and style documents"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        let example = text.split("```toml\n").nth(2).and_then(|rest| rest.split("```").next());
        let rules = parse_rules(example.ok_or("no example")?)?;
        assert_eq!(rules.len(), 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_pytest_example_prints_outcomes_and_keeps_the_exit_status() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let text = existing_prompt("demo", "/work/demo");
        assert!(text.contains("starts with `set -o pipefail;`"), "{text}");
        let example = text
            .split("```bash\n")
            .nth(1)
            .and_then(|rest| rest.split("\n```").next());
        let dir = kapel_model::testdir::TestDir::new("pytest-stub")?;
        let stub = dir.join("python3");
        std::fs::write(
            &stub,
            r"#!/bin/sh
cat <<'END'
ERROR    root:app.py:3 a captured log line
=========== short test summary info ===========
PASSED tests/test_a.py::test_ok
FAILED tests/test_a.py::test_bad - assert 1 == 2
ERROR tests/test_a.py::test_broken - RuntimeError: no
===== 1 failed, 1 passed, 1 error in 0.01s =====
END
exit 1
",
        )?;
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700))?;
        let path = std::env::var("PATH")?;
        let output = std::process::Command::new("bash")
            .args(["-c", example.ok_or("no example")?])
            .env("PATH", format!("{}:{path}", dir.display()))
            .output();
        let output = output?;
        let printed = String::from_utf8(output.stdout)?;
        assert_eq!(
            printed.lines().collect::<Vec<_>>(),
            [
                "ERROR    root:app.py:3 a captured log line",
                "=========== short test summary info ===========",
                "test-outcome: tests/test_a.py::test_ok | pass",
                "test-outcome: tests/test_a.py::test_bad | fail",
                "test-outcome: tests/test_a.py::test_broken | fail",
                "===== 1 failed, 1 passed, 1 error in 0.01s =====",
            ]
        );
        let names = ["test_ok", "test_bad", "test_broken"].map(|name| format!("tests/test_a.py::{name}"));
        let expected: Vec<_> = names.into_iter().zip([true, false, false]).collect();
        assert_eq!(kapel_gate::testoutcome::parse_outcomes(&printed), expected);
        assert_eq!(output.status.code(), Some(1));
        Ok(())
    }
}
