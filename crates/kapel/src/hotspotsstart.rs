//! The hot spots of a registered existing project, read from its history and recorded (R-111).

use std::path::Path;
use std::process::Command;

use kapel_code::hotspots::{from_log, read_log};
use kapel_core::core::Core;
use kapel_journal::event::{HOT_SPOTS_FOUND, HotSpotsFound, Spot};
use kapel_journal::{Event, Who};
use kapel_model::Role;

/// How many files are kept.
const TOP: usize = 20;

/// Records the most changed files of the history of `folder` for the project `name`.
pub(crate) fn record_hot_spots(core: &mut Core, name: &str, folder: &Path) -> Result<(), String> {
    let log = read_log(folder)?;
    record_log(core, name, folder, &log)
}

/// Records the hot spots of `log` at the commit of `folder`; records nothing if it cannot be read.
fn record_log(core: &mut Core, name: &str, folder: &Path, log: &str) -> Result<(), String> {
    let mut git = Command::new("git");
    git.arg("-C").arg(folder).args(["rev-parse", "HEAD"]);
    let head = git.output().map_err(|e| format!("cannot run git: {e}"))?;
    if !head.status.success() {
        let error = String::from_utf8_lossy(&head.stderr);
        return Err(format!("cannot read the commit: {}", error.trim()));
    }
    let spots = from_log(log, TOP).into_iter().map(|spot| Spot {
        path: spot.path,
        changes: spot.changes,
    });
    let found = HotSpotsFound {
        spots: spots.collect(),
        commit: String::from_utf8_lossy(&head.stdout).trim().to_owned(),
    };
    let event = Event {
        seq: 0,
        kind: HOT_SPOTS_FOUND.into(),
        project: name.into(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::to_value(found).map_err(|e| e.to_string())?),
    };
    core.record(event).map(drop).map_err(|e| format!("{e:?}"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_register::register_in;
    use crate::wire_skeleton::tests::commit_skeleton;
    use crate::wire_steps::tests::Dir;
    use kapel_project::card::ProjectKind;

    #[test]
    fn only_an_existing_project_gets_its_ranked_hot_spots() -> Result<(), Box<dyn std::error::Error>> {
        for (kind, label) in [(ProjectKind::Existing, "hot-existing"), (ProjectKind::New, "hot-new")] {
            let dir = Dir::new(label)?;
            commit_skeleton(&dir.0, ["true", "true", "true"])?;
            std::fs::write(
                dir.0.join("plan.toml"),
                std::fs::read_to_string(dir.0.join("plan.toml"))? + "\n",
            )?;
            let mut git = Command::new("git");
            git.arg("-C").arg(&dir.0);
            git.args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"]);
            git.args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]);
            git.args(["commit", "-q", "-a", "-m", "second"]);
            assert!(git.status()?.success());
            let mut core = Core::open(&dir.0.join("j.jsonl"))?;
            register_in(&mut core, &dir.0, kind)?;
            let mut events = core.events_after(0).iter().map(|r| r.event());
            let data = events.find(|e| e.kind == HOT_SPOTS_FOUND).and_then(|e| e.data.clone());
            if kind == ProjectKind::New {
                assert_eq!(data, None);
                continue;
            }
            let found: HotSpotsFound = serde_json::from_value(data.ok_or("no event")?)?;
            assert_eq!((found.spots[0].path.as_str(), found.spots[0].changes), ("plan.toml", 2));
            assert!(found.spots[1..].iter().all(|spot| spot.changes == 1));
            assert_eq!(found.commit.len(), 40);
        }
        Ok(())
    }

    #[test]
    fn an_unreadable_commit_records_no_event() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("hot-no-commit")?;
        let mut git = Command::new("git");
        git.arg("-C").arg(&dir.0).args(["init", "-q"]);
        assert!(git.status()?.success());
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        assert!(record_log(&mut core, "p", &dir.0, "a.rs\n").is_err());
        let mut events = core.events_after(0).iter().map(|r| r.event());
        assert!(events.all(|e| e.kind != HOT_SPOTS_FOUND));
        Ok(())
    }
}
