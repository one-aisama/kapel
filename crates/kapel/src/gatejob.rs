//! The gate of a handed-in commit, run in its own thread on a fresh clone (R-053, R-058).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use kapel_code::mutants::LineRef;
use kapel_env::declared::Value;
use kapel_gate::knownfindings::KnownFindings;
use kapel_gate::knownred::KnownRed;
use kapel_gate::place::{Finding, Place};
use kapel_gate::steps::StepResult;
use kapel_journal::Recorded;
use kapel_model::RunOutcome;
use kapel_project::card::ProjectKind;
use kapel_project::fastchecks::Mutants;
use kapel_project::localproject::LocalProject;
use kapel_project::registry::registry;
use kapel_runs::local::{GateRun, Limiter, Step, Unstarted, run_gate_telling};
use kapel_runs::sandbox::{BuildDir, Sandbox};
use kapel_wire::declaredvalue::effective_settings;
use kapel_wire::knownredlog::{known_findings, known_red, linter_command};
use kapel_wire::quarantinelog::replay;
use kapel_wire::systemchecks::{SystemCheck, SystemChecksError};
use kapel_wire::unitclone::create_unit_folder;

use crate::findingsjournal::{self, CheckFindings, Told};
use crate::gatejudge::KnownJudge;
use crate::judgechecks;
use crate::knownlint;
use crate::mutantlist::BUSY;
use crate::mutantlist::ListAsk;
use crate::mutantlist::missing_tools_of;
use crate::mutantpick::MutantPick;
use crate::mutantrun::{MutantAsk, finding_line, gate_exit, run_in_clone, survived_text};
use crate::remoteclone::core_git;
use crate::stepoutput::judged_tail;
use crate::suite::{Suites, unrun};
use crate::unitdirs::base_of;

/// What the name of the step of a system check starts with; the id of the check follows.
pub(crate) const SYSTEM_CHECK: &str = "system check ";

/// A sibling path of a gate folder: the suffix is appended, so a dot in the unit name keeps it unique.
pub(crate) fn beside(folder: &Path, suffix: &str) -> PathBuf {
    let mut name = folder.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// The project's gate steps, then the unit's own check when it is not blank.
/// The unit check gets the longest declared time, or `default_timeout_secs` when none is declared.
pub fn gate_steps(project: &LocalProject, unit_check: &str, default_timeout_secs: u64) -> Vec<Step> {
    let mut steps: Vec<Step> = project
        .gate
        .iter()
        .map(|step| Step {
            name: step.name.clone(),
            run: step.run.clone(),
            heavy: step.heavy,
            timeout_secs: step.timeout,
        })
        .collect();
    if !unit_check.trim().is_empty() {
        let longest = steps.iter().map(|step| step.timeout_secs).max();
        steps.push(Step {
            name: "unit check".to_owned(),
            run: unit_check.to_owned(),
            heavy: true,
            timeout_secs: longest.unwrap_or(default_timeout_secs),
        });
    }
    steps
}

/// The steps of [`gate_steps`] with the checks of the unit's system before the unit check.
/// Checks that cannot be told become a first step that is never run, so the gate is not green.
pub fn with_system_checks(
    mut steps: Vec<Step>,
    unit_check: &str,
    checks: Result<Vec<SystemCheck>, SystemChecksError>,
    default_timeout_secs: u64,
) -> Vec<Step> {
    let checks = match checks {
        Ok(checks) => checks,
        Err(error) => {
            eprintln!("kapel: no result for the system checks: {error}");
            let unknown = Step {
                name: "system checks".to_owned(),
                run: String::new(),
                heavy: false,
                timeout_secs: 0,
            };
            steps.insert(0, unknown);
            return steps;
        }
    };
    let longest = steps.iter().map(|step| step.timeout_secs).max();
    let own = if unit_check.trim().is_empty() {
        None
    } else {
        steps.pop()
    };
    steps.extend(checks.into_iter().map(|check| Step {
        name: format!("{SYSTEM_CHECK}{}", check.id),
        run: check.script,
        heavy: true,
        timeout_secs: longest.unwrap_or(default_timeout_secs),
    }));
    steps.extend(own);
    steps
}

/// Runs the gate on a fresh clone of exactly `commit` under `units`, and removes the clone.
/// Never in the agent's folder: the reviewer works there at the same time, and its ignored
/// files must not count. A clone that cannot be made gives no result. `project` picks the
/// project store of the gate (R-077). Setting `cancel` stops the gate with no result (R-055).
#[allow(clippy::too_many_arguments, reason = "each is one input of the gate thread")]
pub fn spawn_gate(
    repo: PathBuf,
    units: PathBuf,
    unit: String,
    commit: String,
    steps: Vec<Step>,
    limiter: Limiter,
    project: String,
    cancel: Arc<AtomicBool>,
) -> JoinHandle<GateRun> {
    let suites = Suites::default();
    spawn_gate_telling(
        repo,
        units,
        unit,
        commit,
        steps,
        limiter,
        project,
        cancel,
        None,
        suites,
        None,
        None,
        MutantPick::default(),
        FromJournal::default(),
    )
}

/// What the journal says about the tests of a project, for its gate.
#[derive(Clone, Default)]
pub(crate) struct FromJournal {
    /// The tests out of the gate; `None` unless the setting `flaky_quarantine` is on (R-150).
    pub(crate) quarantined: Option<Vec<String>>,
    /// The known red; `None` unless the project is an existing one (R-112).
    pub(crate) known: Option<KnownRed>,
    /// The known findings of the checks; `None` unless the project is an existing one (R-112).
    pub(crate) findings: Option<KnownFindings>,
    /// The command of the linter whose findings are known.
    pub(crate) linter: Option<String>,
}

impl FromJournal {
    /// Whether the steps of a gate are judged by it.
    pub(crate) fn judges(&self) -> bool {
        self.quarantined.as_ref().is_some_and(|out| !out.is_empty()) || self.known.is_some()
    }
}

/// The quarantined tests and the known red of `project`.
pub(crate) fn quarantined(events: &[Recorded], project: &str) -> FromJournal {
    let settings = effective_settings(events, project).unwrap_or_default();
    let on = settings.iter().any(|one| {
        let set = &one.setting;
        set.declaration.name == "flaky_quarantine" && set.current == Value::Text("on".to_owned())
    });
    let existing = registry(events)
        .iter()
        .any(|one| one.card.name == project && one.card.kind == ProjectKind::Existing);
    FromJournal {
        quarantined: on.then(|| replay(events, project).1.out_of_gate()),
        known: existing.then(|| known_red(events, project)),
        findings: existing.then(|| known_findings(events, project)),
        linter: linter_command(events, project),
    }
}

/// Judges the red steps of `run` that name failing tests by the quarantined tests (R-150) and the
/// known red (R-112), its red system checks by the known findings, and with `lint`, the tracked and
/// the changed files, its red step `lint` by the files the unit changes. A step with only such
/// failures turns green and the steps after it run; each judgment is told as a note. A step that
/// exits 0 and names a new failing test turns red, and the steps after it do not count.
fn judge_known(
    run: &mut GateRun,
    judge: &KnownJudge,
    (folder, steps, limiter, sandbox): (&Path, &[Step], &Limiter, &Sandbox),
    (stop, started): (Option<&AtomicBool>, Option<&Sender<String>>),
    told: Option<(&Sender<Told>, &str, &str)>,
) {
    let mut at = 0;
    while let Some(step) = run.gate.steps.get_mut(at) {
        let output = folder.join(".git").join(format!("kapel-step-output-{at}"));
        let command = steps.get(at).map_or("", |step| step.run.as_str());
        let linter = judge.is_linter(&step.name, command);
        let (text, cut) = if linter {
            knownlint::whole_output(&output)
        } else {
            (judged_tail(&output).unwrap_or_default(), false)
        };
        let passed = step.exit == Some(0);
        let Some((green, check, note)) = judge.judge_step((&step.name, command), step.exit, (&text, cut)) else {
            if passed {
                at += 1;
                continue;
            }
            return;
        };
        if let Some((to, unit, commit)) = told {
            // A feed that is gone journals nothing any more.
            drop(to.send(Told::Findings(CheckFindings {
                unit: unit.to_owned(),
                commit: commit.to_owned(),
                check: check.to_owned(),
                findings: vec![Finding {
                    place: Place::Unknown,
                    text: note.clone(),
                }],
            })));
        }
        if !green {
            if passed {
                judgechecks::fail_at(run, folder, at);
                // The journal and the owner notice read the end of the step from its output.
                judgechecks::add_line(&output, &note);
            }
            return;
        }
        at += 1;
        if passed {
            continue;
        }
        step.exit = Some(0);
        let rest = run_gate_telling(folder, &steps[at..], limiter, sandbox, stop, started);
        run.gate.steps.truncate(at);
        run.gate.steps.extend(rest.gate.steps);
        run.crashed.extend(rest.crashed);
        run.unstarted.extend(rest.unstarted);
        run.limiter_busy |= rest.limiter_busy;
        run.missing_tools.extend(rest.missing_tools);
        run.missing_steps.extend(rest.missing_steps);
        run.missing_tools.sort();
        run.missing_tools.dedup();
    }
}

/// Judges the steps of the merge gate that ran in `folder` as the unit gate does ([`judge_known`]);
/// `lint` holds the tracked files and the files the merge changes.
pub(crate) fn judge_merge(
    run: &mut GateRun,
    from: &FromJournal,
    at: (&Path, &[Step], &Limiter, &Sandbox),
    lint: Option<(Vec<String>, Option<Vec<String>>)>,
) {
    let by = KnownJudge {
        quarantined: from.quarantined.clone().unwrap_or_default(),
        known: from.known.clone(),
        findings: from.findings.clone(),
        lint,
        linter: from.linter.clone(),
    };
    judge_known(run, &by, at, (None, None), None);
}

/// The tracked files of the clone in `folder`; none when git cannot tell, so no linter is excused.
pub(crate) fn tracked_files(folder: &Path) -> Vec<String> {
    let listed = core_git(folder, &["ls-files", "-z"]).unwrap_or_default();
    let text = String::from_utf8_lossy(&listed);
    text.split_terminator('\0').map(str::to_owned).collect()
}

const NO_TABLE: &str = "mutants: wanted by the setting, but the project file has no [mutants] table; none run";

/// [`spawn_gate`] whose owner can receive on the other end of `started` the name of each step
/// just before it starts (R-104). The channel closes when the gate thread ends. Each of the
/// `suites` among the steps runs in parts, and their times are kept in `units` (R-071). The
/// findings of a red system check are sent to `findings` (R-145). A limiter too busy to run a
/// list command gives a busy report with no step run, as a busy step does (R-072). With
/// `mutants`, a green gate gets one more step that runs them in the same clone (R-056), unless
/// `pick` says the unit gets none; the reason is then a note of the check `mutants` (R-154).
/// Without `mutants`, a unit that a declared setting gives mutants gets a note that none ran.
/// With quarantined tests, each step gets in `KAPEL_QUARANTINED` the file of their names (R-150).
/// With quarantined tests or a known red, the steps are judged by [`judge_known`].
#[allow(clippy::too_many_arguments, reason = "each is one input of the gate thread")]
pub(crate) fn spawn_gate_telling(
    repo: PathBuf,
    units: PathBuf,
    unit: String,
    commit: String,
    steps: Vec<Step>,
    limiter: Limiter,
    project: String,
    cancel: Arc<AtomicBool>,
    started: Option<Sender<String>>,
    suites: Suites,
    findings: Option<Sender<Told>>,
    mutants: Option<Mutants>,
    pick: MutantPick,
    from_journal: FromJournal,
) -> JoinHandle<GateRun> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::thread::spawn(move || {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = units.join(format!("gate-{unit}-{}-{number}", std::process::id()));
        if let Err(error) = create_unit_folder(&repo, &folder, &unit, &commit) {
            eprintln!("kapel: no gate for unit {unit:?}: {error}");
            return unrun(&steps, false);
        }
        let mut sandbox = Sandbox {
            project: Some(project.clone()),
            ..crate::wingate::sandbox()
        };
        if let Some(names) = &from_journal.quarantined {
            let file = folder.join(".git").join("kapel-quarantined");
            let lines: String = names.iter().map(|name| format!("{name}\n")).collect();
            if let Err(error) = std::fs::write(&file, lines) {
                eprintln!("kapel: no gate for unit {unit:?}: the quarantined tests are not written: {error}");
                drop(std::fs::remove_dir_all(&folder));
                return unrun(&steps, false);
            }
            let path = file.to_string_lossy().into_owned();
            sandbox.vars.insert("KAPEL_QUARANTINED".to_owned(), path);
        }
        // The report of a missing tool lies in a build folder; only a cargo project gets one of its own.
        let reports = (!folder.join("Cargo.toml").exists()).then(|| beside(&folder, "reports"));
        if let Some(path) = reports.as_ref().filter(|path| std::fs::create_dir_all(path).is_ok()) {
            sandbox.build = Some(BuildDir {
                var: "KAPEL_BUILD".to_owned(),
                path: path.clone(),
            });
        }
        let mut busy = false;
        let expanded = suites.expand(steps.clone(), &folder, &units, &limiter, &sandbox, &mut busy);
        if busy {
            // A failed removal must not change the result of the gate.
            drop(std::fs::remove_dir_all(&folder));
            drop(reports.map(std::fs::remove_dir_all));
            return unrun(&steps, true);
        }
        let mut steps = expanded;
        let out = from_journal.quarantined.unwrap_or_default();
        let judged = !out.is_empty() || from_journal.known.is_some();
        if findings.is_some() || judged {
            steps = findingsjournal::keeping_output(steps);
        }
        let changed = base_of(&units, &unit).and_then(|base| crate::touched::changed(&repo, &base, &commit));
        // Listed before any step runs: a step can write the git config of the clone (R-077).
        let tracked = from_journal.known.as_ref().map(|_| tracked_files(&folder));
        let (stop, started) = (Some(&*cancel), started.as_ref());
        let mut run = run_gate_telling(&folder, &steps, &limiter, &sandbox, stop, started);
        if judged {
            let (known, checks) = (from_journal.known.as_ref(), from_journal.findings.as_ref());
            let lint = tracked.map(|tracked| (tracked, changed.clone()));
            let by = KnownJudge {
                quarantined: out,
                known: known.cloned(),
                findings: checks.cloned(),
                lint,
                linter: from_journal.linter.clone(),
            };
            let at = (folder.as_path(), steps.as_slice(), &limiter, &sandbox);
            let told = findings.as_ref().map(|to| (to, unit.as_str(), commit.as_str()));
            judge_known(&mut run, &by, at, (stop, started), told);
        }
        suites.keep_times(&folder, &units);
        if let Some(to) = &findings {
            let of = (unit.as_str(), commit.as_str());
            let stopped = cancel.load(Ordering::SeqCst);
            findingsjournal::tell_ends(
                to,
                of,
                &folder,
                (&run.gate, &run.unstarted, &run.missing_steps),
                stopped,
            );
            findingsjournal::tell_outcomes(to, of, &folder, &run.gate);
            findingsjournal::tell(to, of, &folder, &run.gate, &limiter, &sandbox);
        }
        let green = run.gate.outcome() == RunOutcome::Green;
        let why = match (&mutants, pick.skipped(changed.as_deref())) {
            (Some(_), why) => why,
            (None, None) if pick.declared => Some(NO_TABLE.to_owned()),
            (None, _) => None,
        };
        let why = why.filter(|_| green);
        if let Some(why) = why {
            // A feed that is gone journals nothing any more.
            if let Some(to) = &findings {
                drop(to.send(Told::Findings(CheckFindings {
                    unit: unit.clone(),
                    commit: commit.clone(),
                    check: "mutants".to_owned(),
                    findings: vec![Finding {
                        place: Place::Unknown,
                        text: why,
                    }],
                })));
            }
        } else if let Some(commands) = mutants.filter(|_| green) {
            let name = "mutants".to_owned();
            if let Some(started) = started {
                drop(started.send(name.clone()));
            }
            let list = ListAsk {
                project,
                limiter,
                timeout: commands.timeout,
            };
            let end = match base_of(&units, &unit) {
                Some(base) => mutants_exit(
                    &MutantAsk {
                        list,
                        repo,
                        folder: folder.clone(),
                        base,
                        commit: commit.clone(),
                        commands,
                        // Beside the unit folders, outside every agent's write root.
                        store: units.join(format!("{unit}.mutants.json")),
                        pick,
                    },
                    &cancel,
                    findings.as_ref().map(|to| (to, unit.as_str())),
                ),
                None => {
                    eprintln!("kapel: no mutants for unit {unit:?}: it has no base");
                    MutantsEnd::default()
                }
            };
            if let Some(why) = &end.why {
                eprintln!("kapel: no result for the mutants of {commit}: {why}");
                if let Some(to) = &findings {
                    findingsjournal::tell_no_result(to, (&unit, &commit), &name, why);
                }
                run.unstarted.push(Unstarted {
                    step: name.clone(),
                    text: why.clone(),
                });
            }
            run.limiter_busy |= end.busy;
            run.missing_tools.extend(end.missing);
            run.missing_tools.sort();
            run.missing_tools.dedup();
            run.gate.steps.push(StepResult { name, exit: end.exit });
        }
        drop(reports.map(std::fs::remove_dir_all));
        // A red gate keeps its folder, so the cause stays to be read; a failed removal must not
        // change the result of the gate.
        if run.limiter_busy || run.gate.outcome() != RunOutcome::Red {
            drop(std::fs::remove_dir_all(&folder));
        }
        run
    })
}

/// `commands` with the `[mutants]` commands and the setting: a stored gate is reused only with the same ones (R-056).
pub(crate) fn keyed(mut commands: Vec<String>, mutants: Option<(&Mutants, &MutantPick)>) -> Vec<String> {
    if let Some((m, pick)) = mutants {
        commands.push(format!(
            "mutants {} | {} | {} | {} | {} {:?}",
            m.coverage, m.candidates, m.run, m.timeout, pick.value, pick.sensitive
        ));
    }
    commands
}

/// The `mutants` step of `ask` in its clone, which the caller made and removes (R-056), with the
/// reason it gave no result, if any, and the tools it missed.
pub(crate) fn mutants_step(ask: &MutantAsk, cancel: &AtomicBool) -> (StepResult, Option<Unstarted>, Vec<String>) {
    let end = mutants_exit(ask, cancel, None);
    if let Some(why) = &end.why {
        eprintln!("kapel: no result for the mutants of {}: {why}", ask.commit);
    }
    let name = "mutants".to_owned();
    let unstarted = end.why.map(|text| Unstarted {
        step: name.clone(),
        text,
    });
    (StepResult { name, exit: end.exit }, unstarted, end.missing)
}

/// How the `mutants` step ended: its exit, whether the limiter was too busy to run it (R-072), the
/// tools it missed, and the error text when it failed for any other reason.
#[derive(Debug, Default)]
struct MutantsEnd {
    exit: Option<i32>,
    busy: bool,
    missing: Vec<String>,
    why: Option<String>,
}

/// The end of the `mutants` step; what survived or failed is told on standard error, and the survivors also go to `told`, the sender
/// of the findings and the unit, as the findings of a check `mutants` for the journal.
fn mutants_exit(ask: &MutantAsk, cancel: &AtomicBool, told: Option<(&Sender<Told>, &str)>) -> MutantsEnd {
    let judged = run_in_clone(ask, cancel);
    match &judged {
        Err(_) => {}
        Ok(run) if !run.survivors.is_empty() => {
            for (at, change) in &run.survivors {
                eprintln!("{}", finding_line(at, change));
            }
            if let Some((to, unit)) = told {
                let place = |(at, change): &(LineRef, String)| Finding {
                    place: Place::Line {
                        file: at.path.clone(),
                        line: at.line,
                    },
                    text: survived_text(change),
                };
                // A feed that is gone journals nothing any more.
                drop(to.send(Told::Findings(CheckFindings {
                    unit: unit.to_owned(),
                    commit: ask.commit.clone(),
                    check: "mutants".to_owned(),
                    findings: run.survivors.iter().map(place).collect(),
                })));
            }
        }
        Ok(_) => {}
    }
    let error = judged.as_ref().err();
    let busy = error.is_some_and(|error| error == BUSY);
    MutantsEnd {
        exit: gate_exit(&judged),
        busy,
        missing: error.map(|error| missing_tools_of(error)).unwrap_or_default(),
        why: error.filter(|_| !busy).cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use kapel_gate::steps::Gate;
    use kapel_project::localproject::{GateStep, parse_project};

    #[test]
    fn dotted_unit_gate_folders_get_their_own_reports_folders() {
        let one = Path::new("/u/gate-fix-0.5.0-1-1234-0");
        let two = Path::new("/u/gate-fix-0.5.0-2-1234-0");
        assert_ne!(beside(one, "reports"), beside(two, "reports"));
        assert_eq!(beside(one, "reports"), Path::new("/u/gate-fix-0.5.0-1-1234-0.reports"));
    }

    fn project(gate: &[(&str, bool, u64)]) -> Result<LocalProject, Box<dyn std::error::Error>> {
        let text = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            [roles.executor]
            model = "model-a"
            effort = "medium"
            [roles.reviewer]
            model = "model-b"
            effort = "high"
        "#;
        let mut project = parse_project(text)?;
        project.gate = gate
            .iter()
            .map(|&(name, heavy, timeout)| GateStep {
                name: name.to_owned(),
                run: format!("run {name}"),
                list: None,
                heavy,
                windows: false,
                timeout,
            })
            .collect();
        Ok(project)
    }

    fn step(name: &str, run: &str, heavy: bool, timeout_secs: u64) -> Step {
        Step {
            name: name.to_owned(),
            run: run.to_owned(),
            heavy,
            timeout_secs,
        }
    }

    #[test]
    fn project_steps_keep_order_and_the_unit_check_comes_last() -> Result<(), Box<dyn std::error::Error>> {
        let project = project(&[("fmt", false, 60), ("test", true, 900), ("lint", false, 30)])?;
        let mapped = [
            step("fmt", "run fmt", false, 60),
            step("test", "run test", true, 900),
            step("lint", "run lint", false, 30),
        ];
        let mut checked = mapped.to_vec();
        checked.push(step("unit check", "make check", true, 900));
        assert_eq!(gate_steps(&project, "make check", 600), checked);
        for blank in ["", " \n\t"] {
            assert_eq!(gate_steps(&project, blank, 600), mapped);
        }
        Ok(())
    }

    #[test]
    fn without_project_steps_the_unit_check_has_its_own_limit() -> Result<(), Box<dyn std::error::Error>> {
        let got = gate_steps(&project(&[])?, "make check", 600);
        assert_eq!(got, [step("unit check", "make check", true, 600)]);
        Ok(())
    }

    #[test]
    fn the_passed_limit_is_used_only_when_no_step_declares_one() -> Result<(), Box<dyn std::error::Error>> {
        let got = gate_steps(&project(&[])?, "make check", 77);
        assert_eq!(got, [step("unit check", "make check", true, 77)]);
        let declared = gate_steps(&project(&[("fmt", false, 60)])?, "make check", 77);
        assert_eq!(declared[1], step("unit check", "make check", true, 60));
        let got = with_system_checks(Vec::new(), "", Ok(checks(&["a"])), 55);
        assert_eq!(got[0].timeout_secs, 55);
        Ok(())
    }

    fn checks(ids: &[&str]) -> Vec<SystemCheck> {
        let check = |id: &&str| SystemCheck {
            id: (*id).to_owned(),
            script: format!("script {id}"),
        };
        ids.iter().map(check).collect()
    }

    #[test]
    fn system_checks_run_between_the_project_steps_and_the_unit_check() -> Result<(), Box<dyn std::error::Error>> {
        let two = project(&[("fmt", false, 60), ("test", true, 900)])?;
        let system = |id: &str, timeout| step(&format!("system check {id}"), &format!("script {id}"), true, timeout);
        for unit_check in ["make check", " "] {
            let before = gate_steps(&two, unit_check, 600);
            let mut want = before.clone();
            want.splice(2..2, [system("a", 900), system("b", 900)]);
            let got = with_system_checks(before.clone(), unit_check, Ok(checks(&["a", "b"])), 600);
            assert_eq!(got, want);
            assert_eq!(
                with_system_checks(before.clone(), unit_check, Ok(Vec::new()), 600),
                before
            );
        }
        let none = gate_steps(&project(&[])?, "make check", 600);
        let got = with_system_checks(none.clone(), "make check", Ok(checks(&["a"])), 600);
        assert_eq!(got, [system("a", 600), none[0].clone()]);
        Ok(())
    }

    fn unknown_system() -> Result<Vec<SystemCheck>, SystemChecksError> {
        Err(SystemChecksError::Unknown("ghost".to_owned()))
    }

    #[test]
    fn unknown_system_checks_become_a_first_step_that_is_never_run() -> Result<(), Box<dyn std::error::Error>> {
        let before = gate_steps(&project(&[("fmt", false, 60)])?, "make check", 600);
        let got = with_system_checks(before.clone(), "make check", unknown_system(), 600);
        assert_eq!(got[0], step("system checks", "", false, 0));
        assert_eq!(got[1..], before);
        Ok(())
    }

    /// A temp folder with a repository `repo` of one commit that has `a.txt`; removed on drop.
    #[cfg(target_os = "linux")]
    struct Temp(kapel_model::testdir::TestDir);

    #[cfg(target_os = "linux")]
    impl Temp {
        fn new(label: &str) -> std::io::Result<Self> {
            let temp = Self(kapel_model::testdir::TestDir::new(&format!("gatejob-{label}"))?);
            std::fs::create_dir_all(temp.0.join("repo"))?;
            temp.git(&["init", "-q"])?;
            std::fs::write(temp.0.join("repo/a.txt"), "a\n")?;
            temp.git(&["add", "a.txt"])?;
            temp.git(&["commit", "-q", "-m", "a"])?;
            Ok(temp)
        }

        fn git(&self, args: &[&str]) -> std::io::Result<String> {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(self.0.join("repo"))
                .args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"])
                .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args)
                .output()?;
            assert!(output.status.success(), "git {args:?}");
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        }

        fn gate(&self, commit: &str) -> std::thread::Result<Gate> {
            self.gate_of(commit, vec![step("has a", "test -f a.txt", false, 30)])
        }

        fn gate_of(&self, commit: &str, steps: Vec<Step>) -> std::thread::Result<Gate> {
            let (repo, units) = (self.0.join("repo"), self.0.join("units"));
            let limiter = Limiter::default();
            let (unit, project) = ("U-1".to_owned(), "demo".to_owned());
            let (commit, cancel) = (commit.to_owned(), Arc::default());
            let thread = spawn_gate(repo, units, unit, commit, steps, limiter, project, cancel);
            thread.join().map(|run| run.gate)
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_green_gate_leaves_no_gate_folder() -> std::io::Result<()> {
        let temp = Temp::new("green")?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let outcome = temp.gate(&commit).map(|gate| gate.outcome());
        assert!(matches!(outcome, Ok(RunOutcome::Green)), "{outcome:?}");
        assert_eq!(std::fs::read_dir(temp.0.join("units"))?.count(), 0);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_red_gate_keeps_its_gate_folder() -> std::io::Result<()> {
        let temp = Temp::new("red")?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let steps = vec![step("no b", "test -f b.txt", false, 30)];
        let outcome = temp.gate_of(&commit, steps).map(|gate| gate.outcome());
        assert!(matches!(outcome, Ok(RunOutcome::Red)), "{outcome:?}");
        assert_eq!(std::fs::read_dir(temp.0.join("units"))?.count(), 1);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_gate_with_unknown_system_checks_is_not_green() -> std::io::Result<()> {
        let temp = Temp::new("system")?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let steps = vec![step("has a", "test -f a.txt", false, 30)];
        let steps = with_system_checks(steps, "", unknown_system(), 600);
        let outcome = temp.gate_of(&commit, steps).map(|gate| gate.outcome());
        assert!(matches!(outcome, Ok(RunOutcome::NoResult)), "{outcome:?}");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_green_gate_runs_the_mutants_and_a_second_one_runs_none_again() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("mutants")?;
        let base = temp.git(&["rev-parse", "HEAD"])?;
        std::fs::write(temp.0.join("repo/x"), "one\n")?;
        temp.git(&["add", "x"])?;
        temp.git(&["commit", "-q", "-m", "x"])?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let units = temp.0.join("units");
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), base)?;
        // The mutant survives the first run; a second run of the command would give no result.
        for (check, run, want) in [
            ("false", "true", vec![("check", Some(1))]),
            ("true", "true", vec![("check", Some(0)), ("mutants", Some(1))]),
            (
                "true",
                "no-such-command",
                vec![("check", Some(0)), ("mutants", Some(1))],
            ),
        ] {
            let mutants = Mutants {
                coverage: "echo x:1".to_owned(),
                candidates: "echo x:1:c".to_owned(),
                run: run.to_owned(),
                timeout: 30,
            };
            let thread = spawn_gate_telling(
                temp.0.join("repo"),
                units.clone(),
                "U-1".to_owned(),
                commit.clone(),
                vec![step("check", check, false, 30)],
                Limiter::default(),
                "demo".to_owned(),
                Arc::default(),
                None,
                Suites::default(),
                None,
                Some(mutants),
                MutantPick::default(),
                FromJournal::default(),
            );
            let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
            let got: Vec<_> = gate.steps.iter().map(|one| (one.name.as_str(), one.exit)).collect();
            assert_eq!(got, want);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_tool_at_the_mutants_reaches_the_missing_tools_of_the_run() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("missingmutants")?;
        let base = temp.git(&["rev-parse", "HEAD"])?;
        std::fs::write(temp.0.join("repo/x"), "one\n")?;
        temp.git(&["add", "x"])?;
        temp.git(&["commit", "-q", "-m", "x"])?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let units = temp.0.join("units");
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), base)?;
        for (coverage, want) in [
            (
                r#"echo 'missing-tool: coverage' > "$KAPEL_TOOL_REPORT"; exit 69"#,
                vec!["coverage"],
            ),
            ("exit 1", vec![]),
        ] {
            let mutants = Mutants {
                coverage: coverage.to_owned(),
                candidates: "echo x:1:c".to_owned(),
                run: "true".to_owned(),
                timeout: 30,
            };
            let thread = spawn_gate_telling(
                temp.0.join("repo"),
                units.clone(),
                "U-1".to_owned(),
                commit.clone(),
                vec![step("check", "true", false, 30)],
                Limiter::default(),
                "demo".to_owned(),
                Arc::default(),
                None,
                Suites::default(),
                None,
                Some(mutants),
                MutantPick::default(),
                FromJournal::default(),
            );
            let run = thread.join().map_err(|_| "the gate thread panicked")?;
            let got: Vec<_> = run.gate.steps.iter().map(|one| (one.name.as_str(), one.exit)).collect();
            assert_eq!(got, [("check", Some(0)), ("mutants", None)]);
            assert_eq!(run.missing_tools, want);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_mutants_step_with_no_result_journals_its_reason() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("noresult")?;
        let base = temp.git(&["rev-parse", "HEAD"])?;
        std::fs::write(temp.0.join("repo/x"), "one\n")?;
        temp.git(&["add", "x"])?;
        temp.git(&["commit", "-q", "-m", "x"])?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let units = temp.0.join("units");
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), base)?;
        let mutants = Mutants {
            coverage: "exit 69".to_owned(),
            candidates: "echo x:1:c".to_owned(),
            run: "true".to_owned(),
            timeout: 30,
        };
        let journal = crate::findingsjournal::FindingsJournal::default();
        let thread = spawn_gate_telling(
            temp.0.join("repo"),
            units,
            "U-1".to_owned(),
            commit,
            vec![step("check", "true", false, 30)],
            Limiter::default(),
            "demo".to_owned(),
            Arc::default(),
            None,
            Suites::default(),
            Some(journal.sender()),
            Some(mutants),
            MutantPick::default(),
            FromJournal::default(),
        );
        thread.join().map_err(|_| "the gate thread panicked")?;
        let mut core = kapel_core::core::Core::open(&temp.0.join("j.jsonl"))?;
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let found = events
            .filter(|event| event.kind == "gate_step_output")
            .filter_map(|event| event.data.clone())
            .find(|data| data["step"] == "mutants");
        let found = found.ok_or("no gate_step_output for mutants")?;
        assert_eq!(found["exit"], serde_json::Value::Null);
        let text = found["output"].as_str().unwrap_or_default();
        assert!(text.starts_with("no result: a mutant command did not run"), "{text}");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn with_sensitive_paths_an_untouched_unit_runs_no_mutants_and_a_touched_one_does()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("untouched")?;
        let base = temp.git(&["rev-parse", "HEAD"])?;
        std::fs::write(temp.0.join("repo/x"), "one\n")?;
        temp.git(&["add", "x"])?;
        temp.git(&["commit", "-q", "-m", "x"])?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let units = temp.0.join("units");
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), base)?;
        let (to, from) = std::sync::mpsc::channel();
        for (sensitive, want) in [("src/auth/", vec!["check"]), ("x", vec!["check", "mutants"])] {
            let mutants = Mutants {
                coverage: "echo x:1".to_owned(),
                candidates: "echo x:1:c".to_owned(),
                run: "true".to_owned(),
                timeout: 30,
            };
            let pick = MutantPick {
                value: "sensitive_paths".to_owned(),
                sensitive: vec![sensitive.to_owned()],
                declared: true,
            };
            let (repo, steps) = (temp.0.join("repo"), vec![step("check", "true", false, 30)]);
            let (unit, commit) = ("U-1".to_owned(), commit.clone());
            let args = (Limiter::default(), "demo".to_owned(), Arc::default());
            let thread = spawn_gate_telling(
                repo,
                units.clone(),
                unit,
                commit,
                steps,
                args.0,
                args.1,
                args.2,
                None,
                Suites::default(),
                Some(to.clone()),
                Some(mutants),
                pick,
                FromJournal::default(),
            );
            let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
            let names: Vec<_> = gate.steps.iter().map(|one| one.name.as_str()).collect();
            assert_eq!(names, want, "{sensitive}");
        }
        let notes: Vec<_> = from
            .try_iter()
            .filter_map(|told| match told {
                Told::Findings(found) => found.findings.into_iter().next().map(|one| one.text),
                _ => None,
            })
            .collect();
        assert_eq!(notes[0], "mutants: no sensitive path touched");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn surviving_mutant_lines_are_sent_to_the_journal_with_the_commit() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("survivors")?;
        let base = temp.git(&["rev-parse", "HEAD"])?;
        std::fs::write(temp.0.join("repo/x"), "one\n")?;
        temp.git(&["add", "x"])?;
        temp.git(&["commit", "-q", "-m", "x"])?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let units = temp.0.join("units");
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), base)?;
        let (to, from) = std::sync::mpsc::channel();
        for run in ["true", "false"] {
            let mutants = Mutants {
                coverage: "echo x:1".to_owned(),
                candidates: "echo x:1:c".to_owned(),
                run: run.to_owned(),
                timeout: 30,
            };
            let thread = spawn_gate_telling(
                temp.0.join("repo"),
                units.clone(),
                "U-1".to_owned(),
                commit.clone(),
                vec![step("check", "true", false, 30)],
                Limiter::default(),
                "demo".to_owned(),
                Arc::default(),
                None,
                Suites::default(),
                Some(to.clone()),
                Some(mutants),
                MutantPick::default(),
                FromJournal::default(),
            );
            let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
            if run == "true" {
                let got: Vec<_> = gate.steps.iter().map(|one| (one.name.as_str(), one.exit)).collect();
                assert_eq!(got, [("check", Some(0)), ("mutants", Some(1))]);
            }
        }
        // Only the first run has a survivor: the second finds the judgment kept and says it again.
        let told: Vec<CheckFindings> = from
            .try_iter()
            .filter_map(|told| match told {
                Told::Findings(found) => Some(found),
                _ => None,
            })
            .collect();
        assert!(!told.is_empty());
        let one = &told[0];
        assert_eq!(
            (one.unit.as_str(), one.commit.as_str(), one.check.as_str()),
            ("U-1", commit.as_str(), "mutants")
        );
        let at = Place::Line {
            file: "x".to_owned(),
            line: 1,
        };
        assert_eq!(
            one.findings.iter().map(|found| found.place.clone()).collect::<Vec<_>>(),
            [at]
        );
        assert_eq!(one.findings[0].text, "mutant survived: c");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_killed_mutant_is_green_and_sends_no_findings() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("killed")?;
        let base = temp.git(&["rev-parse", "HEAD"])?;
        std::fs::write(temp.0.join("repo/x"), "one\n")?;
        temp.git(&["add", "x"])?;
        temp.git(&["commit", "-q", "-m", "x"])?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let units = temp.0.join("units");
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), base)?;
        let (to, from) = std::sync::mpsc::channel();
        let mutants = Mutants {
            coverage: "echo x:1".to_owned(),
            candidates: "echo x:1:c".to_owned(),
            run: "false".to_owned(),
            timeout: 30,
        };
        let thread = spawn_gate_telling(
            temp.0.join("repo"),
            units,
            "U-1".to_owned(),
            commit,
            vec![step("check", "true", false, 30)],
            Limiter::default(),
            "demo".to_owned(),
            Arc::default(),
            None,
            Suites::default(),
            Some(to),
            Some(mutants),
            MutantPick::default(),
            FromJournal::default(),
        );
        let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
        let got: Vec<_> = gate.steps.iter().map(|one| (one.name.as_str(), one.exit)).collect();
        assert_eq!(got, [("check", Some(0)), ("mutants", Some(0))]);
        let sent = from
            .try_iter()
            .any(|told| matches!(told, Told::Findings(found) if found.check == "mutants"));
        assert!(!sent);
        Ok(())
    }

    #[test]
    fn a_stored_gate_is_reused_only_with_the_same_mutant_commands() {
        let declared = |run: &str| Mutants {
            coverage: "c".to_owned(),
            candidates: "d".to_owned(),
            run: run.to_owned(),
            timeout: 30,
        };
        let all = MutantPick::default();
        let key = |mutants: Option<&Mutants>| keyed(vec!["cargo test".to_owned()], mutants.map(|m| (m, &all)));
        let (none, one, other) = (key(None), key(Some(&declared("a"))), key(Some(&declared("b"))));
        assert_eq!(none, vec!["cargo test".to_owned()]);
        assert!(none != one && one != other && one == key(Some(&declared("a"))));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_unknown_commit_is_no_result() -> std::io::Result<()> {
        let temp = Temp::new("unknown")?;
        let outcome = temp.gate("no-such-commit").map(|gate| gate.outcome());
        assert!(matches!(outcome, Ok(RunOutcome::NoResult)), "{outcome:?}");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_suite_longer_than_the_limit_runs_in_parts_through_the_limiter() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("suite")?;
        let mut project = project(&[("test", true, 60)])?;
        project.gate[0].list = Some("cat tests".to_owned());
        project.gate[0].run = "ls {tests}".to_owned();
        let (units, log) = (temp.0.join("units"), temp.0.join("calls"));
        let script = format!("echo call >> '{}'; exec \"$@\"", log.display());
        let limiter = Limiter {
            prefix: ["sh", "-c", &script, "limiter"].map(str::to_owned).to_vec(),
            ..Limiter::default()
        };
        std::fs::create_dir_all(&units)?;
        for (tests, want) in [
            ("a.txt\ntests\n", RunOutcome::Green),
            ("a.txt\nmissing\n", RunOutcome::Red),
        ] {
            std::fs::write(temp.0.join("repo/tests"), tests)?;
            temp.git(&["add", "tests"])?;
            temp.git(&["commit", "-q", "-m", "tests"])?;
            // Two tests of a hundred seconds do not fit one part of the default limit.
            std::fs::write(units.join("suite.times"), "a.txt 100\ntests 100\nmissing 100\n")?;
            std::fs::write(&log, "")?;
            let thread = spawn_gate_telling(
                temp.0.join("repo"),
                units.clone(),
                "U-1".to_owned(),
                temp.git(&["rev-parse", "HEAD"])?,
                gate_steps(&project, "", 60),
                limiter.clone(),
                "demo".to_owned(),
                Arc::default(),
                None,
                Suites::of(&project, &[]),
                None,
                None,
                MutantPick::default(),
                FromJournal::default(),
            );
            let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
            assert_eq!(gate.outcome(), want);
            let names: Vec<&str> = gate.steps.iter().map(|step| step.name.as_str()).collect();
            assert_eq!(names, ["test part 1/2", "test part 2/2"]);
            // The list command and each of the two parts took the limiter by itself.
            assert_eq!(std::fs::read_to_string(&log)?.lines().count(), 3);
            let times = std::fs::read_to_string(units.join("suite.times"))?;
            assert!(times.contains("a.txt 1\n"), "{times}");
            // The times file, and the gate folder of a red gate.
            let kept = 1 + usize::from(want == RunOutcome::Red);
            assert_eq!(std::fs::read_dir(&units)?.count(), kept);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_limiter_at_a_mutant_command_is_a_busy_report() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("busymutants")?;
        let base = temp.git(&["rev-parse", "HEAD"])?;
        std::fs::write(temp.0.join("repo/x"), "one\n")?;
        temp.git(&["add", "x"])?;
        temp.git(&["commit", "-q", "-m", "x"])?;
        let units = temp.0.join("units");
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), base)?;
        // The limiter lets the check step through and is busy for every later command.
        let script = format!(
            "n=$(cat '{0}' 2>/dev/null | wc -l); echo call >> '{0}'; [ $n -ge 1 ] && exit 78; exec \"$@\"",
            temp.0.join("calls").display()
        );
        let limiter = Limiter {
            prefix: ["sh", "-c", &script, "limiter"].map(str::to_owned).to_vec(),
            busy_code: 78,
            ..Limiter::default()
        };
        let mutants = Mutants {
            coverage: "echo x:1".to_owned(),
            candidates: "echo x:1:c".to_owned(),
            run: "true".to_owned(),
            timeout: 30,
        };
        let thread = spawn_gate_telling(
            temp.0.join("repo"),
            units,
            "U-1".to_owned(),
            temp.git(&["rev-parse", "HEAD"])?,
            vec![step("check", "true", false, 30)],
            limiter,
            "demo".to_owned(),
            Arc::default(),
            None,
            Suites::default(),
            None,
            Some(mutants),
            MutantPick::default(),
            FromJournal::default(),
        );
        let run = thread.join().map_err(|_| "the gate thread panicked")?;
        assert!(run.limiter_busy);
        assert_eq!(run.gate.outcome(), RunOutcome::NoResult);
        let got: Vec<_> = run.gate.steps.iter().map(|one| (one.name.as_str(), one.exit)).collect();
        assert_eq!(got, [("check", Some(0)), ("mutants", None)]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_limiter_at_the_list_command_is_busy_and_a_failed_list_is_not() -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("busylist")?;
        let mut project = project(&[("test", true, 60)])?;
        project.gate[0].list = Some("false".to_owned());
        let (units, log) = (temp.0.join("units"), temp.0.join("calls"));
        for (answer, busy) in [("exit 78", true), ("exec \"$@\"", false)] {
            let script = format!("echo call >> '{}'; {answer}", log.display());
            let limiter = Limiter {
                prefix: ["sh", "-c", &script, "limiter"].map(str::to_owned).to_vec(),
                busy_code: 78,
                ..Limiter::default()
            };
            std::fs::write(&log, "")?;
            let thread = spawn_gate_telling(
                temp.0.join("repo"),
                units.clone(),
                "U-1".to_owned(),
                temp.git(&["rev-parse", "HEAD"])?,
                gate_steps(&project, "", 60),
                limiter,
                "demo".to_owned(),
                Arc::default(),
                None,
                Suites::of(&project, &[]),
                None,
                None,
                MutantPick::default(),
                FromJournal::default(),
            );
            let run = thread.join().map_err(|_| "the gate thread panicked")?;
            assert_eq!(run.limiter_busy, busy);
            assert_eq!(run.gate.outcome(), RunOutcome::NoResult);
            let names: Vec<&str> = run.gate.steps.iter().map(|step| step.name.as_str()).collect();
            assert_eq!(names, ["test"]);
            // Only the list command asked the limiter, and the gate folder is gone.
            assert_eq!(std::fs::read_to_string(&log)?.lines().count(), 1);
            assert_eq!(std::fs::read_dir(&units)?.count(), 0);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_steps_get_the_file_of_quarantined_tests_only_when_names_are_given() -> Result<(), Box<dyn std::error::Error>>
    {
        let temp = Temp::new("quarantined")?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let names = vec!["t1".to_owned(), "t2".to_owned()];
        for (given, check) in [
            (
                Some(names),
                r#"test "$(cat "$KAPEL_QUARANTINED")" = "$(printf 't1\nt2')""#,
            ),
            (None, r#"test -z "${KAPEL_QUARANTINED+set}""#),
        ] {
            let thread = spawn_gate_telling(
                temp.0.join("repo"),
                temp.0.join("units"),
                "U-1".to_owned(),
                commit.clone(),
                vec![step("check", check, false, 30)],
                Limiter::default(),
                "demo".to_owned(),
                Arc::default(),
                None,
                Suites::default(),
                None,
                None,
                MutantPick::default(),
                FromJournal {
                    quarantined: given,
                    known: None,
                    findings: None,
                    linter: None,
                },
            );
            let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
            assert_eq!(gate.outcome(), RunOutcome::Green, "{check}");
        }
        Ok(())
    }

    #[test]
    fn the_names_are_told_only_while_the_setting_is_on() -> Result<(), Box<dyn std::error::Error>> {
        use kapel_env::change::Actor;
        let owner = kapel_journal::Who {
            role: kapel_model::Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let dir = crate::testdir::TestDir::new("gatejob", "quarantine-setting")?;
        let mut core = kapel_core::core::Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let kind = kapel_project::card::ProjectKind::New;
        let registered = crate::wire_register::register_event(core.events_after(0), "demo", kind, owner.clone())?;
        core.record(registered.ok_or("registered twice")?.1)?;
        kapel_wire::projectlife::switch_project_system(&mut core, "demo", owner, "default")
            .map_err(|e| format!("{e:?}"))?;
        let known = ["P-1".to_owned()];
        kapel_wire::quarantinelog::record_quarantine(&mut core, "demo", "t1", "P-1", &known, true)?;
        assert_eq!(
            quarantined(core.events_after(0), "demo").quarantined,
            Some(vec!["t1".to_owned()])
        );
        assert!(MutantPick::read(core.events_after(0), "demo", &[]).declared);
        assert!(!MutantPick::read(&[], "demo", &[]).declared);
        let all = effective_settings(core.events_after(0), "demo")?;
        let settings: Vec<_> = all.into_iter().map(|one| one.setting).collect();
        let off = Value::Text("off".to_owned());
        kapel_wire::declaredlog::override_setting(
            &mut core,
            "demo",
            &settings,
            "flaky_quarantine",
            off,
            &Actor::Center,
            "test",
        )?;
        assert_eq!(quarantined(core.events_after(0), "demo").quarantined, None);
        // A new project has no known red: its gate judges by the exit codes alone (R-112).
        assert!(quarantined(core.events_after(0), "demo").known.is_none());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_red_step_that_names_no_failing_test_stays_red_and_one_without_an_exit_has_no_result()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("unjudged")?;
        let folder = temp.0.join("repo");
        let known = KnownRed::from_names(&["a".to_owned()]);
        for (exit, output) in [(Some(101), "error: no test ran\n"), (None, "test-outcome: a | fail\n")] {
            std::fs::write(folder.join(".git/kapel-step-output-0"), output)?;
            let steps = [step("test", "true", false, 30)];
            let mut run = unrun(&steps, false);
            run.gate.steps[0].exit = exit;
            let at = (folder.as_path(), &steps[..], &Limiter::default(), &Sandbox::default());
            let by = KnownJudge {
                known: Some(known.clone()),
                ..KnownJudge::default()
            };
            judge_known(&mut run, &by, at, (None, None), None);
            assert_eq!(run.gate.steps[0].exit, exit);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_quarantined_or_known_failures_are_green_and_another_is_red_and_named()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("knownred")?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        let five = ["a", "b", "c", "d", "e"].map(str::to_owned);
        let one = Some(vec!["q".to_owned()]);
        let known = Some(KnownRed::from_names(&five));
        let green = [Some(0), Some(0)];
        let red = [Some(1), None];
        let only = "step test: only quarantined or known failures:";
        let (listed, out) = ("known red", "quarantine");
        for (code, (quarantined, known, failing, exits, check, note)) in [
            (
                None,
                known.clone(),
                "a b c d e",
                green,
                listed,
                format!("{only} a, b, c, d, e"),
            ),
            (
                None,
                known.clone(),
                "a b c d e f",
                red,
                listed,
                "step test: new failures: f".to_owned(),
            ),
            (one.clone(), None, "q", green, out, format!("{only} q")),
            (
                one.clone(),
                None,
                "q f",
                red,
                out,
                "step test: new failures: f".to_owned(),
            ),
            (one, known, "q a", green, out, format!("{only} q, a")),
        ]
        .into_iter()
        .flat_map(|case| [(1, case.clone()), (0, case)])
        {
            // A step that exits 0 and names a new failing test is told as such (R-112).
            let note = match code {
                0 => note.replace("new failures", "exit 0, red: new failing test"),
                _ => note,
            };
            let script = format!("for n in {failing}; do echo \"test-outcome: $n | fail\"; done; exit {code}");
            let (to, from) = std::sync::mpsc::channel();
            let thread = spawn_gate_telling(
                temp.0.join("repo"),
                temp.0.join("units"),
                "U-1".to_owned(),
                commit.clone(),
                vec![step("test", &script, false, 30), step("after", "true", false, 30)],
                Limiter::default(),
                "demo".to_owned(),
                Arc::default(),
                None,
                Suites::default(),
                Some(to),
                None,
                MutantPick::default(),
                FromJournal {
                    quarantined,
                    known,
                    findings: None,
                    linter: None,
                },
            );
            let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
            let got: Vec<_> = gate.steps.iter().map(|one| one.exit).collect();
            assert_eq!(got, exits, "{failing}, exit {code}");
            let journal = crate::findingsjournal::FindingsJournal::default();
            let mut notes = Vec::new();
            for told in from.try_iter() {
                match told {
                    Told::Findings(found) => {
                        let first = found.findings.into_iter().next();
                        notes.extend(first.map(|one| (found.check, one.text)));
                    }
                    other => journal.sender().send(other).map_err(|_| "no journal")?,
                }
            }
            assert_eq!(notes, [(check.to_owned(), note.clone())]);
            // A red step of a unit is a case of the center: the owner hears none.
            let mut core = kapel_core::core::Core::open(&temp.0.join(format!("{code}-{failing}.jsonl")))?;
            journal.record(&mut core, "demo");
            let waiting = kapel_wire::inbox::waiting_from_events(core.events_after(0));
            let told: Vec<_> = waiting.iter().filter_map(|one| one.id.split('/').nth(3)).collect();
            assert!(told.is_empty(), "{failing}, exit {code}: {told:?}");
            // The journal tells the real exit 0 of such a step, with the text naming the test.
            let ended = core
                .events_after(0)
                .iter()
                .map(|one| one.event())
                .find(|one| one.kind == "gate_step_output");
            if code == 0 && exits == red {
                let data = ended.and_then(|one| one.data.as_ref()).ok_or("no gate_step_output")?;
                assert_eq!(data["exit"], 0, "{failing}");
                let text = data["output"].as_str().unwrap_or_default();
                assert!(text.contains(&note), "{text}");
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_declared_setting_without_a_mutants_table_is_noted_and_an_undeclared_one_is_not()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = Temp::new("notable")?;
        let commit = temp.git(&["rev-parse", "HEAD"])?;
        for (declared, want) in [(true, vec![NO_TABLE.to_owned()]), (false, Vec::new())] {
            let (to, from) = std::sync::mpsc::channel();
            let pick = MutantPick {
                declared,
                ..MutantPick::default()
            };
            let thread = spawn_gate_telling(
                temp.0.join("repo"),
                temp.0.join("units"),
                "U-1".to_owned(),
                commit.clone(),
                vec![step("check", "true", false, 30)],
                Limiter::default(),
                "demo".to_owned(),
                Arc::default(),
                None,
                Suites::default(),
                Some(to),
                None,
                pick,
                FromJournal::default(),
            );
            let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
            assert_eq!(gate.outcome(), RunOutcome::Green);
            let notes: Vec<_> = from
                .try_iter()
                .filter_map(|told| match told {
                    Told::Findings(found) if found.check == "mutants" => {
                        found.findings.into_iter().next().map(|one| one.text)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(notes, want, "{declared}");
        }
        Ok(())
    }
}
