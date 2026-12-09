//! The separate review of weakened tests between the ordinary verdict and the Gated signal (R-054).

use kapel_core::core::Core;
use kapel_gate::mark::Fingerprint;
use kapel_journal::Recorded;
use kapel_wire::buildloop::Signal;
use kapel_wire::codegate::{find_weakenings, record_weakening_review, weakening_check_on, weakening_reviewed};
use kapel_wire::gatepath::{judging_signs, unit_judged_change};
use kapel_wire::reviewfacts::unit_verdict;
use std::path::Path;

use crate::reviews::ReviewCtx;

/// One text line per weakened test of the unit's change; empty when none, an error when the diff cannot be read.
pub fn weakening_lines(
    events: &[Recorded],
    (project, unit): (&str, &str),
    repo: &Path,
    (base, commit): (&str, &str),
) -> Result<Vec<String>, String> {
    let (languages, change) = unit_judged_change(events, project, unit, repo, (base, commit))
        .map_err(|error| format!("the weakened-tests check has no result: {error}"))?;
    Ok(find_weakenings(&change, &[], &judging_signs(languages))
        .tests
        .iter()
        .map(|weakening| format!("{weakening:?}"))
        .collect())
}

/// True when the journal holds an accepted weakening review of this unit and tip.
pub fn already_reviewed(events: &[Recorded], project: &str, unit: &str, commit: &str, env_version: &str) -> bool {
    weakening_reviewed(events, project, unit, &Fingerprint::of(commit, env_version))
}

/// The session number of the second reviewer of this unit and commit, from its start event.
pub fn second_reviewer(events: &[Recorded], project: &str, unit: &str, commit: &str) -> Option<String> {
    let mut started = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "weakening_review_started" && e.project == project && e.unit.as_deref() == Some(unit));
    let data = started.rfind(|e| e.commit.as_deref() == Some(commit))?.data.as_ref();
    Some(data?.get("session")?.as_str()?.to_owned())
}

/// Turns the second reviewer's answer into a gate verdict and records it; true when it accepted the tip.
pub fn record_answer(
    core: &mut Core,
    project: &str,
    (unit, commit, env_version): (&str, &str, &str),
    session: &str,
    (passed, reasons): (bool, &str),
) -> Result<bool, String> {
    let verdict = unit_verdict(
        core.events_after(0),
        project,
        unit,
        commit,
        env_version,
        session,
        passed,
        reasons,
    )
    .map_err(|error| error.to_string())?;
    let tip = Fingerprint::of(commit, env_version);
    record_weakening_review(core, project, unit, &verdict, &tip).map_err(|error| error.to_string())
}

/// What a commit accepted by the ordinary review does next.
pub(crate) enum Next {
    Gated,
    Wait,
    Ask(Box<Signal>),
}

/// Asks for the second review once when tests are weakened; records its answer when it is there.
/// With weakening_check off nothing is judged; the gate path that follows Gated journals that it was off.
pub(crate) fn next(
    core: &mut Core,
    ctx: &ReviewCtx,
    (unit, commit, base): (&str, &str, &str),
    asked: bool,
    answer: Option<&(bool, String)>,
) -> Result<Next, String> {
    if !weakening_check_on(core.events_after(0), ctx.project).map_err(|error| error.to_string())? {
        return Ok(Next::Gated);
    }
    if already_reviewed(core.events_after(0), ctx.project, unit, commit, ctx.env_version) {
        return Ok(Next::Gated);
    }
    if let Some((passed, reasons)) = answer
        && let Some(session) = second_reviewer(core.events_after(0), ctx.project, unit, commit)
    {
        let key = (unit, commit, ctx.env_version);
        record_answer(core, ctx.project, key, &session, (*passed, reasons))?;
        return Ok(Next::Gated);
    }
    if asked {
        return Ok(Next::Wait);
    }
    let findings = weakening_lines(core.events_after(0), (ctx.project, unit), ctx.repo, (base, commit))?;
    if findings.is_empty() {
        return Ok(Next::Gated);
    }
    let (unit, commit) = (unit.to_owned(), commit.to_owned());
    Ok(Next::Ask(Box::new(Signal::WeakeningReview { unit, commit, findings })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reviews::Reviews;
    use serde_json::{Value, json};
    use std::error::Error;
    use std::process::Command;

    type R = Result<(), Box<dyn Error>>;

    fn git(dir: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t"])
            .args(args)
            .output()?;
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }

    /// A repository whose unit commit deletes the only test; gives the folder, the base and the commit.
    fn repo(label: &str) -> Result<(std::path::PathBuf, String, String), Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-weaklogic-{}-{label}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        git(&dir, &["init", "-q"])?;
        std::fs::write(dir.join("a.rs"), "#[test]\nfn a() {\n    assert!(x);\n}\n")?;
        git(&dir, &["add", "-A"])?;
        git(&dir, &["commit", "-qm", "base"])?;
        let base = git(&dir, &["rev-parse", "HEAD"])?;
        std::fs::write(dir.join("a.rs"), "fn b() {}\n")?;
        git(&dir, &["commit", "-qam", "unit"])?;
        Ok((dir.clone(), base, git(&dir, &["rev-parse", "HEAD"])?))
    }

    fn write(core: &mut Core, kind: &str, commit: Option<&str>, data: Value) -> R {
        let event = json!({"seq": 0, "kind": kind, "project": "p", "unit": "U-1", "commit": commit, "who": {"role": "reviewer"}, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn weakened_tests_wait_for_the_second_reviewer_and_ask_once() -> R {
        let (dir, base, commit) = repo("asks")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"unit": "U-1", "commit": commit, "session": "1"});
        write(&mut core, "result_handed_in", None, data)?;
        let created = json!({"number": "2", "role": "reviewer"});
        write(&mut core, "session_created", None, created)?;
        let ctx = ReviewCtx {
            repo: &dir,
            project: "p",
            env_version: "e",
            system: kapel_device::card::Os::Linux,
        };
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", &commit, &base);
        reviews.answer(&mut core, &ctx, "U-1", "2", Some("VERDICT: pass\nfine"));
        let gate = || kapel_runs::local::GateRun {
            gate: kapel_gate::steps::Gate { steps: Vec::new() },
            prepare_output: None,
            crashed: Vec::new(),
            limiter_busy: false,
            unstarted: Vec::new(),
            missing_tools: Vec::new(),
        };
        let mut spawn = |_: &[Recorded], _: &str, _: &str, _| std::thread::spawn(gate);
        let mut first = Vec::new();
        while first.is_empty() {
            first = reviews.advance(&mut core, &ctx, &mut spawn);
            std::thread::yield_now();
        }
        assert!(matches!(first.as_slice(), [Signal::WeakeningReview { findings, .. }] if findings.len() == 1));
        assert!(reviews.waits_for_review("U-1"));
        assert_eq!(reviews.advance(&mut core, &ctx, &mut spawn), []);
        let created = json!({"number": "3", "role": "reviewer"});
        write(&mut core, "session_created", None, created)?;
        let started = json!({"session": "3", "commit": commit});
        write(&mut core, "weakening_review_started", Some(&commit), started)?;
        assert_eq!(reviews.answer(&mut core, &ctx, "U-1", "2", None), None);
        reviews.answer(&mut core, &ctx, "U-1", "3", Some("VERDICT: pass\nfine"));
        let last = reviews.advance(&mut core, &ctx, &mut spawn);
        assert!(matches!(last.as_slice(), [Signal::Gated { verdict, .. }] if verdict.accepted()));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_second_reviewer_lost_in_a_restart_is_asked_for_again() -> R {
        let (dir, base, commit) = repo("lost")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let started = json!({"session": "3", "commit": commit});
        write(&mut core, "weakening_review_started", Some(&commit), started)?;
        let ctx = ReviewCtx {
            repo: &dir,
            project: "p",
            env_version: "e",
            system: kapel_device::card::Os::Linux,
        };
        let key = ("U-1", commit.as_str(), base.as_str());
        let first = next(&mut core, &ctx, key, false, None)?;
        assert!(matches!(first, Next::Ask(signal) if matches!(*signal, Signal::WeakeningReview { .. })));
        assert!(matches!(next(&mut core, &ctx, key, true, None)?, Next::Wait));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_deleted_test_gives_one_line_and_a_bad_base_gives_an_error_not_gated() -> R {
        let (dir, base, commit) = repo("lines")?;
        let unit = ("p", "U-1");
        assert_eq!(weakening_lines(&[], unit, &dir, (&base, &commit))?.len(), 1);
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let ctx = ReviewCtx {
            repo: &dir,
            project: "p",
            env_version: "e",
            system: kapel_device::card::Os::Linux,
        };
        let bad = next(&mut core, &ctx, ("U-1", &commit, "nope"), false, None);
        assert!(matches!(bad, Err(reason) if reason.starts_with("the weakened-tests check has no result: ")));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn the_second_reviewer_is_read_from_its_start_event() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-weaklogic-{}-start", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(second_reviewer(core.events_after(0), "p", "U-1", "c1"), None);
        write(
            &mut core,
            "weakening_review_started",
            Some("c1"),
            json!({"session": "3"}),
        )?;
        assert_eq!(
            second_reviewer(core.events_after(0), "p", "U-1", "c1").as_deref(),
            Some("3")
        );
        assert_eq!(second_reviewer(core.events_after(0), "p", "U-1", "c2"), None);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn an_answer_is_recorded_once_and_then_the_tip_counts_as_reviewed() -> R {
        let (dir, _, commit) = repo("answer")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"unit": "U-1", "commit": commit, "session": "1"});
        write(&mut core, "result_handed_in", None, data)?;
        write(
            &mut core,
            "session_created",
            None,
            json!({"number": "3", "role": "reviewer"}),
        )?;
        assert!(!already_reviewed(core.events_after(0), "p", "U-1", &commit, "e"));
        let key = ("U-1", commit.as_str(), "e");
        assert!(record_answer(&mut core, "p", key, "3", (true, "fine"))?);
        assert!(already_reviewed(core.events_after(0), "p", "U-1", &commit, "e"));
        assert!(record_answer(&mut core, "p", key, "9", (true, "fine")).is_err());
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_deleted_python_test_asks_for_the_review_under_python_signs() -> R {
        use kapel_env::change::Actor;
        use kapel_env::class::{Class, Element, ElementKind, Topic};
        use kapel_env::declared::Value as Declared;
        use kapel_env::package::{Package, Version};
        use kapel_gate::review::{ReviewerFacts, Verdict};
        use kapel_journal::Who;
        use kapel_project::card::{ProjectKind, register};
        use kapel_system::record::Author;
        use kapel_system::system::System;
        use kapel_wire::declaredlog::override_setting;
        use kapel_wire::declaredvalue::effective_settings;
        use kapel_wire::gatepath::{GateInput, settle_unit_gate};
        use kapel_wire::systemword::{Asked, create_system};
        let (dir, ..) = repo("python")?;
        std::fs::write(dir.join("t.py"), "def test_a():\n    assert 1\n")?;
        git(&dir, &["add", "t.py"])?;
        git(&dir, &["commit", "-qm", "python test"])?;
        let base = git(&dir, &["rev-parse", "HEAD"])?;
        git(&dir, &["rm", "-q", "t.py"])?;
        git(&dir, &["commit", "-qm", "unit"])?;
        let commit = git(&dir, &["rev-parse", "HEAD"])?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(kapel_model::Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let signs = Element {
            id: "py".into(),
            kind: ElementKind::Signs,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "language = 'python'\nextensions = ['py']\ntest_start = ['def test_']\n\
                skip = ['@pytest.mark.skip']\nchecks = ['assert ']\n"
                .into(),
        };
        let check = Element {
            id: "weakening_check".into(),
            kind: ElementKind::Setting,
            text: "name = 'weakening_check'\ngroup = 'tests'\ndomain = { values = ['off', 'on'] }\n\
                default = 'on'\nreason = 'tests stay strong'"
                .into(),
            ..signs.clone()
        };
        let package = Package {
            version: Version(1),
            elements: vec![signs, check],
            docs: vec![],
        };
        let system = System {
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
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let owner = who(kapel_model::Role::Owner);
        core.record(kapel_project::registry::registration_event(&card, owner.clone())?)?;
        kapel_wire::projectlife::switch_project_system(&mut core, "p", owner, "py")?;
        let given = kapel_project::systemuse::given_out_event("p", "U-1", core.events_after(0));
        core.record(given.ok_or("no system")?)?;
        let ctx = ReviewCtx {
            repo: &dir,
            project: "p",
            env_version: "e",
            system: kapel_device::card::Os::Linux,
        };
        let asked = next(&mut core, &ctx, ("U-1", &commit, &base), false, None)?;
        assert!(matches!(asked, Next::Ask(_)));

        // Switched off: no diff is read (the base does not exist), nobody is asked, the gate path says why once.
        let all = effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
        let off = Declared::Text("off".into());
        override_setting(
            &mut core,
            "p",
            &settings,
            "weakening_check",
            off,
            &Actor::Center,
            "test",
        )?;
        let unread = next(&mut core, &ctx, ("U-1", &commit, "nope"), false, None)?;
        assert!(matches!(unread, Next::Gated));
        let mut required = kapel_metrics::settings::Settings::default();
        let linux = kapel_gate::required::system_name(ctx.system).to_string();
        required.change_list("required_systems", &[linux], "owner", "start", 1)?;
        let input = GateInput {
            project: "p",
            unit: "U-1",
            repo: &dir,
            base: &base,
            commit: &commit,
            env_version: "e",
            parents: &[],
            own: false,
        };
        let tip = Fingerprint::of(&commit, "e");
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "x".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let verdict = Verdict::record(&facts, tip, true, "fine").map_err(|e| format!("{e:?}"))?;
        // The unit is not at the gate here, so the move is refused after the checks are journaled.
        let store = Default::default();
        drop(settle_unit_gate(
            &mut core,
            &input,
            &store,
            &required,
            &Default::default(),
            &verdict,
        ));
        let why = json!(["switched off by setting weakening_check"]);
        let events = core.events_after(0).iter().map(Recorded::event);
        let said = events.filter(|e| e.data.as_ref().is_some_and(|d| d["findings"] == why));
        assert_eq!(said.filter(|e| e.commit.as_deref() == Some(&commit)).count(), 2);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
