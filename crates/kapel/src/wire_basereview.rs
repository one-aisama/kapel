//! The project reviews of the requirements and of the structure by a reviewer with no tools (R-027, R-028, R-109, R-057).

use crate::claudeargs::claude_flags;
use crate::connectionstart::apply_choice;
use kapel_claude::incoming::Incoming;
use kapel_claude::session::{Answer, Session};
use kapel_gate::reviewtask::parse_verdict;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use kapel_project::retelling::Retelling;
use kapel_project::steplog::baseline;
use kapel_reqs::recovered::{check, parse};
use kapel_sessions::{Effort, NewEvent, NewSession, Permissions, SessionRecord, SystemRef, created_event};
use kapel_wire::connectionlife::connection_dirs;
use kapel_wire::sessionconn::connection_for;
use kapel_wire::word::words_from_events;
use kapel_word::{Verdict, WordKind};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// What every error of the reviewer run starts with: the reviewer failed, not the requirements.
pub const REVIEWER_FAILED: &str = "the reviewer could not give a verdict: ";

/// The target `recovered@<sha>` of the recovered requirements file of `repo`, when it can be read.
pub fn recovered_target(repo: &Path) -> Option<String> {
    let text = std::fs::read_to_string(repo.join(".kapel/recovered.toml")).ok()?;
    Some(format!("recovered@{:x}", Sha256::digest(text)))
}

/// For a project of kind Existing: the recovered requirements file must be sound and the owner must have
/// said a view word on it that is not No; other projects pass. Before the first baseline such a word on the
/// current retelling counts too (R-111).
pub fn recovered_view_word(events: &[Recorded], project: &str, repo: &Path) -> Result<(), String> {
    let existing = registry(events)
        .iter()
        .any(|found| found.card.name == project && found.card.kind == ProjectKind::Existing);
    if !existing {
        return Ok(());
    }
    let text = std::fs::read_to_string(repo.join(".kapel/recovered.toml"))
        .map_err(|error| format!("the recovered requirements .kapel/recovered.toml: {error}"))?;
    let problems = check(&parse(&text)?);
    if !problems.is_empty() {
        return Err(format!(
            "the recovered requirements have problems: {}",
            problems.join("; ")
        ));
    }
    let target = format!("recovered@{:x}", Sha256::digest(&text));
    let words = words_from_events(events);
    let accepted = |target: &str| {
        words
            .iter()
            .rev()
            .find(|word| {
                word.kind == WordKind::View && word.subject.project == project && word.subject.target == target
            })
            .is_some_and(|word| word.verdict != Some(Verdict::No))
    };
    // Nothing asks the owner for the recovered@ word, so the first baseline takes the yes on the retelling.
    let retold = || {
        std::fs::read_to_string(repo.join(".kapel/template/retelling.toml"))
            .ok()
            .and_then(|text| toml::from_str::<Retelling>(&text).ok())
            .is_some_and(|retelling| accepted(&retelling.target()))
    };
    if accepted(&target) || (baseline(project, events).is_none() && retold()) {
        return Ok(());
    }
    Err(format!("no word of the owner on the recovered view {target}"))
}

/// Reads the turn lines of `session` until its result; gives the text of the result.
async fn result_text(session: &mut Session) -> Result<String, String> {
    while let Some(line) = session.next().await {
        match line.map_err(|e| format!("{REVIEWER_FAILED}{e}"))? {
            Incoming::Result {
                is_error: true,
                subtype,
                ..
            } => return Err(format!("{REVIEWER_FAILED}the review ended with {subtype}")),
            Incoming::Result { text, .. } => return Ok(text),
            _ => {}
        }
    }
    Err(format!("{REVIEWER_FAILED}the reviewer exited before its answer"))
}

/// The record of a review session `session`: a reviewer with default permissions in `folder`.
pub fn review_record(folder: &Path, session: &str, model: &str, effort: Effort) -> Result<SessionRecord, String> {
    review_record_on(folder, session, "", (model, effort), &[])
}

/// Like `review_record`, on the connection of `project` for this device, with its chosen model and effort (R-140).
pub fn review_record_on(
    folder: &Path,
    session: &str,
    project: &str,
    (model, effort): (&str, Effort),
    events: &[Recorded],
) -> Result<SessionRecord, String> {
    let mut new = NewSession {
        device: "local".into(),
        folder: folder.to_string_lossy().into_owned(),
        role: Role::Reviewer,
        model: model.into(),
        effort,
        permissions: Permissions::Default,
        started_by: None,
    };
    let system = SystemRef {
        name: "local".into(),
        package_version: "1".into(),
    };
    let connection = connection_for(events, project, &new.device);
    apply_choice(events, connection.as_deref(), &mut new);
    let mut record = SessionRecord::new(new, system, session.into()).map_err(|e| e.to_string())?;
    record.connection = connection;
    Ok(record)
}

/// Puts `ask` to a reviewer like that of `review_requirements`, and pushes the journal events of the review session onto `journal`:
/// its creation first, its end after the result, also when the run failed or timed out.
#[allow(clippy::too_many_arguments, reason = "each is one input of the review")]
pub fn review_journaled(
    claude: &str,
    folder: &Path,
    session: &str,
    project: &str,
    (model, effort): (&str, Effort),
    events: &[Recorded],
    ask: &str,
    timeout: Duration,
    journal: &mut Vec<NewEvent>,
) -> Result<(bool, String), String> {
    let record = review_record_on(folder, session, project, (model, effort), events)?;
    let created = created_event(&record, project);
    let later = |kind: &str, data| NewEvent {
        kind: kind.into(),
        data,
        ..created.clone()
    };
    let ended = |data| later("session_result", data);
    journal.push(created.clone());
    let done = ask_reviewer(claude, &record, events, ask, timeout);
    journal.push(later("session_init", json!({"session": session, "is_error": false})));
    journal.push(match &done {
        Ok((passed, text)) => ended(json!({"session": session, "is_error": false, "passed": passed, "result": text})),
        Err(error) => ended(json!({"session": session, "is_error": true, "result": error})),
    });
    done
}

/// What the reviewer of the requirements is asked.
pub fn requirements_ask(requirements: &str) -> String {
    format!(
        "Review these project requirements.\n\
         {}\n\
         Judge the requirements as written. Point only at an unclear, contradictory or untestable statement, or at something that is more complex than needed now. \
         Never ask for new features, new cases, new limits or more detail than the requirements need. \
         Raise a point only when a builder could not build the requirement as it stands.\n\
         Answer with the first line exactly 'VERDICT: pass' or 'VERDICT: fail', then the reasons (at most five, each naming its requirement id).\n\n{requirements}",
        kapel_reqs::assignment::review_conditions()
    )
}

/// The line diff from `old` to `new`: '+ ' added, '- ' removed, two spaces unchanged.
fn line_diff(old: &str, new: &str) -> String {
    let (before, after): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    // The lengths of the longest common tails, so the walk below can pick the shared lines.
    let mut tail = vec![vec![0usize; after.len() + 1]; before.len() + 1];
    for i in (0..before.len()).rev() {
        for j in (0..after.len()).rev() {
            tail[i][j] = if before[i] == after[j] {
                tail[i + 1][j + 1] + 1
            } else {
                tail[i + 1][j].max(tail[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut diff) = (0, 0, String::new());
    while i < before.len() || j < after.len() {
        if i < before.len() && j < after.len() && before[i] == after[j] {
            diff += &format!("  {}\n", before[i]);
            (i, j) = (i + 1, j + 1);
        } else if j < after.len() && (i == before.len() || tail[i][j + 1] > tail[i + 1][j]) {
            diff += &format!("+ {}\n", after[j]);
            j += 1;
        } else {
            diff += &format!("- {}\n", before[i]);
            i += 1;
        }
    }
    diff
}

/// What the reviewer of a re-baseline is asked: the last reviewed text and the diff to `new`, the owner's
/// confirmed views as (words, retelling) pairs, and the earlier refusals since that baseline as (review text,
/// refused text) pairs, the latest last (R-028, R-046).
pub fn rebaseline_ask(
    old: &str,
    new: &str,
    views: &[(String, String)],
    refusals: &[(String, Option<String>)],
) -> String {
    let diff = line_diff(old, new);
    let changes = if old == new {
        "Nothing changed since the last passed review.\n"
    } else {
        "Diff to the new text (lines starting with '+ ' are added, '- ' removed, two spaces unchanged):\n"
    };
    let view = if views.is_empty() {
        String::new()
    } else {
        let told: String = views
            .iter()
            .map(|(words, retelling)| format!("- Owner's words: {words}\n  Confirmed retelling: {retelling}\n"))
            .collect();
        format!(
            "\nThe owner's view behind this change:\n{told}\
             What the view explicitly asks for is given. Judge only whether the rewritten requirements state the view faithfully, are checkable, agree with each other and with the unchanged requirements, and add nothing beyond the view. \
             Never refuse the view itself.\n"
        )
    };
    let earlier = match refusals.last() {
        None => String::new(),
        Some((_, text)) => {
            let told: String = refusals.iter().map(|(review, _)| format!("- {review}\n")).collect();
            let since = text.as_deref().map_or(String::new(), |last| {
                format!("Diff since the last refused text:\n{}\n", line_diff(last, new))
            });
            format!(
                "\nThis re-baseline was refused before, with these reviews:\n{told}{since}\
                 A point on text unchanged since it was raised is not raised again.\n"
            )
        }
    };
    format!(
        "Review the change of these project requirements since the last passed review.\n\
         {}\n{view}{earlier}\
         Judge only the changed requirements and the contradictions they make with the rest. \
         Text that is unchanged since the last passed review is not to be judged. \
         Never ask for new features, new cases, new limits or more detail than the requirements need.\n\
         Answer with the first line exactly 'VERDICT: pass' or 'VERDICT: fail', then the reasons (at most five, each naming its requirement id).\n\n\
         Last reviewed requirements:\n{old}\n\n{changes}{diff}",
        kapel_reqs::assignment::review_conditions()
    )
}

/// What the reviewer of the two structure diagrams is asked.
pub fn structure_ask(requirements: &str, structure: &str) -> String {
    format!(
        "Review the two structure diagrams of this project against its requirements.\n\
         {}\n\
         Judge the diagrams as written. Point only at a contradiction with the requirements, at a requirement they leave no place for, or at something that is more complex than needed now. \
         Never ask for new features or more detail than the requirements need.\n\
         Answer with the first line exactly 'VERDICT: pass' or 'VERDICT: fail', then the reasons (at most five).\n\n\
         Requirements:\n{requirements}\n\nStructure:\n{structure}",
        kapel_reqs::assignment::review_conditions()
    )
}

/// Asks a fresh reviewer with no tool to judge `requirements`; gives (passed, reasons).
/// It runs in the folder of `record`, under the login folder of its connection if `events` hold one.
/// No readable verdict, a permission request, an exit or a timeout is an error, never a pass.
pub fn review_requirements(
    claude: &str,
    record: &SessionRecord,
    events: &[Recorded],
    requirements: &str,
    timeout: Duration,
) -> Result<(bool, String), String> {
    ask_reviewer(claude, record, events, &requirements_ask(requirements), timeout)
}

pub(crate) fn ask_reviewer(
    claude: &str,
    record: &SessionRecord,
    events: &[Recorded],
    ask: &str,
    timeout: Duration,
) -> Result<(bool, String), String> {
    let mut args = claude_flags(record, vec!["--tools".into(), String::new()]);
    let mut program = claude;
    let login = record.connection.as_ref();
    if let Some(dir) = login.and_then(|name| connection_dirs(events).remove(name)) {
        args.splice(0..0, [format!("CLAUDE_CONFIG_DIR={dir}"), claude.to_string()]);
        program = "env";
    }
    let folder = Path::new(&record.folder);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("{REVIEWER_FAILED}the review runtime: {e}"))?;
    let refused = Arc::new(AtomicBool::new(false));
    let flag = refused.clone();
    let rule = Box::new(move |request: &Incoming| match request {
        Incoming::CanUseTool { .. } => {
            flag.store(true, Ordering::Relaxed);
            Some(Answer::Deny("the reviewer has no tools".into()))
        }
        _ => None,
    });
    let text = runtime.block_on(async {
        let mut session = Session::start_in(program, &args, &[], &[], rule, Some(folder))
            .await
            .map_err(|e| format!("{REVIEWER_FAILED}{e}"))?;
        let run = async {
            session
                .send_user_message(ask)
                .await
                .map_err(|e| format!("{REVIEWER_FAILED}{e}"))?;
            result_text(&mut session).await
        };
        let text = tokio::time::timeout(timeout, run)
            .await
            .unwrap_or_else(|_| Err(format!("{REVIEWER_FAILED}the review timed out")));
        drop(session.close().await);
        text
    })?;
    if refused.load(Ordering::Relaxed) {
        return Err(format!("{REVIEWER_FAILED}the reviewer asked for a tool"));
    }
    parse_verdict(&text).ok_or_else(|| format!("{REVIEWER_FAILED}the answer has no verdict on its first line"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::Who;
    use kapel_project::connections::set_connections;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_system::connection::{Connection, added_event};
    use kapel_wire::connectionchoice::set_connection_choice;
    use kapel_wire::connectionlife::set_connection_dir;
    use kapel_wire::word::record_word;
    use kapel_word::{OwnerWord, Subject};

    /// A stand-in claude: answers each user message with `$ANSWER` and tells whether it saw `--tools ""`.
    fn script(answer: &str) -> String {
        format!(
            r#"#!/bin/sh
prev=x; tools=no
for a in "$@"; do [ "$prev" = --tools ] && [ -z "$a" ] && tools=yes; prev=$a; done
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' "$line" > "$0.seen"
    answer='{answer}'$tools
    printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s","model":"m","capabilities":[]}}'
    printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}}'
done
"#
        )
    }

    fn review(dir: &Path, name: &str, body: &str, text: &str, timeout: Duration) -> Result<(bool, String), String> {
        let path = dir.join(name);
        crate::testdir::write_exec(&path, body).map_err(|e| e.to_string())?;
        let record = review_record(dir, "review", "m", Effort::Low)?;
        review_requirements(&path.to_string_lossy(), &record, &[], text, timeout)
    }

    #[test]
    fn the_retelling_word_counts_only_before_the_first_baseline() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("basereview", "retelling")?;
        std::fs::create_dir_all(dir.join(".kapel/template"))?;
        let sound = "[[req]]\nid = \"A\"\ntext = \"t\"\nmark = \"assumed\"\ncode = [\"a.rs:1\"]\n";
        std::fs::write(dir.join(".kapel/recovered.toml"), sound)?;
        let told = "number = 1\ntext = \"a thing\"";
        std::fs::write(dir.join(".kapel/template/retelling.toml"), told)?;
        let target = toml::from_str::<Retelling>(told)?.target();
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let registered = register_event(&[], "demo", ProjectKind::Existing, owner.clone())?;
        core.record(registered.ok_or("registered")?.1)?;
        let check = |core: &Core| recovered_view_word(core.events_after(0), "demo", &dir);
        let say = |core: &mut Core, verdict| -> Result<(), Box<dyn std::error::Error>> {
            let subject = Subject {
                project: "demo".into(),
                target: target.clone(),
            };
            let word = OwnerWord::new(WordKind::View, "so".into(), subject, 1, Some(verdict), None, None);
            Ok(record_word(core, &word.map_err(|e| format!("{e:?}"))?)?)
        };
        assert!(check(&core).is_err());
        say(&mut core, Verdict::No)?;
        assert!(check(&core).is_err());
        say(&mut core, Verdict::Yes)?;
        assert_eq!(check(&core), Ok(()));
        for step in Step::all() {
            let mut event = step_event("demo", step, owner.clone());
            if step == Step::BaseVersion {
                event.data = Some(json!({ "step": step, "baseline": 1 }));
            }
            core.record(event)?;
            if step == Step::BaseVersion {
                break;
            }
        }
        assert!(check(&core).is_err());
        Ok(())
    }

    #[test]
    fn the_reviewer_runs_on_the_connection_of_the_project() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("basereview", "connection")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let registered = register_event(&[], "demo", ProjectKind::New, owner.clone())?;
        core.record(registered.ok_or("registered")?.1)?;
        core.record(added_event(&Connection {
            name: "a".into(),
            harness: "claude_code".into(),
            login: "a".into(),
            device: "local".into(),
        }))?;
        let listed = set_connections("demo", core.events_after(0), owner, &["a".to_string()], "a")?;
        core.record(listed)?;
        set_connection_dir(&mut core, "a", "/logins/a")?;
        set_connection_choice(&mut core, "a", Some("chosen"), None)?;
        let path = dir.join("claude.sh");
        let body =
            script(r"VERDICT: pass\nTOOLS=").replace("prev=x;", "echo \"$CLAUDE_CONFIG_DIR\" > \"$0.login\"; prev=x;");
        crate::testdir::write_exec(&path, &body)?;
        let mut journal = Vec::new();
        let done = review_journaled(
            &path.to_string_lossy(),
            &dir,
            "review",
            "demo",
            ("m", Effort::Low),
            core.events_after(0),
            "R-001 a",
            Duration::from_secs(10),
            &mut journal,
        );
        assert_eq!(done, Ok((true, "TOOLS=yes".to_string())));
        assert_eq!(std::fs::read_to_string(dir.join("claude.sh.login"))?, "/logins/a\n");
        let created = journal.first().ok_or("no event")?;
        assert_eq!(created.kind, "session_created");
        assert_eq!(created.data["connection"], "a");
        assert_eq!(created.data["model"], "chosen");
        Ok(())
    }

    #[test]
    fn the_rebaseline_ask_gives_the_diff_and_spares_the_unchanged() {
        let ask = rebaseline_ask("R-001 a\nR-002 same", "R-001 b\nR-002 same", &[], &[]);
        assert!(
            ask.contains("Last reviewed requirements:\nR-001 a\nR-002 same"),
            "{ask}"
        );
        assert!(ask.contains("- R-001 a\n+ R-001 b\n  R-002 same\n"), "{ask}");
        assert!(ask.contains("is not to be judged"), "{ask}");
        assert!(ask.contains("Is it more complex than needed now?"), "{ask}");
        let same = rebaseline_ask("R-001 a", "R-001 a", &[], &[]);
        assert!(same.contains("Nothing changed"), "{same}");
        assert!(!same.contains("+ ") && !same.contains("- R"), "{same}");
    }

    #[test]
    fn the_rebaseline_ask_carries_the_earlier_refusals_and_the_diff_since_the_last() {
        let refused = [("R-001 is vague".to_string(), Some("R-001 b".to_string()))];
        let ask = rebaseline_ask("R-001 a", "R-001 c", &[], &refused);
        assert!(ask.contains("refused before"), "{ask}");
        assert!(ask.contains("- R-001 is vague\n"), "{ask}");
        assert!(
            ask.contains("Diff since the last refused text:\n- R-001 b\n+ R-001 c\n"),
            "{ask}"
        );
        assert!(ask.contains("is not raised again"), "{ask}");
        let none = rebaseline_ask("R-001 a", "R-001 c", &[], &[]);
        assert!(
            !none.contains("refused before") && !none.contains("not raised again"),
            "{none}"
        );
    }

    #[test]
    fn the_rebaseline_ask_holds_the_view_and_its_rule_only_when_there_is_one() {
        let views = [("make it blue".to_string(), "the page is blue".to_string())];
        let ask = rebaseline_ask("R-001 a", "R-001 b", &views, &[]);
        assert!(ask.contains("Owner's words: make it blue"), "{ask}");
        assert!(ask.contains("Confirmed retelling: the page is blue"), "{ask}");
        assert!(ask.contains("What the view explicitly asks for is given."), "{ask}");
        assert!(ask.contains("add nothing beyond the view"), "{ask}");
        assert!(ask.contains("Never refuse the view itself."), "{ask}");
        let none = rebaseline_ask("R-001 a", "R-001 b", &[], &[]);
        assert!(!none.contains("owner's view"), "{none}");
        assert!(none.contains("Judge only the changed requirements"), "{none}");
    }

    #[test]
    fn the_user_message_carries_the_review_conditions() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-basereview-seen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let done = review(
            &dir,
            "seen",
            &script(r"VERDICT: pass\nTOOLS="),
            "R-001 a",
            Duration::from_secs(10),
        );
        let seen = std::fs::read_to_string(dir.join("seen.seen")).map_err(|e| e.to_string());
        drop(std::fs::remove_dir_all(&dir));
        assert!(done.is_ok(), "{done:?}");
        let seen = seen?;
        assert!(seen.contains("Is it more complex than needed now?"), "{seen}");
        assert!(seen.contains("Do not touch style."), "{seen}");
        assert!(
            seen.contains(
                "Never ask for new features, new cases, new limits or more detail than the requirements need."
            ),
            "{seen}"
        );
        assert!(!seen.to_lowercase().contains("strict"), "{seen}");
        Ok(())
    }

    #[test]
    fn the_verdict_is_read_and_everything_else_is_an_error() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-basereview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let long = Duration::from_secs(10);
        let tools = |passed: bool, rest: &str| Ok((passed, rest.to_string()));
        let answered = [
            ("pass", r"VERDICT: pass\nTOOLS=", tools(true, "TOOLS=yes")),
            ("fail", r"VERDICT: fail\nTOOLS=", tools(false, "TOOLS=yes")),
        ];
        for (name, answer, expected) in answered {
            assert_eq!(review(&dir, name, &script(answer), "R-001 a", long), expected, "{name}");
        }
        let unreadable = review(&dir, "unreadable", &script("maybe"), "R-001 a", long);
        let silent = review(
            &dir,
            "silent",
            "#!/bin/sh\nexec sleep 30\n",
            &"x".repeat(200_000),
            Duration::from_millis(300),
        );
        drop(std::fs::remove_dir_all(&dir));
        assert!(unreadable.is_err_and(|e| e.starts_with(REVIEWER_FAILED) && e.contains("no verdict")));
        assert!(silent.is_err_and(|e| e.starts_with(REVIEWER_FAILED) && e.contains("timed out")));
        Ok(())
    }
}
