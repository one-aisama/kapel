//! Tells the owner once about each failure of a gate step of a unit, or the Skeleton step, red or no result (R-017, R-058).

use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use kapel_core::core::Core;
use kapel_gate::steps::outcome_of;
use kapel_gate::testoutcome::parse_outcomes;
use kapel_model::RunOutcome;
use kapel_runs::local::LIMITER_BUSY;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_word::{InboxItem, InboxKind};

use crate::failuresummary;
use crate::findingsjournal::NOT_STARTED;

const LINES: usize = 8;
const CHARS: usize = 600;
const BUSY_TEXT: &str = "no device of the project had a place for the run";

/// Raises the notification of this failure of `step` of `subject`, unless the journal ever held it,
/// answered or withdrawn since or not. `tail` must already be free of secrets. A busy run limiter is
/// told only after the setting `gate_busy_notice_minutes`, once for each wait. A red step of a unit raises nothing.
pub(crate) fn tell(core: &mut Core, project: &str, subject: &str, step: &str, exit: Option<i32>, tail: &str) {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let now = u64::try_from(since.as_millis()).unwrap_or(u64::MAX);
    tell_at(core, (project, subject, step), exit, tail, now);
}

/// [`tell`] at the time `now_ms`.
fn tell_at(core: &mut Core, (project, subject, step): (&str, &str, &str), exit: Option<i32>, tail: &str, now_ms: u64) {
    let red_at_0 = exit == Some(0) && crate::judgechecks::red_under_exit_0(tail);
    let ended = match outcome_of(exit) {
        // A red step of a unit is a case of the center; only the Skeleton step is the owner's.
        RunOutcome::Red if subject != "skeleton" => return,
        RunOutcome::Red => "Gate red",
        RunOutcome::Green if !red_at_0 => return,
        _ if red_at_0 && subject != "skeleton" => return,
        _ if red_at_0 => "Gate red",
        _ => "Gate has no result",
    };
    let mark = if exit.is_none() && is_busy(tail) {
        let Some(since) = busy_since(core, project, subject, step) else {
            return;
        };
        let minutes = crate::busyseen::setting(core.events_after(0), project, "gate_busy_notice_minutes");
        if now_ms.saturating_sub(since) < minutes.saturating_mul(60_000) {
            return;
        }
        format!("busy-{since}")
    } else {
        format!("{:016x}", fingerprint(ended, tail))
    };
    let id = format!("gate/{project}/{subject}/{step}/{mark}");
    let title = match exit.is_none() && is_busy(tail) {
        true => format!("{ended}: {subject}, step {step}\n{BUSY_TEXT}"),
        false => {
            let what = failuresummary::notice(tail).unwrap_or_else(|| last(tail));
            format!("{ended}: {subject}, step {step}\n{what}")
        }
    };
    if last_of(core, &id).is_none() {
        // Every answer is an owner word, and any owner word makes the keeper try the Skeleton step again.
        let option = match subject {
            "skeleton" => "Run the step again",
            _ => "Close this notice",
        };
        add(core, project, (&id, &title, subject), &[option]);
    }
}

/// Raises the owner item `id` about `subject`, unless the journal ever held it; a failure is only printed.
pub(crate) fn raise(core: &mut Core, project: &str, id: &str, title: &str, subject: &str) {
    if last_of(core, id).is_none() {
        add(core, project, (id, title, subject), &[]);
    }
}

/// [`raise`], but an item the journal holds as withdrawn is raised again.
pub(crate) fn raise_again(core: &mut Core, project: &str, id: &str, title: &str, subject: &str) {
    if last_of(core, id).is_none_or(|kind| kind == "inbox_item_withdrawn") {
        add(core, project, (id, title, subject), &[]);
    }
}

/// [`raise_again`] with `options` the owner picks from, the item id being its subject.
pub(crate) fn raise_choice(core: &mut Core, project: &str, id: &str, title: &str, options: &[String]) {
    if last_of(core, id).is_none_or(|kind| kind == "inbox_item_withdrawn") {
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        add(core, project, (id, title, id), &options);
    }
}

/// The kind of the last event that added, answered or withdrew the item `id`.
fn last_of<'a>(core: &'a Core, id: &str) -> Option<&'a str> {
    let events = core.events_after(0).iter().rev().map(|recorded| recorded.event());
    let mut kinds = events.filter_map(|event| {
        let key = match event.kind.as_str() {
            "inbox_item_added" => "id",
            "inbox_item_answered" | "inbox_item_withdrawn" => "item_id",
            _ => return None,
        };
        let data = event.data.as_ref()?;
        (data[key] == id).then_some(event.kind.as_str())
    });
    kinds.next()
}

/// Withdraws the waiting gate items of the units of `project` that, after the item was added, got a
/// green gate result or became merged, done or dropped, and the Skeleton items once the Skeleton step is done.
/// A busy item goes when its step ended with something else than a busy limiter, the gate has a
/// result, or its busy wait is over.
pub(crate) fn withdraw_cleared(core: &mut Core, project: &str) {
    crate::depage::withdraw_passed(core, project);
    let head = format!("gate/{project}/");
    let mut items = waiting_from_events(core.events_after(0));
    items.retain(|w| w.project == project && w.id.starts_with(&head));
    for item in items {
        let unit = item.id[head.len()..].split('/').next().unwrap_or_default();
        let busy = busy_wait_of(&item.id);
        let events: Vec<_> = core.events_after(0).iter().map(|recorded| recorded.event()).collect();
        let added = events
            .iter()
            .rposition(|e| e.kind == "inbox_item_added" && e.data.as_ref().is_some_and(|d| d["id"] == item.id));
        let later = events.iter().skip(added.map_or(usize::MAX, |at| at + 1));
        let cleared = later
            .filter(|e| e.project == project && (e.unit.as_deref() == Some(unit) || unit == "skeleton"))
            .find_map(|e| {
                let data = e.data.as_ref()?;
                if unit == "skeleton" {
                    return (e.kind == "project_step_done" && data["step"] == "skeleton")
                        .then_some("the Skeleton step is done");
                }
                let ended =
                    busy.is_some_and(|(step, _)| data["step"] == step) && !data["output"].as_str().is_some_and(is_busy);
                match (e.kind.as_str(), data["outcome"].as_str(), data["status"].as_str()) {
                    ("gate_step_output", ..) if ended => Some("the step ended without a busy limiter"),
                    ("gate_result", _, _) if busy.is_some() => Some("the gate of the unit has a result"),
                    ("gate_result", Some("green"), _) => Some("the gate of the unit passed"),
                    ("status", _, Some("done" | "merged")) => Some("the unit is merged"),
                    ("status", _, Some("dropped")) => Some("the unit is dropped"),
                    _ => None,
                }
            });
        let over = || busy.is_some_and(|(step, since)| busy_since(core, project, unit, step) != Some(since));
        let Some(reason) = cleared.or_else(|| over().then_some("the busy wait is over")) else {
            continue;
        };
        if let Err(error) = record_withdrawal(core, project, &item.id, reason) {
            eprintln!("kapel: a gate notification of {unit} is not withdrawn: {error}");
        }
    }
}

/// The step and the start of the busy wait of an item `gate/<project>/<unit>/<step>/busy-<since>`.
fn busy_wait_of(id: &str) -> Option<(&str, u64)> {
    let mut parts = id.rsplit('/');
    let since = parts.next()?.strip_prefix("busy-")?.parse().ok()?;
    Some((parts.next()?, since))
}

fn add(core: &mut Core, project: &str, (id, title, subject): (&str, &str, &str), options: &[&str]) {
    let item = InboxItem::new(id, project, InboxKind::CenterQuestion, title, subject);
    if let Err(error) = item
        .map(|mut item| {
            item.options = options.iter().map(|option| (*option).to_owned()).collect();
            item.recommended = (!options.is_empty()).then_some(0);
            item
        })
        .map_err(|error| format!("{error:?}"))
        .and_then(|item| record_item(core, &item).map_err(|error| error.to_string()))
    {
        eprintln!("kapel: cannot tell the owner about {subject}: {error}");
    }
}

fn is_busy(output: &str) -> bool {
    let text = output.strip_prefix(NOT_STARTED);
    text.is_some_and(|text| text.starts_with(LIMITER_BUSY))
}

/// The journal time of the first busy end of `step` of `unit` since a run that was not busy or a core start: a unit
/// gate run, a gate result or a run end, or a test list that ran `step` itself. The unit `skeleton` stands for the Skeleton step of
/// the project, whose events name no unit; its own real end or pass ends the wait.
pub(crate) fn busy_since(core: &Core, project: &str, unit: &str, step: &str) -> Option<u64> {
    let mut since = None;
    for recorded in core.events_after(0) {
        let event = recorded.event();
        // A wait that the core did not see is not told as long as it was.
        if event.kind == "core_started" {
            since = None;
        }
        let data = event.data.as_ref().unwrap_or(&serde_json::Value::Null);
        let skeleton = unit == "skeleton";
        let named = (!skeleton).then_some(unit);
        if event.project != project || event.unit.as_deref() != named {
            continue;
        }
        let busy = data["step"] == step && data["output"].as_str().is_some_and(is_busy);
        if event.kind == "gate_step_output" && busy {
            since.get_or_insert(recorded.at_ms());
        }
        let ended = event.kind == "gate_step_output" && data["step"] == step && !busy;
        let passed = event.kind == "project_step_done" && data["step"] == "skeleton";
        if skeleton && (ended || passed) {
            since = None;
        }
        if matches!(event.kind.as_str(), "unit_gate_ran" | "gate_result" | "run_finished") {
            since = None;
        }
        let mut tests = data["tests"].as_array().into_iter().flatten();
        let same = tests.any(|test| test["name"] == step && !test["exit"].is_null());
        if event.kind == "gate_tests_finished" && same {
            since = None;
        }
    }
    since
}

/// What makes two failures the same one: the names of the failing tests, or else how the step ended
/// and its last lines, before the character cut, without the words that hold a digit.
pub(crate) fn fingerprint(ended: &str, output: &str) -> u64 {
    let mut names: BTreeSet<String> = parse_outcomes(output)
        .into_iter()
        .filter_map(|(name, pass)| (!pass).then_some(name))
        .collect();
    let mut listed = false;
    for line in output.lines() {
        let cargo = line.strip_prefix("test ");
        if let Some(name) = cargo.and_then(|rest| rest.strip_suffix(" ... FAILED")) {
            names.insert(name.to_owned());
        }
        listed = line == "failures:" || (listed && line.starts_with("    "));
        if listed && line.starts_with("    ") {
            names.insert(line.trim().to_owned());
        }
    }
    let text = if names.is_empty() {
        let lines = last_lines(output);
        let words = lines.split_whitespace();
        let kept = words.filter(|word| !word.contains(|c: char| c.is_ascii_digit()));
        format!("{ended}\n{}", kept.collect::<Vec<_>>().join(" "))
    } else {
        names.into_iter().collect::<Vec<_>>().join("\n")
    };
    stable_hash(&text)
}

/// FNV-1a of `text`, so no Rust version changes it.
pub(crate) fn stable_hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The last [`LINES`] lines of `output`, of any length.
fn last_lines(output: &str) -> String {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    lines[lines.len().saturating_sub(LINES)..].join("\n")
}

/// The last lines of `output`, within both limits.
fn last(output: &str) -> String {
    let kept = last_lines(output);
    let skip = kept.chars().count().saturating_sub(CHARS);
    kept.chars().skip(skip).collect()
}

#[cfg(test)]
mod tests {
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_runs::local::Unstarted;
    #[cfg(target_os = "linux")]
    use kapel_runs::local::{Limiter, Step, run_gate_report};
    #[cfg(target_os = "linux")]
    use kapel_runs::sandbox::{BuildDir, Sandbox};
    use kapel_wire::inbox::{record_withdrawal, waiting_from_events};

    #[cfg(target_os = "linux")]
    use crate::findingsjournal::keeping_output;
    use crate::findingsjournal::{FindingsJournal, tell_ends, tell_no_result};
    use crate::testdir::TestDir;

    use super::*;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const BUSY_WAIT_MS: u64 = 30 * 60 * 1000;

    fn gate(exit: Option<i32>) -> Gate {
        let name = "test".to_owned();
        Gate {
            steps: vec![StepResult { name, exit }],
        }
    }

    #[test]
    fn a_red_unit_step_raises_nothing_but_the_owner_cases_do() -> R {
        let dir = TestDir::new("kapel-gatenotice", "owner-only")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let waiting = |core: &Core| waiting_from_events(core.events_after(0)).len();
        tell(&mut core, "demo", "U-1", "test", Some(1), "boom");
        assert_eq!(waiting(&core), 0);
        tell(&mut core, "demo", "skeleton", "Skeleton", Some(1), "boom");
        assert_eq!(waiting(&core), 1);
        tell(
            &mut core,
            "demo",
            "U-1",
            "test",
            None,
            &format!("{NOT_STARTED}tool missing"),
        );
        assert_eq!(waiting(&core), 2);
        Ok(())
    }

    #[test]
    fn a_raised_gate_item_has_one_option_that_is_listed_and_answered() -> R {
        use kapel_link::Reply;
        use kapel_pages::{answer::answer, live::Live, notices::notifications};
        struct NoLive;
        impl Live for NoLive {}
        let dir = TestDir::new("kapel-gatenotice", "options")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        tell(&mut core, "demo", "skeleton", "Skeleton", Some(1), "boom");
        tell(
            &mut core,
            "demo",
            "U-1",
            "test",
            None,
            &format!("{NOT_STARTED}tool missing"),
        );
        let added = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .filter(|e| e.kind == "inbox_item_added");
        let data: Vec<_> = added.filter_map(|e| e.data.clone()).collect();
        assert_eq!(data.len(), 2);
        assert!(
            data.iter()
                .all(|d| d["options"].as_array().is_some_and(|o| o.len() == 1) && d["recommended"] == 0)
        );
        let listed: Vec<_> = notifications(core.events_after(0), 1)
            .into_iter()
            .map(|item| item.options)
            .collect();
        assert_eq!(listed, [["Close this notice"], ["Run the step again"]]);
        let words = |core: &Core| crate::stepmail::owner_words("demo", core.events_after(0));
        let id = waiting_from_events(core.events_after(0)).remove(0).id;
        let before = words(&core);
        let reply = Reply::Choice {
            index: 0,
            text: "Run the step again".to_owned(),
        };
        answer(&mut core, &mut NoLive, &format!("inbox/{id}"), &reply, 1).map_err(|e| format!("{e:?}"))?;
        assert!(
            core.events_after(0)
                .iter()
                .any(|r| r.event().kind == "inbox_item_answered")
        );
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        assert_eq!(words(&core), before + 1);
        Ok(())
    }

    #[test]
    fn a_red_skeleton_notice_names_every_failed_command_and_holds_no_secret() -> R {
        let dir = TestDir::new("kapel-gatenotice", "summary")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let notes = "refused: [Red(Build)]\nbuild: red\nTraceback (most recent call last):\nModuleNotFoundError: x\n\
                     linter: no result; late\nF401 unused import\ntests: red\ntest-outcome: a | pass\n\
                     test-outcome: b | fail";
        tell(&mut core, "demo", "skeleton", "Skeleton", Some(1), notes);
        let title = waiting_from_events(core.events_after(0)).remove(0).title;
        let expected = "Gate red: skeleton, step Skeleton\nbuild: red\nTraceback (most recent call last):\n\
                        ModuleNotFoundError: x\nlinter: no result; late\nF401 unused import\ntests: red\n\
                        test-outcome: b | fail";
        assert_eq!(title, expected);
        Ok(())
    }

    #[test]
    fn two_red_ends_of_one_step_give_one_notification_with_the_tail() -> R {
        let dir = TestDir::new("kapel-gatenotice", "red")?;
        let pairs = vec![("api_key".to_owned(), "s3cr3t-value".to_owned())];
        let mut core = Core::open_with_secrets(&dir.join("j.jsonl"), pairs)?;
        let journal = FindingsJournal::default();
        std::fs::create_dir(dir.join(".git"))?;
        let name = if cfg!(windows) {
            r".git\kapel-step-output-0"
        } else {
            ".git/kapel-step-output-0"
        };
        let output = "first\n2\n3\n4\n5\n6\n7\n8\nkey s3cr3t-value\nlast\n";
        std::fs::write(dir.join(name), output)?;
        for commit in ["abc", "def"] {
            tell_ends(
                &journal.sender(),
                ("skeleton", commit),
                &dir,
                (&gate(Some(1)), &[], &[]),
                false,
            );
            journal.record(&mut core, "demo");
        }
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].id.starts_with("gate/demo/skeleton/test/"));
        let title = &waiting[0].title;
        assert!(title.starts_with("Gate red: skeleton, step test\n3\n"), "{title}");
        assert!(title.contains("secret:api_key") && title.ends_with("\nlast"));
        assert!(!title.contains("s3cr3t-value"));
        Ok(())
    }

    #[test]
    fn only_a_different_failure_is_told_again() -> R {
        let dir = TestDir::new("kapel-gatenotice", "again")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (output, told) in [
            ("test a::one ... FAILED\nfinished in 0.1s", 1),
            ("failures:\n    a::one\n\nfinished in 9.9s", 1),
            ("test-outcome: a::one | fail\ntook 3s", 1),
            ("test a::two ... FAILED\nfinished in 0.1s", 2),
            ("test a::one ... FAILED", 2),
            ("error in abc123 after 0.5s", 3),
            ("error in def456 after 7s", 3),
            ("another error after 7s", 4),
            ("error in abc123 after 0.5s", 4),
        ] {
            tell(&mut core, "demo", "skeleton", "test", Some(1), output);
            assert_eq!(waiting_from_events(core.events_after(0)).len(), told, "{output}");
        }
        Ok(())
    }

    #[test]
    fn a_long_output_is_told_once_though_its_timing_moves_the_cut() -> R {
        let dir = TestDir::new("kapel-gatenotice", "cut")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for time in ["7s", "1234.567s"] {
            let output = format!("{}after {time}", "word ".repeat(200));
            tell(&mut core, "demo", "skeleton", "test", Some(1), &output);
        }
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }

    #[test]
    fn only_a_withdrawn_item_is_raised_again() -> R {
        let dir = TestDir::new("kapel-gatenotice", "withdrawn")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut waiting_after_raise = |end: Option<&str>| -> R<usize> {
            match end {
                Some("withdrawn") => record_withdrawal(&mut core, "demo", "a/1", "cleared")?,
                Some(_) => {
                    let mut answered = crate::recover::program_event("demo", "inbox_item_answered", None);
                    answered.data = Some(serde_json::json!({"item_id": "a/1"}));
                    core.record(answered)?;
                }
                None => {}
            }
            raise_again(&mut core, "demo", "a/1", "title", "plan");
            let events = core.events_after(0).iter().map(|recorded| recorded.event());
            Ok(events.filter(|event| event.kind == "inbox_item_added").count())
        };
        assert_eq!(waiting_after_raise(None)?, 1);
        assert_eq!(waiting_after_raise(None)?, 1);
        assert_eq!(waiting_after_raise(Some("withdrawn"))?, 2);
        assert_eq!(waiting_after_raise(Some("answered"))?, 2);
        Ok(())
    }

    #[test]
    fn a_no_result_end_says_so() -> R {
        let dir = TestDir::new("kapel-gatenotice", "no-result")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        let missed = Unstarted {
            step: "test".to_owned(),
            text: "x".repeat(700),
        };
        tell_ends(
            &journal.sender(),
            ("U-1", "abc"),
            &dir,
            (&gate(None), &[missed], &[]),
            false,
        );
        journal.record(&mut core, "demo");
        let waiting = waiting_from_events(core.events_after(0));
        let expected = format!("Gate has no result: U-1, step test\n{}", "x".repeat(CHARS));
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].title, expected);
        Ok(())
    }

    #[test]
    fn a_step_that_waits_for_a_missing_tool_raises_no_notice_of_its_own() -> R {
        let dir = TestDir::new("kapel-gatenotice", "missing-tool")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        let missed = [Unstarted {
            step: "test".to_owned(),
            text: "coverage is not in the gate environment".to_owned(),
        }];
        let waits = ["test".to_owned()];
        tell_ends(
            &journal.sender(),
            ("U-1", "abc"),
            &dir,
            (&gate(None), &missed, &waits),
            false,
        );
        tell_no_result(&journal.sender(), ("U-3", "abc"), "mutants", "missing tool: coverage");
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        assert_eq!(events.filter(|event| event.kind == "gate_step_output").count(), 2);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_step_that_times_out_beside_a_missing_tool_still_raises_its_notice() -> R {
        let dir = TestDir::new("kapel-gatenotice", "beside-missing-tool")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        std::fs::create_dir(dir.join(".git"))?;
        std::fs::create_dir(dir.join("build"))?;
        let sandbox = Sandbox {
            build: Some(BuildDir {
                var: "KAPEL_BUILD".to_owned(),
                path: dir.join("build"),
            }),
            prepare: Vec::new(),
            ..Sandbox::default()
        };
        let step = |name: &str, run: &str| Step {
            name: name.to_owned(),
            run: run.to_owned(),
            heavy: false,
            timeout_secs: 1,
        };
        let audit = r#"echo 'missing-tool: coverage' > "$KAPEL_TOOL_REPORT"; exit 69"#;
        let steps = keeping_output(vec![step("audit", audit), step("test", "sleep 5")]);
        let run = run_gate_report(&dir, &steps, &Limiter::default(), &sandbox);
        assert_eq!(run.missing_steps, ["audit"]);
        tell_ends(
            &journal.sender(),
            ("U-1", "abc"),
            &dir,
            (&run.gate, &run.unstarted, &run.missing_steps),
            false,
        );
        journal.record(&mut core, "demo");
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].title.starts_with("Gate has no result: U-1, step test"));
        Ok(())
    }

    #[test]
    fn a_busy_step_is_told_once_and_only_after_30_minutes() -> R {
        let dir = TestDir::new("kapel-gatenotice", "busy")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        let text = format!("{LIMITER_BUSY} (exit 78): free memory is below the need on dev-x");
        let missed = [Unstarted {
            step: "test".to_owned(),
            text: text.clone(),
        }];
        let output = format!("{NOT_STARTED}{text}");
        let of = ("demo", "U-1", "test");
        let waiting = |core: &Core| waiting_from_events(core.events_after(0));
        tell_ends(
            &journal.sender(),
            ("U-1", "abc"),
            &dir,
            (&gate(None), &missed, &[]),
            false,
        );
        journal.record(&mut core, "demo");
        assert_eq!(waiting(&core).len(), 0);
        let first = core.events_after(0).last().map_or(0, |recorded| recorded.at_ms());
        tell_at(&mut core, of, None, &output, first + BUSY_WAIT_MS - 1);
        assert_eq!(waiting(&core).len(), 0);
        for later in [0, 1] {
            tell_at(&mut core, of, None, &output, first + BUSY_WAIT_MS + later);
        }
        assert_eq!(waiting(&core).len(), 1);
        let title = "Gate has no result: U-1, step test\nno device of the project had a place for the run";
        assert_eq!(waiting(&core)[0].title, title);
        assert!(!waiting(&core)[0].title.contains("dev-x") && !waiting(&core)[0].title.contains("memory"));
        let mut result = crate::recover::program_event("demo", "gate_result", Some("U-1"));
        result.data = Some(serde_json::json!({"outcome": "green", "failed_steps": []}));
        core.record(result)?;
        assert_eq!(busy_since(&core, "demo", "U-1", "test"), None);
        Ok(())
    }

    #[test]
    fn a_busy_try_listing_an_earlier_step_does_not_end_the_wait_and_the_setting_minutes_apply() -> R {
        let dir = TestDir::new("kapel-gatenotice", "other-step")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut settings = kapel_metrics::settings::Settings::default();
        kapel_wire::settingslog::change_setting(
            &mut core,
            &mut settings,
            "demo",
            "gate_busy_notice_minutes",
            7,
            "t",
            "t",
            0,
        )?;
        let output = format!("{NOT_STARTED}{LIMITER_BUSY} (exit 78)");
        let mut busy = crate::recover::program_event("demo", "gate_step_output", Some("U-1"));
        busy.data = Some(serde_json::json!({"step": "test", "output": output}));
        core.record(busy)?;
        let first = core.events_after(0).last().map_or(0, |recorded| recorded.at_ms());
        let of = ("demo", "U-1", "test");
        for _ in 0..2 {
            let mut ran = crate::recover::program_event("demo", "gate_tests_finished", Some("U-1"));
            ran.data = Some(serde_json::json!({"tests": [{"name": "lint", "exit": 0}]}));
            core.record(ran)?;
            let mut again = crate::recover::program_event("demo", "gate_step_output", Some("U-1"));
            again.data = Some(serde_json::json!({"step": "test", "output": output}));
            core.record(again)?;
        }
        assert_eq!(busy_since(&core, "demo", "U-1", "test"), Some(first));
        let minute = 60_000;
        tell_at(&mut core, of, None, &output, first + 7 * minute - 1);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 0);
        tell_at(&mut core, of, None, &output, first + 7 * minute);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }

    #[test]
    fn a_run_that_was_not_busy_ends_the_wait_whatever_its_outcome() -> R {
        let dir = TestDir::new("kapel-gatenotice", "systems")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let output = format!("{NOT_STARTED}{LIMITER_BUSY}");
        let kinds = [
            ("unit_gate_ran", serde_json::json!({})),
            (
                "gate_result",
                serde_json::json!({"outcome": "red", "failed_steps": ["other: lint"]}),
            ),
            ("gate_result", serde_json::json!({"outcome": "no_result"})),
            ("run_finished", serde_json::json!({})),
        ];
        for (kind, data) in kinds {
            let mut busy = crate::recover::program_event("demo", "gate_step_output", Some("U-1"));
            busy.data = Some(serde_json::json!({"step": "test", "output": output}));
            core.record(busy)?;
            assert!(busy_since(&core, "demo", "U-1", "test").is_some());
            let mut end = crate::recover::program_event("demo", kind, Some("U-1"));
            end.data = Some(data);
            core.record(end)?;
            assert_eq!(busy_since(&core, "demo", "U-1", "test"), None, "{kind}");
        }
        Ok(())
    }

    #[test]
    fn a_step_that_ran_in_a_gate_ends_its_wait() -> R {
        let dir = TestDir::new("kapel-gatenotice", "ran")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let output = format!("{NOT_STARTED}{LIMITER_BUSY} (exit 78)");
        let mut busy = crate::recover::program_event("demo", "gate_step_output", Some("U-1"));
        busy.data = Some(serde_json::json!({"step": "test", "output": output}));
        core.record(busy)?;
        let first = core.events_after(0).last().map_or(0, |recorded| recorded.at_ms());
        let mut ran = crate::recover::program_event("demo", "gate_tests_finished", Some("U-1"));
        let tests = serde_json::json!([{"name": "test", "exit": 0}, {"name": "unit check", "exit": 1}]);
        ran.data = Some(serde_json::json!({"tests": tests}));
        core.record(ran)?;
        let of = ("demo", "U-1", "test");
        tell_at(&mut core, of, None, &output, first + BUSY_WAIT_MS);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 0);
        Ok(())
    }

    #[test]
    fn a_busy_skeleton_step_is_told_after_30_minutes_once_for_each_wait() -> R {
        use crate::stepkeeper::{tell_busy_skeleton, tell_skeleton};
        let dir = TestDir::new("kapel-gatenotice", "busy-skeleton")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let output = format!("{NOT_STARTED}{LIMITER_BUSY}");
        let of = ("demo", "skeleton", "Skeleton");
        let waiting = |core: &Core| waiting_from_events(core.events_after(0)).len();
        let green = kapel_project::template::Step::Skeleton;
        let who = crate::recover::program_event("demo", "x", None).who;
        // The wait is ended by a red end, a refusal without check results and a pass.
        for (end, told) in [("refused: [Red(Build)]", 2), ("cannot pull the folder", 3), ("", 4)] {
            let before = waiting(&core);
            tell_busy_skeleton(&mut core, "demo");
            assert_eq!(waiting(&core), before);
            let first = busy_since(&core, "demo", "skeleton", "Skeleton").ok_or("no wait")?;
            tell_at(&mut core, of, None, &output, first + BUSY_WAIT_MS - 1);
            assert_eq!(waiting(&core), before);
            for later in [0, 1] {
                tell_busy_skeleton(&mut core, "demo");
                tell_at(&mut core, of, None, &output, first + BUSY_WAIT_MS + later);
            }
            assert_eq!(waiting(&core), before + 1);
            if end.is_empty() {
                core.record(kapel_project::steplog::step_event("demo", green, who.clone()))?;
            } else {
                tell_skeleton(&mut core, "demo", end);
            }
            assert_eq!(busy_since(&core, "demo", "skeleton", "Skeleton"), None);
            assert_eq!(waiting(&core), told, "{end}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok(())
    }

    #[test]
    fn a_red_step_with_unreadable_output_is_still_told() -> R {
        let dir = TestDir::new("kapel-gatenotice", "unreadable")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        // First no output file at all, then a folder in its place.
        let mut stopped = gate(Some(1));
        stopped.steps.extend(Gate::planned(["later"]).steps);
        tell_ends(
            &journal.sender(),
            ("skeleton", "abc"),
            &dir,
            (&stopped, &[], &[]),
            false,
        );
        std::fs::create_dir_all(dir.join(".git").join("kapel-step-output-0"))?;
        tell_ends(
            &journal.sender(),
            ("skeleton", "def"),
            &dir,
            (&gate(Some(1)), &[], &[]),
            false,
        );
        journal.record(&mut core, "demo");
        let waiting = waiting_from_events(core.events_after(0));
        let mut titles: Vec<&str> = waiting.iter().map(|item| item.title.as_str()).collect();
        titles.sort_unstable();
        let told = |unit| format!("Gate red: {unit}, step test\nthe output of the step could not be read");
        assert_eq!(titles, [told("skeleton")]);
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        assert_eq!(events.filter(|event| event.kind == "gate_step_output").count(), 2);
        Ok(())
    }

    #[test]
    fn a_green_gate_or_an_end_withdraws_the_notices_of_its_unit_only() -> R {
        let dir = TestDir::new("kapel-gatenotice", "cleared")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for unit in ["U-1", "U-2", "U-3", "skeleton"] {
            tell(&mut core, "demo", unit, "test", None, "boom");
        }
        let mut green = crate::recover::program_event("demo", "gate_result", Some("U-1"));
        green.data = Some(serde_json::json!({"outcome": "green", "failed_steps": []}));
        core.record(green)?;
        let mut dropped = crate::recover::program_event("demo", "status", Some("U-3"));
        dropped.data = Some(serde_json::json!({"status": "dropped"}));
        core.record(dropped)?;
        for _ in 0..2 {
            withdraw_cleared(&mut core, "demo");
            let ids: Vec<_> = waiting_from_events(core.events_after(0))
                .into_iter()
                .map(|w| w.id)
                .collect();
            assert_eq!(ids.len(), 2, "{ids:?}");
            assert!(ids[0].starts_with("gate/demo/U-2/") && ids[1].starts_with("gate/demo/skeleton/"));
        }
        tell(&mut core, "demo", "U-1", "test", None, "boom");
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 2);
        Ok(())
    }

    #[test]
    fn a_done_skeleton_step_withdraws_the_skeleton_notices_only() -> R {
        let dir = TestDir::new("kapel-gatenotice", "skeleton-done")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for unit in ["U-2", "skeleton"] {
            tell(&mut core, "demo", unit, "test", None, "boom");
        }
        let mut other = crate::recover::program_event("other", "project_step_done", None);
        other.data = Some(serde_json::json!({"step": "skeleton"}));
        core.record(other)?;
        withdraw_cleared(&mut core, "demo");
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 2);
        let mut done = crate::recover::program_event("demo", "project_step_done", None);
        done.data = Some(serde_json::json!({"step": "skeleton"}));
        core.record(done)?;
        for _ in 0..2 {
            withdraw_cleared(&mut core, "demo");
            let ids: Vec<_> = waiting_from_events(core.events_after(0))
                .into_iter()
                .map(|w| w.id)
                .collect();
            assert_eq!(ids.len(), 1, "{ids:?}");
            assert!(ids[0].starts_with("gate/demo/U-2/"));
        }
        Ok(())
    }

    fn busy_end(core: &mut Core, unit: &str) -> R<u64> {
        let output = format!("{NOT_STARTED}{LIMITER_BUSY} (exit 78)");
        let mut busy = crate::recover::program_event("demo", "gate_step_output", Some(unit));
        busy.data = Some(serde_json::json!({"step": "test", "output": output}));
        core.record(busy)?;
        Ok(core.events_after(0).last().map_or(0, |recorded| recorded.at_ms()))
    }

    fn start_core(core: &mut Core) -> R {
        core.record(crate::recover::program_event("", "core_started", None))?;
        Ok(())
    }

    #[test]
    fn a_core_start_ends_the_busy_wait_so_an_old_wait_is_not_told_again() -> R {
        let dir = TestDir::new("kapel-gatenotice", "core-start")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let output = format!("{NOT_STARTED}{LIMITER_BUSY} (exit 78)");
        let of = ("demo", "U-1", "test");
        let before = busy_end(&mut core, "U-1")?;
        std::thread::sleep(std::time::Duration::from_millis(5));
        start_core(&mut core)?;
        assert_eq!(busy_since(&core, "demo", "U-1", "test"), None);
        let after = busy_end(&mut core, "U-1")?;
        assert_eq!(busy_since(&core, "demo", "U-1", "test"), Some(after));
        tell_at(&mut core, of, None, &output, before + BUSY_WAIT_MS);
        let waiting = |core: &Core| waiting_from_events(core.events_after(0)).len();
        assert_eq!(waiting(&core), 0);
        tell_at(&mut core, of, None, &output, after + BUSY_WAIT_MS);
        assert_eq!(waiting(&core), 1);
        Ok(())
    }

    #[test]
    fn a_busy_notice_is_withdrawn_when_its_step_ends_otherwise_the_gate_has_a_result_or_its_wait_is_over() -> R {
        let output = format!("{NOT_STARTED}{LIMITER_BUSY} (exit 78)");
        let ended = |core: &mut Core| -> R {
            let mut end = crate::recover::program_event("demo", "gate_step_output", Some("U-1"));
            end.data = Some(serde_json::json!({"step": "test", "exit": 1, "output": "boom"}));
            core.record(end)?;
            Ok(())
        };
        let resulted = |core: &mut Core| -> R {
            let mut result = crate::recover::program_event("demo", "gate_result", Some("U-1"));
            result.data = Some(serde_json::json!({"outcome": "red", "failed_steps": ["test"]}));
            core.record(result)?;
            Ok(())
        };
        type Change = dyn Fn(&mut Core) -> R;
        let changes: [(&str, &Change); 3] = [("ended", &ended), ("result", &resulted), ("core start", &start_core)];
        for (label, change) in changes {
            let dir = TestDir::new(
                "kapel-gatenotice",
                &format!("busy-withdrawn-{}", label.replace(' ', "-")),
            )?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let first = busy_end(&mut core, "U-1")?;
            tell_at(&mut core, ("demo", "U-1", "test"), None, &output, first + BUSY_WAIT_MS);
            let waiting = |core: &Core| waiting_from_events(core.events_after(0)).len();
            assert_eq!(waiting(&core), 1, "{label}");
            busy_end(&mut core, "U-1")?;
            withdraw_cleared(&mut core, "demo");
            assert_eq!(waiting(&core), 1, "a wait that goes on keeps its notice");
            change(&mut core)?;
            withdraw_cleared(&mut core, "demo");
            assert_eq!(waiting(&core), 0, "{label}");
        }
        Ok(())
    }
}
