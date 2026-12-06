//! A new baseline of changed requirements: form check, fresh review, then the baseline_made event (R-028, R-046).

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::projectfiles::load_project_or;
use crate::wire_basereview::review_requirements;
use crate::wire_steps::StepEnv;
use kapel_gate::mark::Fingerprint;
use kapel_gate::review::{ReviewerFacts, Verdict};
use kapel_journal::{Event, Recorded, Who};
use kapel_project::baselinelog;
use kapel_reqs::baseline::History;
use kapel_reqs::form;
use kapel_wire::planrebuild::from_journal;
use sha2::{Digest, Sha256};

/// Checks the changed requirements of the project folder and gives the baseline_made event for the caller to append.
/// A refusal changes nothing.
pub fn record_rebaseline(
    project_dir: &Path,
    events: &[Recorded],
    who: Who,
    what: &str,
    why: &str,
    env: &StepEnv,
) -> Result<Event, String> {
    let files = load_project_or(project_dir, |name| from_journal(events, name))?;
    let project = files.file.name.as_str();
    let refused = |error: String| format!("re-baseline refused: {error}");
    let report = form::check(&files.requirements);
    if report.exit_code() != 0 {
        return Err(refused(format!("the form check is red\n{report}")));
    }
    let sha = format!("{:x}", Sha256::digest(&files.requirements));
    let entries = baselinelog::entries(project, events);
    if entries.last().is_some_and(|entry| entry.sha == sha) {
        return Err(refused("the requirements are unchanged".into()));
    }
    let role = &files.file.roles.reviewer;
    let (passed, review) = review_requirements(
        &env.claude,
        &files.repo,
        &role.model,
        role.effort,
        &files.requirements,
        env.review_timeout,
    )?;
    let kept: Vec<_> = entries
        .iter()
        .map(|entry| (Fingerprint::of(&entry.sha, "1"), entry.what.clone(), entry.why.clone()))
        .collect();
    let facts = ReviewerFacts {
        reviewer_session: "review".into(),
        executor_session: who.session.clone().unwrap_or_default(),
        reviewer_started_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX)),
        commit_at: events.iter().map(Recorded::at_ms).max().unwrap_or(0),
        history_items: 0,
    };
    let commit = Fingerprint::of(&sha, "1");
    let verdict =
        Verdict::record(&facts, commit.clone(), passed, &review).map_err(|error| refused(format!("{error:?}")))?;
    History::from_entries(&kept)
        .make(&files.requirements, &verdict, &commit, what, why)
        .map_err(|error| refused(format!("{error:?}: {review}")))?;
    baselinelog::event(project, who, events, &sha, what, why).map_err(|error| refused(format!("{error:?}")))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_steps::tests::Dir;
    use kapel_journal::{Journal, read_all};
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn who() -> Who {
        Who {
            role: kapel_model::Role::Program,
            session: Some("author".into()),
            env: None,
            model: None,
        }
    }

    /// A stand-in claude answering every user message with `verdict`.
    fn stand_in(dir: &Path, verdict: &str) -> Result<StepEnv, Box<dyn std::error::Error>> {
        let path = dir.join("claude.sh");
        let init = r#"{"type":"system","subtype":"init","session_id":"s","model":"m","capabilities":[]}"#;
        let result = format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"VERDICT: {verdict}"}}"#
        );
        let body = format!(
            "#!/bin/sh\nwhile read -r line; do\ncase \"$line\" in *'\"type\":\"user\"'*) ;; *) continue ;; esac\nprintf '%s\\n' '{init}'\nprintf '%s\\n' '{result}'\ndone\n"
        );
        std::fs::write(&path, body)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(StepEnv {
            claude: path.to_string_lossy().into_owned(),
            limiter: Default::default(),
            review_timeout: Duration::from_secs(10),
        })
    }

    /// Journals the base version step of "demo" with the sha of the old requirements.
    fn based(dir: &Dir, sha: &str) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let path = dir.0.join("journal.jsonl");
        let data = serde_json::json!({ "step": Step::BaseVersion, "baseline": 1, "requirements_sha256": sha });
        let mut journal = Journal::open(&path)?;
        for step in Step::all().into_iter().take_while(|step| *step != Step::BaseVersion) {
            journal.append(step_event("demo", step, who()))?;
        }
        journal.append(Event {
            data: Some(data),
            ..step_event("demo", Step::BaseVersion, who())
        })?;
        drop(journal);
        Ok(read_all(&path)?.events)
    }

    #[test]
    fn changed_requirements_with_a_pass_make_baseline_two_and_the_rest_is_refused() -> Outcome {
        let dir = Dir::new("rebaseline")?;
        let events = based(&dir, "old")?;
        let pass = stand_in(&dir.0, "pass")?;
        let event = record_rebaseline(&dir.0, &events, who(), "more", "needed", &pass)?;
        let data = event.data.ok_or("data")?;
        assert_eq!(
            (data["number"].as_u64(), data["what"].as_str(), data["why"].as_str()),
            (Some(2), Some("more"), Some("needed"))
        );
        let kept = Dir::new("rebaseline-same")?;
        let same = based(
            &kept,
            &format!(
                "{:x}",
                Sha256::digest(std::fs::read_to_string(kept.0.join("requirements.md"))?)
            ),
        )?;
        assert!(record_rebaseline(&kept.0, &same, who(), "x", "y", &pass).is_err_and(|e| e.contains("unchanged")));
        assert!(record_rebaseline(&dir.0, &events, who(), " ", "y", &pass).is_err());
        let failed = stand_in(&dir.0, "fail")?;
        assert!(
            record_rebaseline(&dir.0, &events, who(), "x", "y", &failed)
                .is_err_and(|e| e.contains("ReviewNotAccepted"))
        );
        Ok(())
    }
}
