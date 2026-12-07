//! The hot spots of a registered existing project, read from its history and recorded (R-111).

use std::path::Path;
use std::process::Command;

use kapel_code::hotspots::{from_log_of, read_log};
use kapel_code::signsdata::{builtin_rust, parse_signs};
use kapel_core::core::Core;
use kapel_env::class::ElementKind;
use kapel_journal::event::{HOT_SPOTS_FOUND, HotSpotsFound, Spot};
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_project::projectsystem::current_system;
use kapel_wire::systemword::systems_from_journal;

/// How many files are kept.
const TOP: usize = 20;

/// Records the most changed stack files of the history of `folder` for the project `name`.
pub(crate) fn record_hot_spots(core: &mut Core, name: &str, folder: &Path) -> Result<(), String> {
    let log = read_log(folder)?;
    record_log(core, name, folder, &log)
}

/// The extensions of the enabled signs elements of the project's current system, or of Rust if it has none.
fn stack_extensions(project: &str, events: &[Recorded]) -> Vec<String> {
    let store = systems_from_journal(events).ok();
    let entry = current_system(project, events).and_then(|name| store?.get(&name).cloned());
    let elements = entry
        .map(|entry| entry.system().package.elements.clone())
        .unwrap_or_default();
    let signs = elements.iter().filter(|e| e.kind == ElementKind::Signs && e.enabled);
    let extensions: Vec<String> = signs
        .filter_map(|e| parse_signs(&e.text).ok())
        .flat_map(|signs| signs.extensions)
        .collect();
    if extensions.is_empty() {
        return builtin_rust().extensions;
    }
    extensions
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
    let extensions = stack_extensions(name, core.events_after(0));
    let spots = from_log_of(log, TOP, &extensions).into_iter().map(|spot| Spot {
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
        let rust_only: &[(&str, u32)] = &[("a.rs", 2)];
        for (kind, label, with_system, expected) in [
            (
                ProjectKind::Existing,
                "hot-signs",
                true,
                &[("a.rs", 2), ("b.py", 1)][..],
            ),
            (ProjectKind::Existing, "hot-rust", false, rust_only),
            (ProjectKind::New, "hot-new", true, &[]),
        ] {
            let dir = Dir::new(label)?;
            commit_skeleton(&dir.0, ["true", "true", "true"])?;
            for (message, files) in [("second", &["a.rs", "b.py"][..]), ("third", &["a.rs"])] {
                for file in files {
                    std::fs::write(dir.0.join(file), message)?;
                }
                let plan = dir.0.join("plan.toml");
                std::fs::write(&plan, std::fs::read_to_string(&plan)? + "\n")?;
                for args in [&["add", "-A"][..], &["commit", "-q", "-m", message]] {
                    let mut git = Command::new("git");
                    git.arg("-C").arg(&dir.0);
                    git.args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"]);
                    git.args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]);
                    assert!(git.args(args).status()?.success());
                }
            }
            let mut core = Core::open(&dir.0.join("j.jsonl"))?;
            if with_system {
                crate::firststart::prepare(&mut core)?;
            }
            register_in(&mut core, &dir.0, kind)?;
            let mut events = core.events_after(0).iter().map(|r| r.event());
            let data = events.find(|e| e.kind == HOT_SPOTS_FOUND).and_then(|e| e.data.clone());
            if kind == ProjectKind::New {
                assert_eq!(data, None);
                continue;
            }
            let found: HotSpotsFound = serde_json::from_value(data.ok_or("no event")?)?;
            let ranked: Vec<_> = found.spots.iter().map(|s| (s.path.as_str(), s.changes)).collect();
            assert_eq!(ranked, expected);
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
