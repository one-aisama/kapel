//! The code rules of the executor: the built-in general ones, then the project's own files (R-095).

use kapel_env::coderules::{CodeRule, CodeRules, RuleScope};
use kapel_env::generalrules::general_code_rules;
use kapel_project::localproject::LocalProject;
use serde::Deserialize;
use std::path::Path;

/// One rule as written in a project's rules file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRule {
    id: String,
    scope: RuleScope,
    text: String,
    check: Option<String>,
}

/// The rules for the executor, with where each rule comes from and its optional check.
pub struct LoadedRules {
    pub rules: CodeRules,
    /// Per rule, in the order of `rules`: its place (file path or `built-in`) and its check.
    pub places: Vec<(String, Option<String>)>,
}

/// Reads each file of `file.code_rules` (relative to `repo`); the built-in rules come first.
pub fn load_rules(repo: &Path, file: &LocalProject) -> Result<LoadedRules, String> {
    let general = general_code_rules().map_err(|e| format!("the general code rules: {e:?}"))?;
    let mut rules = general.rules().to_vec();
    let mut places = vec![("built-in".to_string(), None); rules.len()];
    for path in &file.code_rules {
        let text = std::fs::read_to_string(repo.join(path)).map_err(|e| format!("the code rules file {path}: {e}"))?;
        let own: Vec<FileRule> = serde_json::from_str(&text).map_err(|e| format!("the code rules file {path}: {e}"))?;
        for rule in own {
            places.push((path.clone(), rule.check));
            rules.push(CodeRule {
                id: rule.id,
                scope: rule.scope,
                text: rule.text,
            });
        }
    }
    let rules = CodeRules::new(rules).map_err(|e| format!("the code rules: {e:?}"))?;
    Ok(LoadedRules { rules, places })
}
