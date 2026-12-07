//! The code rules of the executor: the built-in general ones, then the project's own files (R-095).

use kapel_core::core::Core;
use kapel_env::codeprompt::prompt_section;
use kapel_env::coderules::{CodeRule, CodeRules, RuleScope};
use kapel_env::generalrules::general_code_rules;
use kapel_env::onehome::{PlacedText, find};
use kapel_env::rulescore::{PlacedRule, RuleForm, check_core, placement_warnings};
use kapel_journal::Recorded;
use kapel_metrics::Settings;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_project::rulessource::OwnRules;
use kapel_runs::local::Step;
use kapel_wire::centeracts::PROJECT_CODE_RULES;
use kapel_wire::keeperwire::{accepted_checks, after_violation};
use kapel_wire::rulereport::{apply, parse};
use kapel_wire::rulescheck::{change_core_limit, recheck_rules_core};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: &str = "rules_core_limit";
const CORE: &str = "rules_core_checked";
const ONE_HOME: &str = "rules_one_home_checked";
const WARNED: &str = "rules_placement_warned";

/// One rule as written in a project's rules file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRule {
    id: String,
    scope: RuleScope,
    text: String,
    check: Option<String>,
    #[serde(default)]
    no_exceptions: bool,
    #[serde(default)]
    kinds: Vec<String>,
    #[serde(default)]
    min_unit_lines: u32,
}

/// The rules for the executor, with where each rule comes from and its optional check.
pub struct LoadedRules {
    pub rules: CodeRules,
    /// Per rule, in the order of `rules`: its place (file path or `built-in`) and its check.
    pub places: Vec<(String, Option<String>)>,
    /// Per rule, in the order of `rules`: its form (always the core) and whether it is marked without exceptions.
    pub placed: Vec<PlacedRule>,
    /// The kinds of the project, from its file.
    pub kinds: Vec<String>,
}

/// Reads each file of `file.code_rules` (relative to `repo`); the built-in rules come first.
pub fn load_rules(repo: &Path, file: &LocalProject) -> Result<LoadedRules, String> {
    let general = general_code_rules().map_err(|e| format!("the general code rules: {e:?}"))?;
    let mut rules = general.rules().to_vec();
    let mut places = vec![("built-in".to_string(), None); rules.len()];
    let mut placed: Vec<PlacedRule> = rules
        .iter()
        .map(|rule| PlacedRule {
            id: rule.id.clone(),
            form: RuleForm::Core,
            no_exceptions: false,
        })
        .collect();
    for path in &file.code_rules {
        let text = std::fs::read_to_string(repo.join(path)).map_err(|e| format!("the code rules file {path}: {e}"))?;
        let own: Vec<FileRule> = serde_json::from_str(&text).map_err(|e| format!("the code rules file {path}: {e}"))?;
        for rule in own {
            places.push((path.clone(), rule.check));
            placed.push(PlacedRule {
                id: rule.id.clone(),
                form: RuleForm::Core,
                no_exceptions: rule.no_exceptions,
            });
            rules.push(CodeRule {
                id: rule.id,
                scope: rule.scope,
                text: rule.text,
                kinds: rule.kinds,
                min_unit_lines: rule.min_unit_lines,
            });
        }
    }
    let rules = CodeRules::new(rules)
        .map_err(|e| format!("the code rules: {e:?}"))?
        .with_kinds(file.kinds.clone());
    Ok(LoadedRules {
        rules,
        places,
        placed,
        kinds: file.kinds.clone(),
    })
}

fn journal(core: &mut Core, project: &str, kind: &str, data: Value) -> Result<(), String> {
    let mut event = crate::recover::program_event(project, kind, None);
    event.data = Some(data);
    core.record(event)
        .map(drop)
        .map_err(|e| format!("the record of {kind}: {e}"))
}

/// Journals the ids of the project's own code rules when they differ from the last record (R-087).
fn record_own_ids(core: &mut Core, project: &str, loaded: &LoadedRules) -> Result<(), String> {
    let rules = loaded.rules.rules().iter().zip(&loaded.places);
    let own = rules.filter(|(_, (place, _))| place != "built-in");
    let ids: Vec<&str> = own.map(|(rule, _)| rule.id.as_str()).collect();
    let data = json!({ "ids": ids });
    let mut events = core.events_after(0).iter().rev().map(Recorded::event);
    let last = events.find(|e| e.project == project && e.kind == PROJECT_CODE_RULES);
    let unchanged = match last {
        Some(event) => event.data.as_ref() == Some(&data),
        None => ids.is_empty(),
    };
    if unchanged {
        return Ok(());
    }
    journal(core, project, PROJECT_CODE_RULES, data)
}

/// Checks the rules core against its limit and all rules for duplicates, and journals both verdicts (R-085, R-086).
pub fn check_rules(
    core: &mut Core,
    file: &LocalProject,
    loaded: &LoadedRules,
    settings: &mut Settings,
) -> Result<(), String> {
    let project = file.name.as_str();
    let own_name = file.code_rules.join(",");
    let own = OwnRules::new(&own_name, &loaded.rules);
    record_own_ids(core, project, loaded)?;
    let wanted = file
        .rules_core_limit
        .filter(|limit| settings.get(LIMIT) != Some(*limit));
    let rechecked = match wanted {
        Some(new) => {
            let since = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| format!("the clock: {e}"))?;
            let at_ms = u64::try_from(since.as_millis()).map_err(|e| format!("the clock: {e}"))?;
            let why = "from .kapel/project.toml";
            change_core_limit(core, settings, project, new, "program", why, at_ms, own)
        }
        None => recheck_rules_core(core, project, own, settings),
    };
    if let Err(error) = rechecked {
        eprintln!("kapel: the stored rules core: {error}");
    }
    let section = prompt_section(&loaded.rules).unwrap_or_default();
    let limit = usize::try_from(settings.get(LIMIT).unwrap_or_default()).unwrap_or(usize::MAX);
    let check = check_core(&[section.as_str()], limit);
    let data = json!({ "lines": check.lines, "limit": check.limit, "red": check.is_red() });
    journal(core, project, CORE, data)?;
    let placed = loaded
        .rules
        .rules()
        .iter()
        .zip(&loaded.places)
        .map(|(rule, (place, _))| PlacedText {
            place: place.clone(),
            id: rule.id.clone(),
            text: rule.text.clone(),
        });
    let findings: Vec<String> = find(&placed.collect::<Vec<_>>())
        .iter()
        .map(ToString::to_string)
        .collect();
    let verdict = json!({ "red": !findings.is_empty(), "findings": findings });
    journal(core, project, ONE_HOME, verdict)?;
    for found in placement_warnings(&loaded.placed) {
        let data = json!({ "rule": found.rule, "warning": found.warning });
        let last = core.events_after(0).iter().rev().map(Recorded::event).find(|e| {
            e.project == project && e.kind == WARNED && e.data.as_ref().is_some_and(|d| d["rule"] == data["rule"])
        });
        eprintln!("kapel: the rule {}: {}", found.rule, found.warning);
        if last.is_some_and(|e| e.data.as_ref() == Some(&data)) {
            continue;
        }
        journal(core, project, WARNED, data)?;
    }
    Ok(())
}

/// One step that always fails, for each red verdict of the latest rules checks of the project; first in the gate.
pub fn rules_steps(project: &str, events: &[Recorded]) -> Vec<Step> {
    let red = |kind: &str| {
        let last = events
            .iter()
            .rev()
            .map(Recorded::event)
            .find(|e| e.project == project && e.kind == kind);
        last.is_some_and(|e| e.data.as_ref().is_some_and(|data| data["red"] == true))
    };
    let step = |name: &str| Step {
        name: name.to_owned(),
        run: "false".to_owned(),
        heavy: false,
        timeout_secs: 60,
    };
    let named = [(CORE, "rules core"), (ONE_HOME, "rules one home")];
    named
        .iter()
        .filter(|(kind, _)| red(kind))
        .map(|(_, name)| step(name))
        .collect()
}

/// One step per check the rules keeper accepted for the project, run like the system checks (R-094).
pub fn keeper_steps(project: &str, events: &[Recorded], timeout_secs: u64) -> Vec<Step> {
    accepted_checks(events, project)
        .into_iter()
        .map(|(rule, run)| Step {
            name: format!("rules keeper {rule}"),
            run,
            heavy: true,
            timeout_secs,
        })
        .collect()
}

/// Journals the rules a reviewer's answer reports as violated and plans their conversion; a failure is printed (R-087, R-094).
pub fn report_violations(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    rules: &[(String, Option<String>)],
    text: &str,
) {
    let ids: Vec<String> = rules.iter().map(|(id, _)| id.clone()).collect();
    let who = "the executor of the reviewed unit";
    if let Err(error) = apply(core, project, plan, plan.wave, &ids, text, who) {
        eprintln!("kapel: the reported rule violations: {error}");
        return;
    }
    for (rule, _) in parse(text) {
        let check = rules
            .iter()
            .find(|(id, _)| *id == rule)
            .and_then(|(_, check)| check.as_deref());
        if let Err(error) = after_violation(core, project, &rule, check) {
            eprintln!("kapel: the rule {rule} after its violation: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_project::localproject::parse_project;

    fn load(extra: &str, rules: &str) -> Result<LoadedRules, String> {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kapel-wire-rules-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("own.json"), rules).map_err(|e| e.to_string())?;
        let text = format!(
            "name = \"p\"\nplan = \"a\"\nrequirements = \"b\"\nmain_branch = \"main\"\nunits_folder = \"u\"\n\
             required_systems = [\"linux\"]\nenv_version = \"1\"\ncode_rules = [\"own.json\"]\n{extra}\
             [roles.executor]\nmodel = \"m\"\neffort = \"medium\"\n\
             [roles.reviewer]\nmodel = \"m\"\neffort = \"high\"\n"
        );
        let file = parse_project(&text).map_err(|e| format!("{e:?}"))?;
        let loaded = load_rules(&dir, &file);
        let _ = std::fs::remove_dir_all(&dir);
        loaded
    }

    fn own(loaded: &LoadedRules) -> Option<&CodeRule> {
        loaded.rules.rules().iter().find(|r| r.id == "own-rule")
    }

    #[test]
    fn a_file_rule_keeps_its_kinds_and_size() -> Result<(), String> {
        let rule = r#"[{"id":"own-rule","scope":"general","text":"t","kinds":["ui"],"min_unit_lines":40}]"#;
        let loaded = load("kinds = [\"ui\", \"cli\"]\n", rule)?;
        let found = own(&loaded).ok_or("rule missing")?;
        assert_eq!(
            (found.kinds.clone(), found.min_unit_lines),
            (vec!["ui".to_string()], 40)
        );
        assert_eq!(loaded.kinds, ["ui", "cli"]);
        Ok(())
    }

    #[test]
    fn a_file_rule_without_kinds_loads_as_before() -> Result<(), String> {
        let loaded = load("", r#"[{"id":"own-rule","scope":"general","text":"t"}]"#)?;
        let found = own(&loaded).ok_or("rule missing")?;
        assert_eq!((found.kinds.is_empty(), found.min_unit_lines), (true, 0));
        assert!(loaded.kinds.is_empty());
        Ok(())
    }

    #[test]
    fn the_loaded_set_picks_by_the_project_kinds() -> Result<(), String> {
        let rule = r#"[{"id":"own-rule","scope":"general","text":"t","kinds":["ui"]}]"#;
        let picks = |extra: &str| load(extra, rule).map(|l| l.rules.picked(40).iter().any(|r| r.id == "own-rule"));
        assert_eq!((picks("")?, picks("kinds = [\"ui\"]\n")?), (false, true));
        Ok(())
    }

    #[test]
    fn the_own_rule_ids_are_journaled_only_when_they_change() -> Result<(), String> {
        let path = std::env::temp_dir().join(format!("kapel-own-ids-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut core = Core::open(&path).map_err(|e| e.to_string())?;
        let none = load("", "[]")?;
        let one = load("", r#"[{"id":"own-rule","scope":"general","text":"t"}]"#)?;
        for loaded in [&none, &one, &one, &none, &none] {
            record_own_ids(&mut core, "p", loaded)?;
        }
        let events = core.events_after(0).iter().map(Recorded::event);
        let own = events.filter(|e| e.kind == PROJECT_CODE_RULES);
        let found: Vec<_> = own.filter_map(|e| e.data.clone()).collect();
        let _ = std::fs::remove_file(&path);
        assert_eq!(found, [json!({ "ids": ["own-rule"] }), json!({ "ids": [] })]);
        Ok(())
    }
}
