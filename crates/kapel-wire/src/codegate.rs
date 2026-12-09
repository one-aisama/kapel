//! The weakened-test and weakened-type checks of a unit as gate steps and journal records (R-052, R-054).

use crate::base::draft_in;
use crate::declaredvalue::{DeclaredValueError, effective_settings};
use crate::systemword::systems_from_journal;
use crate::unitdiff::{UnitChange, UnitDiffError};
use kapel_code::diff::FileDiff;
use kapel_code::signsdata::{LanguageSigns, parse_signs};
use kapel_code::types::{TypeSign, TypeWeakening, default_signs, type_check_exit, weakened_types};
use kapel_core::core::{Core, CoreError};
use kapel_env::class::ElementKind;
use kapel_env::datadecl::{TestMarkSpec, parse_test_mark};
use kapel_env::declared::Value as Declared;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::Verdict;
use kapel_gate::steps::{Gate, StepResult};
use kapel_gate::weaken::{Weakening, weaken_gate};
use kapel_journal::Recorded;
use kapel_model::{Role, RunOutcome};
use kapel_project::localproject::DeclaredSign;
use kapel_project::systemuse::system_of_unit;
use kapel_reqs::tracegate::{checked, lacking};
use serde::Deserialize;
use serde::de::Error as _;
use serde_json::json;
use std::path::Path;
use std::process::Command;

/// The name of the weakened-tests step, the one a review of weakened tests opens.
pub const TESTS_STEP: &str = "weakened tests";
const TYPES_STEP: &str = "weakened types";
/// The journal kind of the separate review of weakened tests.
const REVIEW_KIND: &str = "weakening_review";
pub(crate) const TRACE_STEP: &str = "traceability";
const PROJECT_FILE: &str = ".kapel/project.toml";

/// Why the signs of the project could not be read at the base.
#[derive(Debug, thiserror::Error)]
pub enum SignsError {
    #[error("{0}")]
    Git(#[from] UnitDiffError),
    #[error("type_signs of .kapel/project.toml at the base: {0}")]
    Malformed(#[from] toml::de::Error),
    #[error("the system of the unit cannot be read: {0}")]
    System(String),
    #[error("the signs element {0} does not parse: {1}")]
    Element(String, kapel_code::signsdata::SignsError),
}

/// The signs of the enabled Signs elements of the system the unit was given out under, in package
/// order; empty when the unit has no system or the system has none.
pub fn system_languages(project: &str, unit: &str, events: &[Recorded]) -> Result<Vec<LanguageSigns>, SignsError> {
    let Some(name) = system_of_unit(project, unit, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(|e| SignsError::System(format!("{e:?}")))?;
    let entry = store.get(&name).ok_or_else(|| SignsError::System(name.clone()))?;
    let signs = entry.system().package.elements.iter();
    let signs = signs.filter(|e| e.kind == ElementKind::Signs && e.enabled);
    signs
        .map(|e| parse_signs(&e.text).map_err(|error| SignsError::Element(e.id.clone(), error)))
        .collect()
}

/// The one key of the project file this check reads.
#[derive(Deserialize)]
struct ProjectSigns {
    #[serde(default)]
    type_signs: Vec<DeclaredSign>,
}

/// The type signs of the languages (the defaults when there are none), then those the project file
/// declares as committed at `base`, so a unit cannot drop the signs it is judged by; no such file
/// there gives the first part alone.
pub fn project_signs(repo: &Path, base: &str, languages: &[LanguageSigns]) -> Result<Vec<TypeSign>, SignsError> {
    if base.starts_with('-') {
        return Err(UnitDiffError::BadRevision(base.to_string()).into());
    }
    let git = |args: &[&str]| {
        let output = Command::new("git").arg("-C").arg(repo).args(args).output();
        let output = output.map_err(UnitDiffError::Io)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let args = args.join(" ");
            return Err(UnitDiffError::Git { args, stderr });
        }
        Ok(output.stdout)
    };
    let mut signs = default_signs();
    if !languages.is_empty() {
        signs.clear();
        for (e, p) in languages.iter().flat_map(|l| {
            l.extensions
                .iter()
                .flat_map(|e| l.type_widening.iter().map(move |p| (e, p)))
        }) {
            signs.push(TypeSign {
                extension: e.clone(),
                pattern: p.clone(),
            });
        }
    }
    if git(&["ls-tree", base, "--", PROJECT_FILE])?.is_empty() {
        return Ok(signs);
    }
    let bytes = git(&["show", &format!("{base}:{PROJECT_FILE}")])?;
    let text = String::from_utf8(bytes).map_err(|_| UnitDiffError::SourceNotUtf8 {
        revision: base.to_string(),
        path: PROJECT_FILE.to_string(),
    })?;
    for DeclaredSign { extension, pattern } in toml::from_str::<ProjectSigns>(&text)?.type_signs {
        if extension.trim().is_empty() || pattern.trim().is_empty() {
            return Err(toml::de::Error::custom("a sign is blank").into());
        }
        signs.push(TypeSign { extension, pattern });
    }
    Ok(signs)
}

/// What the two checks found in the change of a unit.
pub struct CodeFindings {
    pub tests: Vec<Weakening>,
    pub types: Vec<TypeWeakening>,
    /// What the traceability step found; empty until it runs (R-149).
    pub trace: Vec<String>,
}

/// Runs both checks on the change of a unit; the tests are judged by `signs_of_languages`, the types by `signs`.
pub fn find_weakenings(
    change: &UnitChange,
    signs: &[TypeSign],
    signs_of_languages: &[kapel_code::signsdata::LanguageSigns],
) -> CodeFindings {
    CodeFindings {
        tests: kapel_code::testchange::weakened_tests(&change.old, &change.new, signs_of_languages),
        types: weakened_types(&change.diff, signs),
        trace: Vec::new(),
    }
}

/// The two gate steps; the review mark opens only the tests check, never the type check.
pub fn code_steps(findings: &CodeFindings, tests_review_marked: bool) -> Vec<StepResult> {
    let tests = weaken_gate(&findings.tests, tests_review_marked).step_exit();
    let types = Some(type_check_exit(&findings.types));
    [(TESTS_STEP, tests), (TYPES_STEP, types)]
        .map(|(name, exit)| StepResult {
            name: name.to_string(),
            exit,
        })
        .into()
}

/// True unless the effective setting weakening_check of the project is off.
pub fn weakening_check_on(events: &[Recorded], project: &str) -> Result<bool, DeclaredValueError> {
    let all = effective_settings(events, project)?;
    let own = all.iter().find(|e| e.setting.declaration.name == "weakening_check");
    Ok(own.is_none_or(|e| e.setting.current != Declared::Text("off".into())))
}

/// The effective value of the setting req_traceability; a project without it is only reported to (R-149).
pub fn traceability_mode(events: &[Recorded], project: &str) -> Result<String, DeclaredValueError> {
    let all = effective_settings(events, project)?;
    let own = all.iter().find(|e| e.setting.declaration.name == "req_traceability");
    Ok(match own.map(|e| &e.setting.current) {
        Some(Declared::Text(mode)) => mode.clone(),
        _ => "report".to_string(),
    })
}

/// The test marks of the enabled Data elements of the system the unit works under; none without a system.
pub fn system_marks(project: &str, unit: &str, events: &[Recorded]) -> Result<Vec<TestMarkSpec>, SignsError> {
    let Some(name) = system_of_unit(project, unit, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(|e| SignsError::System(format!("{e:?}")))?;
    let entry = store.get(&name).ok_or_else(|| SignsError::System(name.clone()))?;
    let data = entry.system().package.elements.iter();
    Ok(data
        .filter(|e| e.kind == ElementKind::Data && e.enabled)
        .filter_map(|e| parse_test_mark(&e.text).ok())
        .collect())
}

/// The requirements path the project file at `base` declares.
#[derive(Deserialize)]
struct RequirementsPath {
    requirements: Option<String>,
}

/// The requirements document committed at `base`, at the path the project file there declares
/// (docs/requirements.md without one); none there means nothing for a test to check.
pub fn requirements_at(repo: &Path, base: &str) -> String {
    let show = |path: &str| {
        let shown = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["show", &format!("{base}:{path}")])
            .output();
        shown.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let declared = show(PROJECT_FILE)
        .ok()
        .and_then(|text| toml::from_str::<RequirementsPath>(&text).ok());
    let path = declared.and_then(|d| d.requirements);
    show(path.as_deref().unwrap_or("docs/requirements.md")).unwrap_or_default()
}

/// True when an old or new changed path has a source extension of the languages or one of a test mark.
pub fn touches_code(diff: &[FileDiff], languages: &[LanguageSigns], marks: &[TestMarkSpec]) -> bool {
    let sources = languages.iter().flat_map(|l| &l.extensions);
    let extensions: Vec<&String> = sources.chain(marks.iter().flat_map(|m| &m.extensions)).collect();
    let mut paths = diff.iter().flat_map(|f| [&f.old_path, &f.new_path]).flatten();
    paths.any(|path| {
        path.rsplit_once('.')
            .is_some_and(|(_, ext)| extensions.iter().any(|x| *x == ext))
    })
}

/// The finding of every test-checked requirement no added text of any mark's files names; for parents (not `own`)
/// only when none of them is named (R-149).
pub fn trace_findings(
    marks: &[TestMarkSpec],
    document: &str,
    parents: &[String],
    own: bool,
    diff: &[FileDiff],
) -> Vec<String> {
    let numbers: Vec<u32> = parents
        .iter()
        .filter_map(|p| p.strip_prefix("R-")?.parse().ok())
        .collect();
    let lacking = |mark: &TestMarkSpec| {
        let files = diff.iter().filter_map(|f| {
            let path = f.new_path.as_ref()?;
            let (_, ext) = path.rsplit_once('.')?;
            let text: Vec<&str> = f.added.iter().map(|l| l.text.as_str()).collect();
            mark.extensions
                .iter()
                .any(|x| x == ext)
                .then(|| (path.clone(), text.join("\n")))
        });
        lacking(document, &numbers, &files.collect::<Vec<_>>(), &mark.marker)
    };
    let per_mark: Vec<Vec<u32>> = marks.iter().map(lacking).collect();
    let all: Vec<&u32> = numbers
        .iter()
        .filter(|n| per_mark.iter().all(|found| found.contains(n)))
        .collect();
    // A unit without a list of its own is asked for at least one test-checked parent: one named parent settles it.
    if !own && all.len() < checked(document, &numbers).len() {
        return Vec::new();
    }
    all.into_iter()
        .map(|n| format!("finding: requirements | R-{n:03} has no test naming it in this unit"))
        .collect()
}

/// Appends one code_check event per step, with what its check found in the commit.
pub fn record_code_checks(
    core: &mut Core,
    project: &str,
    unit: &str,
    commit: &str,
    findings: &CodeFindings,
    steps: &[StepResult],
) -> Result<(), CoreError> {
    for step in steps {
        let found: Vec<String> = match step.name.as_str() {
            TESTS_STEP => findings.tests.iter().map(|w| format!("{w:?}")).collect(),
            TYPES_STEP => findings
                .types
                .iter()
                .map(|t| format!("{}:{} {}", t.path, t.line, t.pattern))
                .collect(),
            TRACE_STEP => findings.trace.clone(),
            _ => Vec::new(),
        };
        let data = json!({"step": step.name, "exit": step.exit, "findings": found});
        let mut event = draft_in(project, "code_check", Role::Program, Some(unit), data);
        event.commit = Some(commit.to_string());
        core.record(event)?;
    }
    Ok(())
}

/// Appends the code_check events of both steps that the setting weakening_check switched off.
pub fn record_switched_off(core: &mut Core, project: &str, unit: &str, commit: &str) -> Result<(), CoreError> {
    for step in [TESTS_STEP, TYPES_STEP] {
        let data = json!({"step": step, "exit": null, "findings": ["switched off by setting weakening_check"]});
        let mut event = draft_in(project, "code_check", Role::Program, Some(unit), data);
        event.commit = Some(commit.to_string());
        core.record(event)?;
    }
    Ok(())
}

/// Records the separate review of weakened tests by a fresh reviewer; a stale verdict records nothing.
/// True only for an accepted verdict made for the tip.
pub fn record_weakening_review(
    core: &mut Core,
    project: &str,
    unit: &str,
    verdict: &Verdict,
    tip: &Fingerprint,
) -> Result<bool, CoreError> {
    if !verdict.is_current(tip) {
        return Ok(false);
    }
    let data = json!({"fingerprint": tip.as_str(), "accepted": verdict.accepted(), "text": verdict.text()});
    core.record(draft_in(project, REVIEW_KIND, Role::Reviewer, Some(unit), data))?;
    Ok(verdict.accepted())
}

/// True when the latest weakening review of this unit and tip accepted it; the ordinary review never counts.
pub fn weakening_reviewed(events: &[kapel_journal::Recorded], project: &str, unit: &str, tip: &Fingerprint) -> bool {
    let latest = events
        .iter()
        .rev()
        .map(kapel_journal::Recorded::event)
        .filter(|e| {
            e.kind == REVIEW_KIND
                && e.who.role == Role::Reviewer
                && e.project == project
                && e.unit.as_deref() == Some(unit)
        })
        .filter_map(|e| e.data.as_ref())
        .find(|data| data["fingerprint"].as_str() == Some(tip.as_str()));
    latest.is_some_and(|data| data["accepted"].as_bool() == Some(true))
}

/// The mark with the code steps added: never better than `mark`. No per-system store keeps it,
/// so a later review mark can still open the same commit.
pub fn with_code_steps(mark: &GateMark, steps: &[StepResult]) -> GateMark {
    let step = |name: &str, exit| StepResult {
        name: name.to_string(),
        exit,
    };
    let mut all: Vec<StepResult> = mark.failed_steps().iter().map(|n| step(n, Some(1))).collect();
    let systems = match mark.outcome() {
        RunOutcome::Green => Some(Some(0)),
        RunOutcome::NoResult => Some(None),
        RunOutcome::Red => all.is_empty().then_some(Some(1)),
    };
    all.extend(systems.map(|exit| step("systems", exit)));
    all.extend_from_slice(steps);
    GateMark::from_gate(&Gate { steps: all }, mark.fingerprint().clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_code::codemap::SourceFile;
    use kapel_code::diff::parse_diff;
    use kapel_code::signsdata::builtin_rust;
    use kapel_gate::review::ReviewerFacts;
    use serde_json::Value;
    use std::error::Error;

    type Outcome = Result<(), Box<dyn Error>>;

    fn change(old: &str, new: &str, diff: &str) -> Result<UnitChange, Box<dyn Error>> {
        let files = |text: &str| {
            vec![SourceFile {
                path: "a.rs".into(),
                text: text.into(),
            }]
        };
        Ok(UnitChange {
            diff: parse_diff(diff)?,
            old: files(old),
            new: files(new),
        })
    }

    fn trace(parents: &[&str], own: bool, added: &str) -> Vec<String> {
        let document = "### R-001 A\n- What: a\n- Check: test: a\n- Source: n\n- Origin: derived\n\n\
                        ### R-002 B\n- What: b\n- Check: test: b\n- Source: n\n- Origin: derived\n";
        let mark = TestMarkSpec {
            language: "rust".into(),
            extensions: vec!["rs".into()],
            marker: "covers:".into(),
        };
        let line = kapel_code::diff::Line {
            number: 1,
            text: added.into(),
        };
        let file = FileDiff {
            new_path: Some("a.rs".into()),
            added: vec![line],
            ..FileDiff::default()
        };
        let parents: Vec<String> = parents.iter().map(|p| (*p).to_owned()).collect();
        trace_findings(&[mark], document, &parents, own, &[file])
    }

    #[test]
    fn one_named_test_checked_parent_of_two_passes_and_none_reds_both() {
        assert!(trace(&["R-001", "R-002"], false, "// covers: R-002").is_empty());
        assert_eq!(trace(&["R-001", "R-002"], false, "fn a() {}").len(), 2);
    }

    #[test]
    fn a_listed_requirement_left_unnamed_is_red_even_when_another_is_named() {
        let found = trace(&["R-001", "R-002"], true, "// covers: R-002");
        assert_eq!(
            found,
            ["finding: requirements | R-001 has no test naming it in this unit"]
        );
        assert!(trace(&["R-001", "R-002"], true, "// covers: R-001 R-002").is_empty());
    }

    fn exits(steps: &[StepResult]) -> Vec<(&str, Option<i32>)> {
        steps.iter().map(|s| (s.name.as_str(), s.exit)).collect()
    }

    /// Records the steps of the change, reopens the journal and returns the data of the events.
    fn journal(name: &str, change: &UnitChange) -> Result<Vec<Value>, Box<dyn Error>> {
        let dir = TestDir::new("codegate", name)?;
        let path = dir.join("j.jsonl");
        let findings = find_weakenings(change, &default_signs(), &[builtin_rust()]);
        let steps = code_steps(&findings, false);
        record_code_checks(&mut Core::open(&path)?, "demo", "U-1", "abc", &findings, &steps)?;
        let core = Core::open(&path)?;
        let events = core.events_after(0);
        let checks = events.iter().map(|r| r.event()).filter(|e| e.kind == "code_check");
        let mut data = Vec::new();
        for event in checks {
            assert_eq!((event.project.as_str(), event.who.role), ("demo", Role::Program));
            assert_eq!(
                (event.unit.as_deref(), event.commit.as_deref()),
                (Some("U-1"), Some("abc"))
            );
            data.extend(event.data.clone());
        }
        Ok(data)
    }

    #[test]
    fn deleted_and_lowered_tests_are_red_and_named_until_marked() -> Outcome {
        let old = "#[test] fn a() { assert!(x); } #[test] fn b() { assert!(n >= 90); }";
        let change = change(old, "#[test] fn b() { assert!(n >= 80); }", "")?;
        let findings = find_weakenings(&change, &default_signs(), &[builtin_rust()]);
        let red = [(TESTS_STEP, Some(1)), (TYPES_STEP, Some(0))];
        assert_eq!(exits(&code_steps(&findings, false)), red);
        let marked = [(TESTS_STEP, Some(0)), (TYPES_STEP, Some(0))];
        assert_eq!(exits(&code_steps(&findings, true)), marked);
        let names = [
            r#"Deleted("a.rs::a")"#,
            r#"LowerThreshold { test: "a.rs::b", from: 90, to: 80 }"#,
        ];
        let tests = json!({"step": TESTS_STEP, "exit": 1, "findings": names});
        assert_eq!(journal("tests", &change)?.first(), Some(&tests));
        Ok(())
    }

    #[test]
    fn any_type_is_red_even_with_the_mark() -> Outcome {
        let diff = "--- a/a.ts\n+++ b/a.ts\n@@ -3 +7 @@\n-let x: number;\n+let x: any;\n";
        let change = change("", "", diff)?;
        let steps = code_steps(&find_weakenings(&change, &default_signs(), &[builtin_rust()]), true);
        assert_eq!(exits(&steps), [(TESTS_STEP, Some(0)), (TYPES_STEP, Some(1))]);
        let types = json!({"step": TYPES_STEP, "exit": 1, "findings": ["a.ts:7 : any"]});
        assert_eq!(journal("types", &change)?.get(1), Some(&types));
        Ok(())
    }

    #[test]
    fn clean_change_gives_two_green_steps_in_the_journal() -> Outcome {
        let text = "#[test] fn a() { assert!(x); }";
        let change = change(text, text, "")?;
        let steps = code_steps(&find_weakenings(&change, &default_signs(), &[builtin_rust()]), false);
        assert_eq!(exits(&steps), [(TESTS_STEP, Some(0)), (TYPES_STEP, Some(0))]);
        let green = [TESTS_STEP, TYPES_STEP].map(|step| json!({"step": step, "exit": 0, "findings": []}));
        assert_eq!(journal("clean", &change)?, green);
        Ok(())
    }

    fn mark(name: &str, exit: Option<i32>) -> GateMark {
        let name = name.to_string();
        let steps = vec![StepResult { name, exit }];
        GateMark::from_gate(&Gate { steps }, Fingerprint::of("abc", "1"))
    }

    #[test]
    fn code_steps_only_make_the_mark_worse() {
        let tip = Fingerprint::of("abc", "1");
        let code = |exit| {
            let name = TESTS_STEP.to_string();
            [StepResult { name, exit }]
        };
        let red = with_code_steps(&mark("linux", Some(0)), &code(Some(1)));
        assert_eq!((red.outcome(), red.fingerprint()), (RunOutcome::Red, &tip));
        assert_eq!(red.failed_steps(), [TESTS_STEP]);
        assert!(with_code_steps(&mark("linux", Some(0)), &code(Some(0))).lets_pass(&tip));
        let waiting = with_code_steps(&mark("linux", None), &code(Some(0)));
        assert_eq!(waiting.outcome(), RunOutcome::NoResult);
        let kept = with_code_steps(&mark("windows", Some(1)), &code(Some(0)));
        assert_eq!(kept.outcome(), RunOutcome::Red);
        assert_eq!(kept.failed_steps(), ["windows"]);
    }

    #[test]
    fn red_mark_without_failed_steps_stays_red() -> Outcome {
        let tip = Fingerprint::of("abc", "1");
        let shape = json!({"fingerprint": tip.as_str(), "outcome": RunOutcome::Red, "failed_steps": []});
        let empty: GateMark = serde_json::from_value(shape)?;
        let green = [StepResult {
            name: TESTS_STEP.to_string(),
            exit: Some(0),
        }];
        let red = with_code_steps(&empty, &green);
        assert_eq!((red.outcome(), red.fingerprint()), (RunOutcome::Red, &tip));
        assert_eq!(red.failed_steps(), ["systems"]);
        Ok(())
    }

    #[test]
    fn weakening_review_of_one_project_does_not_count_for_another() -> Outcome {
        let dir = TestDir::new("codegate", "projects")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let tip = Fingerprint::of("abc", "1");
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let verdict = Verdict::record(&facts, tip.clone(), true, "text").map_err(|e| format!("{e:?}"))?;
        assert!(record_weakening_review(&mut core, "demo", "U-1", &verdict, &tip)?);
        assert!(weakening_reviewed(core.events_after(0), "demo", "U-1", &tip));
        assert!(!weakening_reviewed(core.events_after(0), "other", "U-1", &tip));
        Ok(())
    }

    #[test]
    fn only_the_latest_weakening_review_of_the_unit_and_tip_counts() -> Outcome {
        let dir = TestDir::new("codegate", "review")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let (old, tip) = (Fingerprint::of("abc", "1"), Fingerprint::of("abd", "1"));
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let verdict = |fp: &Fingerprint, accepted| {
            Verdict::record(&facts, fp.clone(), accepted, "text").map_err(|e| format!("{e:?}"))
        };
        crate::gateresult::record_review(&mut core, "demo", "U-1", &verdict(&tip, true)?, &tip)?;
        assert!(!weakening_reviewed(core.events_after(0), "demo", "U-1", &tip));
        let forged = json!({"fingerprint": tip.as_str(), "accepted": true});
        core.record(draft_in("demo", REVIEW_KIND, Role::Program, Some("U-1"), forged))?;
        assert!(!weakening_reviewed(core.events_after(0), "demo", "U-1", &tip));
        let before = core.events_after(0).len();
        assert!(!record_weakening_review(
            &mut core,
            "demo",
            "U-1",
            &verdict(&old, true)?,
            &tip
        )?);
        assert_eq!(core.events_after(0).len(), before);
        assert!(record_weakening_review(
            &mut core,
            "demo",
            "U-1",
            &verdict(&old, true)?,
            &old
        )?);
        assert!(!weakening_reviewed(core.events_after(0), "demo", "U-1", &tip));
        assert!(record_weakening_review(
            &mut core,
            "demo",
            "U-1",
            &verdict(&tip, true)?,
            &tip
        )?);
        assert!(weakening_reviewed(core.events_after(0), "demo", "U-1", &tip));
        assert!(!weakening_reviewed(core.events_after(0), "demo", "U-2", &tip));
        assert!(!record_weakening_review(
            &mut core,
            "demo",
            "U-1",
            &verdict(&tip, false)?,
            &tip
        )?);
        assert!(!weakening_reviewed(core.events_after(0), "demo", "U-1", &tip));
        drop(core);
        let core = Core::open(&path)?;
        let events = core.events_after(0).iter().rev().map(|r| r.event());
        let reviews: Vec<_> = events.filter(|e| e.kind == REVIEW_KIND).collect();
        assert!(reviews.iter().all(|e| e.project == "demo"));
        let last = reviews.iter().find_map(|e| e.data.as_ref());
        assert_eq!(last.map(|data| &data["text"]), Some(&json!("text")));
        Ok(())
    }
}
