//! The gate path of a unit: it settles on the systems mark and the code, size and format checks of its real diff (R-035, R-050, R-052, R-054, R-133).

use std::path::Path;

use kapel_code::signsdata::LanguageSigns;
use kapel_core::core::{Core, CoreError};
use kapel_gate::mark::Fingerprint;
use kapel_gate::review::Verdict;
use kapel_gate::steps::StepResult;
use kapel_gate::systemstore::OsResultStore;
use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;

use crate::codegate;
use crate::declaredvalue::DeclaredValueError;
use crate::sizegate;
use crate::status::MoveRecordError;
use crate::systemgate::{CommitSettled, RequiredSettingError, required_systems, settle_commit};
use crate::unitdiff::{UnitChange, UnitDiffError, read_unit_change_of, read_unit_raw_diff};

/// The commit of a unit at the gate and where its change is read from.
pub struct GateInput<'a> {
    pub project: &'a str,
    pub unit: &'a str,
    pub repo: &'a Path,
    pub base: &'a str,
    pub commit: &'a str,
    pub env_version: &'a str,
    /// The parent requirements of the unit's plan item, as "R-<n>".
    pub parents: &'a [String],
    /// True when `parents` is the unit's own list: each of them is asked for.
    pub own: bool,
}

/// Why the gate path did not settle the unit.
#[derive(Debug, thiserror::Error)]
pub enum GatePathError {
    #[error("{0}")]
    Required(#[from] RequiredSettingError),
    #[error("{0}")]
    Change(#[from] UnitDiffError),
    #[error("{0}")]
    Signs(#[from] codegate::SignsError),
    #[error("{0}")]
    Setting(#[from] DeclaredValueError),
    #[error("{0}")]
    Core(#[from] CoreError),
    #[error("cannot record the settle: {0:?}")]
    Move(MoveRecordError),
}

/// The signs of the unit's system and its change in the files of their languages (Rust without signs).
pub fn unit_judged_change(
    events: &[Recorded],
    project: &str,
    unit: &str,
    repo: &Path,
    (base, commit): (&str, &str),
) -> Result<(Vec<LanguageSigns>, UnitChange), GatePathError> {
    let languages = codegate::system_languages(project, unit, events)?;
    let extensions: Vec<String> = match languages.is_empty() {
        true => vec!["rs".to_string()],
        false => languages.iter().flat_map(|l| l.extensions.clone()).collect(),
    };
    let change = read_unit_change_of(repo, base, commit, &extensions)?;
    Ok((languages, change))
}

/// The signs the tests are judged by: those of the system, or the built-in Rust ones when it has none.
pub fn judging_signs(languages: Vec<LanguageSigns>) -> Vec<LanguageSigns> {
    match languages.is_empty() {
        true => vec![kapel_code::signsdata::builtin_rust()],
        false => languages,
    }
}

/// The code, size and format steps of the real diff of the unit's commit at `tip`, each recorded
/// as a fact of the journal; no gate result and no verdict.
pub fn diff_steps(
    core: &mut Core,
    input: &GateInput,
    tip: &Fingerprint,
    limits: &kapel_plan::Settings,
) -> Result<Vec<StepResult>, GatePathError> {
    let events = core.events_after(0);
    let (languages, change) = unit_judged_change(
        events,
        input.project,
        input.unit,
        input.repo,
        (input.base, input.commit),
    )?;
    let raw = read_unit_raw_diff(input.repo, input.base, input.commit)?;
    let signs = codegate::project_signs(input.repo, input.base, &languages)?;
    let judged = judging_signs(languages);
    let mut findings = codegate::find_weakenings(&change, &signs, &judged);
    let reviewed = codegate::weakening_reviewed(core.events_after(0), input.project, input.unit, tip);
    let on = codegate::weakening_check_on(core.events_after(0), input.project)?;
    let mut steps = if on {
        codegate::code_steps(&findings, reviewed)
    } else {
        Vec::new()
    };
    let mode = codegate::traceability_mode(core.events_after(0), input.project)?;
    let marks = match mode.as_str() {
        "off" => Vec::new(),
        _ => codegate::system_marks(input.project, input.unit, core.events_after(0))?,
    };
    if !marks.is_empty() {
        let applicable = codegate::touches_code(&change.diff, &judged, &marks);
        findings.trace = if applicable {
            let document = codegate::requirements_at(input.repo, input.base);
            codegate::trace_findings(&marks, &document, input.parents, input.own, &change.diff)
        } else {
            vec!["not applicable: the unit changes no source or test file".to_string()]
        };
        let red = applicable && mode == "gate" && !findings.trace.is_empty();
        let exit = Some(i32::from(red));
        steps.push(StepResult {
            name: codegate::TRACE_STEP.to_string(),
            exit,
        });
    }
    steps.extend(sizegate::size_steps(core, input, &raw, limits)?);
    codegate::record_code_checks(core, input.project, input.unit, input.commit, &findings, &steps)?;
    if !on {
        codegate::record_switched_off(core, input.project, input.unit, input.commit)?;
    }
    Ok(steps)
}

/// Settles the unit by the mark of its commit over the required systems, made worse by the code
/// checks of its real diff, size and formatting included; a diff or type signs that cannot be read
/// settle nothing.
pub fn settle_unit_gate(
    core: &mut Core,
    input: &GateInput,
    store: &OsResultStore,
    settings: &Settings,
    limits: &kapel_plan::Settings,
    verdict: &Verdict,
) -> Result<CommitSettled, GatePathError> {
    let tip = Fingerprint::of(input.commit, input.env_version);
    let required = required_systems(settings)?;
    let steps = diff_steps(core, input, &tip, limits)?;
    let mark = codegate::with_code_steps(&store.gate_mark(&tip, &required), &steps);
    settle_commit(core, input.project, input.unit, &mark, verdict, &tip).map_err(GatePathError::Move)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::declaredlog::override_setting;
    use crate::declaredvalue::effective_settings;
    use crate::projectlife::switch_project_system;
    use crate::sizegate::{FORMAT_STEP, SIZE_STEP};
    use crate::status::record_move_in;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use crate::unitdiff::tests::{commit, repository};
    use Os::{Linux, Windows};
    use kapel_device::card::Os;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::declared::Value as Declared;
    use kapel_env::package::{Package, Version};
    use kapel_gate::mark::GateMark;
    use kapel_gate::required::system_name;
    use kapel_gate::review::ReviewerFacts;
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_journal::State;
    use kapel_journal::Who;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::MoveProof;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_project::systemuse::given_out_event;
    use kapel_system::record::Author;
    use kapel_system::system::System;
    use serde_json::{Value, json};
    use std::error::Error;

    type Outcome = Result<(), Box<dyn Error>>;

    fn accepted(tip: Fingerprint) -> Result<Verdict, Box<dyn Error>> {
        reviewed(tip, true)
    }

    fn reviewed(tip: Fingerprint, accept: bool) -> Result<Verdict, Box<dyn Error>> {
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        Ok(Verdict::record(&facts, tip, accept, "text").map_err(|e| format!("{e:?}"))?)
    }

    /// U-1 at the gate on a real journal, its clean change committed in a real repository.
    struct Unit {
        repo: TestDir,
        _journal: TestDir,
        core: Core,
        base: String,
        tip: String,
        limits: kapel_plan::Settings,
        accept: bool,
        parents: Vec<String>,
        own: bool,
    }

    impl Unit {
        fn new(name: &str) -> Result<Self, Box<dyn Error>> {
            let repo = repository(&format!("gatepath-{name}"))?;
            std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
            let base = commit(&repo)?;
            std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
            let tip = commit(&repo)?;
            let journal = TestDir::new("gatepath", name)?;
            let mut core = Core::open(&journal.join("journal.jsonl"))?;
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::AtGate] {
                record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            Ok(Self {
                repo,
                _journal: journal,
                core,
                base,
                tip,
                limits: Default::default(),
                accept: true,
                parents: Vec::new(),
                own: false,
            })
        }

        fn back_to_gate(&mut self) -> Outcome {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            record_move_in(&mut self.core, "demo", "U-1", UnitStatus::AtGate, Role::Program, &proof)
                .map_err(|e| format!("{e:?}"))?;
            Ok(())
        }

        /// The size and format facts in the journal.
        fn size_records(&self) -> Vec<&str> {
            let kinds = self.core.events_after(0).iter().map(|r| r.event().kind.as_str());
            kinds.filter(|k| k.starts_with("size_") || *k == "format_off").collect()
        }

        /// Runs the gate path with a green Linux and this Windows exit code; gives the answer,
        /// the unit's status and the failed steps of the last gate result.
        fn gate(&mut self, windows: i32) -> Result<(CommitSettled, Option<UnitStatus>, Value), Box<dyn Error>> {
            let tip = Fingerprint::of(&self.tip, "1");
            let mut store = OsResultStore::default();
            for (system, exit) in [(Linux, 0), (Windows, windows)] {
                let steps = vec![StepResult {
                    name: "test".into(),
                    exit: Some(exit),
                }];
                store.record(system, GateMark::from_gate(&Gate { steps }, tip.clone()));
            }
            let mut settings = Settings::default();
            let words = [Linux, Windows].map(|os| system_name(os).to_string());
            settings.change_list("required_systems", &words, "owner", "start", 1)?;
            let input = GateInput {
                project: "demo",
                unit: "U-1",
                repo: &self.repo,
                base: &self.base,
                commit: &self.tip,
                env_version: "1",
                parents: &self.parents,
                own: self.own,
            };
            let settled = settle_unit_gate(
                &mut self.core,
                &input,
                &store,
                &settings,
                &self.limits,
                &reviewed(tip, self.accept)?,
            )?;
            let events = self.core.events_after(0);
            let status = State::from_events(events).status_in("demo", "U-1");
            let mut events = events.iter().map(|r| r.event());
            let mut checks = events.clone().filter(|e| e.kind == "code_check");
            assert!(checks.all(|e| e.project == "demo"));
            let result = events.rfind(|e| e.kind == "gate_result").and_then(|e| e.data.as_ref());
            let failed = result.ok_or("no gate_result")?["failed_steps"].clone();
            Ok((settled, status, failed))
        }
    }

    /// Runs the gate path of U-1 on an empty folder as the repository; gives the answer and the
    /// number of journal events it added.
    fn settle(
        name: &str,
        settings: &Settings,
    ) -> Result<(Result<CommitSettled, GatePathError>, usize), Box<dyn Error>> {
        let (repo, journal) = (
            TestDir::new("gatepath", &format!("{name}-repo"))?,
            TestDir::new("gatepath", &format!("{name}-journal"))?,
        );
        let mut core = Core::open(&journal.join("journal.jsonl"))?;
        let verdict = accepted(Fingerprint::of("tip", "1"))?;
        let input = GateInput {
            project: "demo",
            unit: "U-1",
            repo: &repo,
            base: "base",
            commit: "tip",
            env_version: "1",
            parents: &[],
            own: false,
        };
        let before = core.events_after(0).len();
        let store = OsResultStore::default();
        let settled = settle_unit_gate(&mut core, &input, &store, settings, &Default::default(), &verdict);
        Ok((settled, core.events_after(0).len() - before))
    }

    #[test]
    fn both_systems_green_and_a_clean_change_give_the_merge_queue() -> Outcome {
        let (settled, status, _) = Unit::new("green")?.gate(0)?;
        assert_eq!(settled, CommitSettled::Settled(UnitStatus::InMergeQueue));
        assert_eq!(status, Some(UnitStatus::InMergeQueue));
        Ok(())
    }

    #[test]
    fn windows_red_sends_the_unit_to_rework_and_names_windows() -> Outcome {
        let (settled, status, failed) = Unit::new("windows-red")?.gate(1)?;
        assert_eq!(settled, CommitSettled::Settled(UnitStatus::Running));
        assert_eq!(status, Some(UnitStatus::Running));
        assert_eq!(failed, json!(["windows: test"]));
        Ok(())
    }

    #[test]
    fn deleted_test_goes_to_rework_until_its_weakening_is_reviewed() -> Outcome {
        let mut unit = Unit::new("deleted-test")?;
        std::fs::write(unit.repo.join("lib.rs"), "//! A unit.\n#[test]\nfn kept() {}\n")?;
        unit.base = commit(&unit.repo)?;
        std::fs::write(unit.repo.join("lib.rs"), "//! A unit.\n")?;
        unit.tip = commit(&unit.repo)?;
        let (settled, status, failed) = unit.gate(0)?;
        assert_eq!(settled, CommitSettled::Settled(UnitStatus::Running));
        assert_eq!(status, Some(UnitStatus::Running));
        assert_eq!(failed, json!(["weakened tests"]));
        unit.back_to_gate()?;
        let tip = Fingerprint::of(&unit.tip, "1");
        let verdict = accepted(tip.clone())?;
        assert!(codegate::record_weakening_review(
            &mut unit.core,
            "demo",
            "U-1",
            &verdict,
            &tip
        )?);
        let (settled, status, _) = unit.gate(0)?;
        assert_eq!(settled, CommitSettled::Settled(UnitStatus::InMergeQueue));
        assert_eq!(status, Some(UnitStatus::InMergeQueue));
        Ok(())
    }

    #[test]
    fn above_the_limit_is_red_and_recorded_once_for_a_commit_settled_twice() -> Outcome {
        let mut unit = Unit::new("excess")?;
        (unit.limits.unit_size_limit, unit.accept) = (0, false);
        assert_eq!(unit.gate(0)?.2, json!([SIZE_STEP]));
        unit.back_to_gate()?;
        // The rejected review of the first settle does not turn the same commit into a fix round.
        unit.accept = true;
        assert_eq!(unit.gate(0)?.2, json!([SIZE_STEP]));
        assert_eq!(unit.size_records(), ["size_excess"]);
        Ok(())
    }

    #[test]
    fn diff_steps_alone_judge_the_size_and_a_later_settle_keeps_the_step() -> Outcome {
        let mut unit = Unit::new("steps-alone")?;
        unit.limits.unit_size_limit = 0;
        let input = GateInput {
            project: "demo",
            unit: "U-1",
            repo: &unit.repo,
            base: &unit.base,
            commit: &unit.tip,
            env_version: "1",
            parents: &[],
            own: false,
        };
        let before = unit.core.events_after(0).len();
        let tip = Fingerprint::of(&unit.tip, "1");
        let steps = diff_steps(&mut unit.core, &input, &tip, &unit.limits)?;
        let size = steps.iter().find(|s| s.name == SIZE_STEP);
        assert_eq!(size.and_then(|s| s.exit), Some(1));
        let mut added = unit.core.events_after(0).iter().skip(before);
        assert!(added.all(|r| ["code_check", "size_excess"].contains(&r.event().kind.as_str())));
        assert_eq!(unit.gate(0)?.2, json!([SIZE_STEP]));
        assert_eq!(unit.size_records(), ["size_excess"]);
        Ok(())
    }

    #[test]
    fn a_fix_round_within_tolerance_passes_and_is_recorded_once() -> Outcome {
        let mut unit = Unit::new("tolerance")?;
        (unit.limits.unit_size_limit, unit.limits.review_fix_tolerance) = (0, 1);
        unit.accept = false;
        unit.gate(0)?;
        std::fs::write(unit.repo.join("lib.rs"), "//! A unit.\npub fn fixed() {}\n")?;
        unit.tip = commit(&unit.repo)?;
        for accept in [false, true] {
            unit.back_to_gate()?;
            unit.accept = accept;
            assert_eq!(unit.gate(0)?.2, json!([]));
        }
        assert_eq!(unit.size_records(), ["size_excess", "size_tolerance"]);
        Ok(())
    }

    #[test]
    fn an_edit_that_turns_formatting_off_is_red() -> Outcome {
        let mut unit = Unit::new("format-off")?;
        // Joined at run time so this file's own diff does not contain the marker.
        let text = format!("//! A unit.\n#[{}::skip]\npub fn added() {{}}\n", "rustfmt");
        std::fs::write(unit.repo.join("lib.rs"), text)?;
        unit.tip = commit(&unit.repo)?;
        assert_eq!(unit.gate(0)?.2, json!([FORMAT_STEP]));
        assert_eq!(unit.size_records(), ["format_off"]);
        Ok(())
    }

    #[test]
    fn a_sign_declared_at_the_base_is_red_even_when_the_unit_removes_it() -> Outcome {
        let declared = "[[type_signs]]\nextension = \"rs\"\npattern = \"Box<dyn Any>\"\n";
        for (name, at_base, at_tip) in [
            ("sign-kept", Some(declared), Some(declared)),
            ("sign-removed", Some(declared), None),
            ("sign-none", None, None),
        ] {
            let mut unit = Unit::new(name)?;
            let file = unit.repo.join(".kapel/project.toml");
            std::fs::create_dir_all(unit.repo.join(".kapel"))?;
            if let Some(text) = at_base {
                std::fs::write(&file, text)?;
                unit.base = commit(&unit.repo)?;
            }
            if at_base.is_some() && at_tip.is_none() {
                std::fs::remove_file(&file)?;
            }
            std::fs::write(
                unit.repo.join("lib.rs"),
                "//! A unit.\npub fn added(_: Box<dyn Any>) {}\n",
            )?;
            unit.tip = commit(&unit.repo)?;
            let failed = unit.gate(0)?.2;
            let mut events = unit.core.events_after(0).iter().map(|r| r.event());
            let types = events.find_map(|e| e.data.as_ref().filter(|d| d["step"] == "weakened types"));
            let (exit, found, red) = match at_base {
                Some(_) => (1, json!(["lib.rs:2 Box<dyn Any>"]), json!(["weakened types"])),
                None => (0, json!([]), json!([])),
            };
            let expected = json!({"step": "weakened types", "exit": exit, "findings": found});
            assert_eq!((types, failed), (Some(&expected), red), "{name}");
        }
        Ok(())
    }

    /// Gives U-1 out under a system holding these Signs elements, then commits a python test at the
    /// base and `edited` at the tip; gives the red steps of the gate, or its error text.
    fn with_signs(name: &str, signs: &[(&str, &str)], edited: &str) -> Result<Result<Value, String>, Box<dyn Error>> {
        Ok(signed_unit(name, signs, edited, None)?
            .gate(0)
            .map(|g| g.2)
            .map_err(|e| e.to_string()))
    }

    /// The unit of `with_signs`, under a system that declares weakening_check, overridden to `check` when given.
    fn signed_unit(
        name: &str,
        signs: &[(&str, &str)],
        edited: &str,
        check: Option<(&str, &str)>,
    ) -> Result<Unit, Box<dyn Error>> {
        let mut unit = Unit::new(name)?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        let element = |id: &str, kind, text: &str| Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.into(),
        };
        let guard = element("guard", ElementKind::Guard, "g");
        let declared = "name = 'weakening_check'\ngroup = 'tests'\ndomain = { values = ['off', 'on'] }\n\
            default = 'on'\nreason = 'tests stay strong'";
        let traced = "name = 'req_traceability'\ngroup = 'requirements'\ndomain = { values = ['off', 'report', 'gate'] }\n\
            default = 'report'\nreason = 'tests name requirements'";
        let mark = "kind = 'test_mark'\nlanguage = 'python'\nextensions = ['py']\nmarker = 'covers:'";
        let mut elements = vec![guard, element("weakening_check", ElementKind::Setting, declared)];
        elements.push(element("req_traceability", ElementKind::Setting, traced));
        elements.push(element("mark", ElementKind::Data, mark));
        elements.extend(signs.iter().map(|(id, text)| element(id, ElementKind::Signs, text)));
        let package = Package {
            version: Version(1),
            elements,
            docs: vec![],
        };
        let made = System {
            name: "py".into(),
            logic: "build".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: package.clone(),
        };
        create_system(&mut unit.core, asked, made).map_err(|e| format!("{e:?}"))?;
        let reg = register(1, "demo", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        unit.core.record(registration_event(&reg, who(Role::Owner))?)?;
        switch_project_system(&mut unit.core, "demo", who(Role::Owner), "py")?;
        let record = given_out_event("demo", "U-1", unit.core.events_after(0)).ok_or("no record")?;
        unit.core.record(record)?;
        std::fs::write(unit.repo.join("t.py"), "def test_a():\n    assert 1\n")?;
        std::fs::create_dir(unit.repo.join("docs"))?;
        std::fs::write(
            unit.repo.join("docs/requirements.md"),
            "### R-001 One\n- What: a\n- Check: test: a\n",
        )?;
        unit.base = commit(&unit.repo)?;
        std::fs::write(unit.repo.join("t.py"), edited)?;
        unit.tip = commit(&unit.repo)?;
        if let Some((name, check)) = check {
            let all = effective_settings(unit.core.events_after(0), "demo")?;
            let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
            let value = Declared::Text(check.into());
            override_setting(&mut unit.core, "demo", &settings, name, value, &Actor::Center, "test")?;
        }
        Ok(unit)
    }

    #[test]
    fn the_signs_of_the_system_judge_the_tests_of_its_language() -> Outcome {
        let python = "language = \"python\"\nextensions = [\"py\"]\ntest_start = [\"def test_\"]\n\
            skip = [\"@pytest.mark.skip\"]\nchecks = [\"assert \"]\n";
        let skipped = "@pytest.mark.skip\ndef test_a():\n    assert 1\n";
        assert_eq!(
            with_signs("py-skip", &[("py", python)], skipped)?,
            Ok(json!(["weakened tests"]))
        );
        // A system without signs keeps the builtin Rust signs, which know nothing of python.
        assert_eq!(with_signs("py-none", &[], skipped)?, Ok(json!([])));
        Ok(())
    }

    #[test]
    fn req_traceability_decides_whether_a_parent_without_a_test_mark_is_red() -> Outcome {
        let plain = "def test_a():\n    assert 2\n";
        let marked = "# covers: R-001\ndef test_a():\n    assert 2\n";
        let cases = [
            ("gate", plain, json!(["traceability"])),
            ("gate", marked, json!([])),
            ("default", plain, json!([])),
        ];
        for (mode, edited, red) in cases {
            let set = (mode == "gate").then_some(("req_traceability", mode));
            let mut unit = signed_unit(&format!("trace-{mode}-{}", edited.len()), &[], edited, set)?;
            unit.parents = vec!["R-001".to_string()];
            assert_eq!(unit.gate(0)?.2, red);
            let events = unit.core.events_after(0).iter().filter_map(|r| r.event().data.clone());
            let found = events
                .filter(|d| d["step"] == "traceability")
                .flat_map(|d| d["findings"].as_array().cloned());
            let lacking = json!("finding: requirements | R-001 has no test naming it in this unit");
            assert_eq!(found.flatten().any(|f| f == lacking), edited == plain);
        }
        let mut off = signed_unit("trace-off", &[], plain, Some(("req_traceability", "off")))?;
        off.parents = vec!["R-001".to_string()];
        assert_eq!(off.gate(0)?.2, json!([]));
        let steps = off.core.events_after(0).iter().filter_map(|r| r.event().data.clone());
        assert!(steps.into_iter().all(|d| d["step"] != "traceability"));
        Ok(())
    }

    #[test]
    fn traceability_is_not_applicable_without_a_changed_source_or_test_file() -> Outcome {
        let not_applicable = json!(["not applicable: the unit changes no source or test file"]);
        let lacking = json!(["finding: requirements | R-001 has no test naming it in this unit"]);
        // The file the unit writes, or removes when there is no text.
        let cases = [
            ("gate", "notes.md", Some("a\n"), &not_applicable, json!([])),
            ("report", "notes.md", Some("a\n"), &not_applicable, json!([])),
            ("gate", "t.py", None, &lacking, json!(["traceability"])),
            ("gate", "new.rs", Some("//! N.\n"), &lacking, json!(["traceability"])),
        ];
        for (mode, file, text, found, red) in cases {
            let name = format!("applicable-{mode}-{file}");
            // "report" is the default, which cannot be set over itself.
            let set = (mode == "gate").then_some(("req_traceability", mode));
            let mut unit = signed_unit(&name, &[], "", set)?;
            unit.parents = vec!["R-001".to_string()];
            unit.base = unit.tip.clone();
            match text {
                Some(text) => std::fs::write(unit.repo.join(file), text)?,
                None => std::fs::remove_file(unit.repo.join(file))?,
            }
            unit.tip = commit(&unit.repo)?;
            assert_eq!(unit.gate(0)?.2, red, "{name}");
            let events = unit.core.events_after(0).iter().filter_map(|r| r.event().data.as_ref());
            let step = events.into_iter().find(|d| d["step"] == "traceability");
            let exit = i32::from(red != json!([]));
            let expected = json!({"step": "traceability", "exit": exit, "findings": found});
            assert_eq!(step, Some(&expected), "{name}");
        }
        Ok(())
    }

    #[test]
    fn weakening_check_off_runs_no_weakening_step_and_the_journal_says_why() -> Outcome {
        let skipped = "@pytest.mark.skip\ndef test_a():\n    assert 1\n";
        let python = "language = \"python\"\nextensions = [\"py\"]\ntest_start = [\"def test_\"]\n\
            skip = [\"@pytest.mark.skip\"]\nchecks = [\"assert \"]\n";
        let signs = [("py", python)];
        let steps = |unit: &Unit| -> Vec<Value> {
            let events = unit.core.events_after(0).iter().map(|r| r.event());
            events
                .filter(|e| e.kind == "code_check")
                .filter_map(|e| e.data.clone())
                .collect()
        };
        for (check, red) in [(Some("off"), json!([])), (None, json!(["weakened tests"]))] {
            let name = if check.is_some() { "check-off" } else { "check-default" };
            let mut unit = signed_unit(name, &signs, skipped, check.map(|c| ("weakening_check", c)))?;
            assert_eq!(unit.gate(0)?.2, red);
            let off = steps(&unit).iter().filter(|d| d["exit"].is_null()).count();
            assert_eq!(off, if check == Some("off") { 2 } else { 0 });
            let why = json!(["switched off by setting weakening_check"]);
            assert!(
                steps(&unit)
                    .iter()
                    .all(|d| (d["findings"] == why) == d["exit"].is_null())
            );
        }
        Ok(())
    }

    #[test]
    fn a_signs_element_that_does_not_parse_names_its_id() -> Outcome {
        let error = with_signs("py-broken", &[("bad-signs", "language = [")], "")?;
        assert!(error.is_err_and(|e| e.contains("bad-signs")));
        Ok(())
    }

    #[test]
    fn unset_required_systems_records_nothing() -> Outcome {
        let (settled, added) = settle("unset", &Settings::default())?;
        assert!(matches!(settled, Err(GatePathError::Required(_))));
        assert_eq!(added, 0);
        Ok(())
    }

    #[test]
    fn unreadable_change_records_nothing() -> Outcome {
        let mut settings = Settings::default();
        settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
        let (settled, added) = settle("unreadable", &settings)?;
        assert!(matches!(settled, Err(GatePathError::Change(_))));
        assert_eq!(added, 0);
        Ok(())
    }
}
