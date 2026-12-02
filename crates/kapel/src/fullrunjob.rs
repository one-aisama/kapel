//! The steps of a full run after a merge, and the reuse of an input that ran green (R-078, R-055).

use kapel_core::core::Core;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_runs::local::Step;
use kapel_wire::systemchecks::{SystemCheck, system_checks};

use crate::gatejob::{gate_steps, with_system_checks};

/// The gate steps of the project, the system checks of the merged units, then the plan check of
/// every merged unit (once per distinct command): a later merge may break an earlier unit's check.
/// System checks that cannot be told stay the never-run step, so the run is not green.
pub fn full_steps(project: &LocalProject, plan: &PlanFile, merged: &[String], events: &[Recorded]) -> Vec<Step> {
    let mut checks: Result<Vec<SystemCheck>, _> = Ok(Vec::new());
    for unit in merged {
        match (system_checks(&project.name, unit, events), &mut checks) {
            (Ok(found), Ok(all)) => {
                let fresh: Vec<_> = found
                    .into_iter()
                    .filter(|new| !all.iter().any(|old| old.id == new.id))
                    .collect();
                all.extend(fresh);
            }
            (Err(error), _) => checks = Err(error),
            (Ok(_), Err(_)) => {}
        }
    }
    let mut steps = with_system_checks(gate_steps(project, "", 600), "", checks, 600);
    let longest = steps.iter().map(|step| step.timeout_secs).max().unwrap_or(600);
    for unit in plan.units.iter().filter(|unit| merged.contains(&unit.id)) {
        let run = unit.check.trim();
        if !run.is_empty() && !steps.iter().any(|step| step.run == run) {
            steps.push(Step {
                name: format!("unit check {}", unit.id),
                run: run.to_owned(),
                heavy: true,
                timeout_secs: longest,
            });
        }
    }
    steps
}

/// True only when a `merge_checked` event for exactly `head` and `env_version` holds every
/// command of `steps` as green, and none of them is blank.
pub fn reused(events: &[Recorded], head: &str, env_version: &str, steps: &[String]) -> bool {
    if steps.iter().any(|run| run.trim().is_empty()) {
        return false;
    }
    events.iter().map(Recorded::event).any(|event| {
        let data = event.data.as_ref();
        let green = data.and_then(|data| data.get("steps")?.as_array());
        event.kind == "merge_checked"
            && event.commit.as_deref() == Some(head)
            && data.and_then(|data| data.get("env_version")?.as_str()) == Some(env_version)
            && green.is_some_and(|green| {
                steps
                    .iter()
                    .all(|run| green.iter().any(|one| one.as_str() == Some(run)))
            })
    })
}

/// Journals that the merge commit `commit` ran `steps` green under `env_version`; a failed write
/// is only printed, the fault stays set in the core.
pub fn record_merge_checked(core: &mut Core, project: &str, commit: &str, env_version: &str, steps: &[String]) {
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    let event = Event {
        seq: 0,
        kind: "merge_checked".to_owned(),
        project: project.to_owned(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: Some(commit.to_owned()),
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::json!({"env_version": env_version, "steps": steps})),
    };
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_plan::parse_plan;
    use kapel_project::localproject::parse_project;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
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
        [[gate]]
        name = "fmt"
        run = "fmt it"
        heavy = false
        timeout = 60
    "#;

    fn unit(id: &str, check: &str) -> String {
        format!(
            "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\ncheck = \"{check}\"\n"
        )
    }

    #[test]
    fn the_steps_of_two_merged_units_hold_each_check_once() -> Outcome {
        let project = parse_project(PROJECT)?;
        let plan = parse_plan(&format!(
            "wave = 1\n{}{}{}",
            unit("U-1", "a"),
            unit("U-2", "a"),
            unit("U-3", "c")
        ))
        .map_err(|e| format!("{e:?}"))?;
        let merged = ["U-1".to_owned(), "U-2".to_owned()];
        let steps = full_steps(&project, &plan, &merged, &[]);
        let got: Vec<_> = steps
            .iter()
            .map(|s| (s.name.as_str(), s.run.as_str(), s.heavy, s.timeout_secs))
            .collect();
        assert_eq!(got, [("fmt", "fmt it", false, 60), ("unit check U-1", "a", true, 60)]);
        Ok(())
    }

    #[test]
    fn reuse_needs_a_superset_the_same_commit_and_the_same_env_version() -> Outcome {
        let temp = std::env::temp_dir().join(format!("kapel-fullrun-{}", std::process::id()));
        std::fs::create_dir_all(&temp)?;
        let mut core = Core::open(&temp.join("journal.jsonl"))?;
        let ran = ["a".to_owned(), "b".to_owned()];
        record_merge_checked(&mut core, "demo", "c1", "1", &ran);
        let events = core.events_after(0);
        let want = |head, env, steps: &[&str]| {
            reused(
                events,
                head,
                env,
                &steps.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
            )
        };
        assert!(want("c1", "1", &["a"]) && want("c1", "1", &["b", "a"]));
        assert!(!want("c1", "1", &["a", "c"]) && !want("c2", "1", &["a"]) && !want("c1", "2", &["a"]));
        assert!(!want("c1", "1", &["a", " "]));
        drop(std::fs::remove_dir_all(&temp));
        Ok(())
    }
}
