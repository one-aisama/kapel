//! Tools a unit needs that a device card's programs do not list, and the install note.

use std::collections::BTreeMap;

/// The needed tool names the card does not list, sorted and unique.
pub fn tools_to_install(needed: &[String], programs: &BTreeMap<String, String>) -> Vec<String> {
    let mut missing: Vec<String> = needed
        .iter()
        .filter(|name| !programs.contains_key(*name))
        .cloned()
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

/// One line `install: a, b`, or None when nothing is to be installed.
pub fn install_note(tools: &[String]) -> Option<String> {
    if tools.is_empty() {
        None
    } else {
        Some(format!("install: {}", tools.join(", ")))
    }
}

/// Whether the reported name tells of a check with nothing to read: only switching it off answers it.
pub fn nothing_to_install(tool: &str) -> bool {
    matches!(
        tool,
        "nothing-to-analyse-static" | "nothing-to-analyse-dependencies" | "python-licence-data" | "npm-licence-data"
    )
}

/// Whether `tool` is a gate runner: the program installs it into the gate environment itself.
pub fn gate_runner(tool: &str) -> bool {
    install_command(tool).is_some_and(<[&str]>::is_empty)
}

/// The project setting that switches off the shipped check reporting `tool`, None for an unknown tool
/// and for a test runner.
pub fn tool_setting(tool: &str) -> Option<&'static str> {
    match tool {
        "bandit" | "eslint" | "cargo-clippy" | "nothing-to-analyse-static" => Some("static_analysis"),
        "advisory-list" | "registry-list" | "nothing-to-analyse-dependencies" => Some("dependency_audit"),
        "cargo-metadata" | "npm-licence-data" | "python-licence-data" => Some("licence_check"),
        "cargo-mutants" | "cargo-llvm-cov" | "coverage" | "c8" => Some("mutants"),
        _ => None,
    }
}

/// The value that switches off the setting of a shipped check: the mutants setting has no "off", it says "none".
pub fn off_value(setting: &str) -> &'static str {
    if setting == "mutants" { "none" } else { "off" }
}

/// The start of the title of a tool item whose install failed.
pub const INSTALL_FAILED: &str = "The install failed: ";

/// Whether the item title tells of a failed install.
pub fn install_failed(title: &str) -> bool {
    title.starts_with(INSTALL_FAILED)
}

/// The program and arguments that install `tool` by one plain command, None when Kapel does not install it.
/// An empty command means the gate environment: the program installs the tool itself by adding it to the project's gate environment, with no external command.
pub fn install_command(tool: &str) -> Option<&'static [&'static str]> {
    match tool {
        "cargo-mutants" => Some(&["cargo", "install", "cargo-mutants", "--locked"]),
        "cargo-llvm-cov" => Some(&["cargo", "install", "cargo-llvm-cov", "--locked"]),
        "cargo-clippy" => Some(&["rustup", "component", "add", "clippy"]),
        "pytest" | "mypy" | "nose2" | "ruff" | "coverage" | "setuptools" => Some(&[]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn card(list: &[&str]) -> BTreeMap<String, String> {
        list.iter().map(|s| (s.to_string(), "1.0".to_string())).collect()
    }

    #[test]
    fn lists_only_missing_sorted_unique() {
        let needed = names(&["zip", "git", "zip", "curl"]);
        let got = tools_to_install(&needed, &card(&["git"]));
        assert_eq!(got, names(&["curl", "zip"]));
    }

    #[test]
    fn nothing_missing_gives_empty() {
        let got = tools_to_install(&names(&["git"]), &card(&["git", "curl"]));
        assert!(got.is_empty());
    }

    #[test]
    fn licence_data_is_nothing_to_install_and_real_tools_are_not() {
        assert!(nothing_to_install("python-licence-data"));
        assert!(nothing_to_install("npm-licence-data"));
        assert!(nothing_to_install("nothing-to-analyse-static"));
        assert!(!nothing_to_install("cargo-metadata"));
        assert!(!nothing_to_install("bandit"));
    }

    #[test]
    fn note_joins_names() {
        assert_eq!(install_note(&names(&["a", "b"])), Some("install: a, b".to_string()));
    }

    #[test]
    fn note_is_none_for_empty() {
        assert_eq!(install_note(&[]), None);
    }

    #[test]
    fn every_missing_tool_of_the_shipped_checks_has_the_setting_of_its_check() -> std::io::Result<()> {
        let checks = concat!(env!("CARGO_MANIFEST_DIR"), "/../../templates/default-system/checks");
        let mut found = 0;
        for entry in std::fs::read_dir(checks)? {
            let script = std::fs::read_to_string(entry?.path())?;
            let setting = script.lines().find_map(|line| line.strip_prefix("#kapel setting: "));
            for line in script.lines().map(str::trim) {
                // A name is written in the report line itself or given to a helper that writes it.
                let name = if let Some((_, rest)) = line.split_once("missing-tool: ") {
                    rest.split('"').next()
                } else if line.starts_with("no_analyser ") || line.starts_with("blind ") {
                    line.split_whitespace().last()
                } else {
                    None
                };
                if let Some(name) = name.filter(|name| !name.starts_with('$')) {
                    assert_eq!(tool_setting(name), setting, "{name}");
                    found += 1;
                }
            }
        }
        assert_eq!(found, 15);
        Ok(())
    }

    #[test]
    fn the_mutation_tools_belong_to_the_mutants_setting() {
        assert_eq!(tool_setting("cargo-mutants"), Some("mutants"));
        assert_eq!(tool_setting("cargo-llvm-cov"), Some("mutants"));
        assert_eq!(tool_setting("coverage"), Some("mutants"));
        assert_eq!(tool_setting("c8"), Some("mutants"));
        assert_eq!((off_value("mutants"), off_value("licence_check")), ("none", "off"));
    }

    #[test]
    fn an_unknown_tool_has_no_setting() {
        assert_eq!(tool_setting("zip"), None);
    }

    #[test]
    fn each_installable_tool_has_its_command() {
        assert_eq!(
            install_command("cargo-mutants"),
            Some(&["cargo", "install", "cargo-mutants", "--locked"][..])
        );
        assert_eq!(
            install_command("cargo-llvm-cov"),
            Some(&["cargo", "install", "cargo-llvm-cov", "--locked"][..])
        );
        assert_eq!(
            install_command("cargo-clippy"),
            Some(&["rustup", "component", "add", "clippy"][..])
        );
    }

    #[test]
    fn python_runners_install_through_the_gate_environment() {
        for tool in ["pytest", "mypy", "nose2", "ruff", "setuptools"] {
            assert_eq!(install_command(tool), Some(&[][..]), "{tool}");
        }
    }

    #[test]
    fn a_gate_runner_has_no_setting_and_other_tools_are_no_gate_runner() {
        for tool in ["pytest", "mypy", "nose2", "ruff"] {
            assert!(gate_runner(tool), "{tool}");
            assert_eq!(tool_setting(tool), None, "{tool}");
        }
        assert!(!gate_runner("cargo-mutants") && !gate_runner("zip"));
    }

    #[test]
    fn coverage_is_a_gate_runner_that_keeps_its_mutants_setting() {
        assert!(gate_runner("coverage"));
        assert_eq!(tool_setting("coverage"), Some("mutants"));
    }

    #[test]
    fn only_the_prefixed_title_tells_of_a_failed_install() {
        assert!(install_failed("The install failed: no space left. To go on"));
        assert!(!install_failed("The gate could not install zip. To go on"));
        assert!(!install_failed("A title. The install failed: late"));
    }

    #[test]
    fn other_names_have_no_install_command() {
        assert_eq!(install_command("bandit"), None);
        assert_eq!(install_command("zip"), None);
        assert_eq!(install_command(""), None);
    }

    #[test]
    fn no_install_command_holds_a_shell_metacharacter_or_a_space() {
        for tool in ["cargo-mutants", "cargo-llvm-cov", "cargo-clippy"] {
            let command = install_command(tool).unwrap_or(&[]);
            assert!(!command.is_empty(), "{tool}");
            for word in command {
                assert!(!word.is_empty(), "{tool}");
                assert!(
                    !word.contains(|c: char| c.is_whitespace() || ";&|<>$`\\\"'*?(){}[]~#!".contains(c)),
                    "{word}"
                );
            }
        }
    }
}
