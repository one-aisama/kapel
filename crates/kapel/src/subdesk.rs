//! The sub-center desk: asks the loop to start a sub-center for the next scope of the queue (R-016).

use kapel_core::core::Core;
use kapel_plan::{PlanFile, UsageReading};
use kapel_project::localproject::LocalProject;
use kapel_wire::buildloop::Signal;
use kapel_wire::scopequeue::next_scope;
use kapel_wire::settingslog::settings_from_events;

/// The start of the next sub-center, if the project has a center and the queue gives a scope now.
pub fn next_start(core: &Core, project: &LocalProject, plan: &PlanFile, reading: UsageReading) -> Option<Signal> {
    project.roles.center.as_ref()?;
    let settings = settings_from_events(core.events_after(0), &project.name).ok()?;
    next_scope(core, &project.name, plan, &settings, reading).map(Signal::StartSubcenter)
}

#[cfg(all(test, unix))]
mod tests {
    use crate::serve::{ServeOptions, build_driver, tests::sample};
    use kapel_core::core::Core;

    #[test]
    fn of_a_plan_of_three_items_two_subcenters_are_started() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, repo) = sample("subdesk")?;
        let project = repo.join(".kapel/project.toml");
        let text = std::fs::read_to_string(&project)?;
        std::fs::write(
            &project,
            text + "roles.center = { model = \"model-c\", effort = \"low\" }\n",
        )?;
        let mut plan = String::from("wave = 1\n");
        for n in 1..=3 {
            plan += &format!("[[item]]\nid = \"P-{n}\"\ntitle = \"t\"\nparent = [\"R-001\"]\nwave = 1\n");
            plan += &format!("[[unit]]\nid = \"U-{n}\"\nitem = \"P-{n}\"\ntitle = \"t\"\n");
            plan += "files = [\"a.rs\"]\nsize = 5\ncheck = \"c\"\nwhat = \"w\"\n";
        }
        std::fs::write(repo.join("plan.toml"), plan)?;
        let claude = dir.0.join("claude");
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let write = r#"printf '#!/bin/sh\ncat > /dev/null\n' > "$1" && chmod +x "$1""#;
        let mut sh = std::process::Command::new("sh");
        assert!(sh.args(["-c", write, "sh"]).arg(&claude).status()?.success());
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let options = ServeOptions {
            project: repo,
            config_text: "usage_assumed_percent = 10".into(),
            claude: claude.to_string_lossy().into_owned(),
        };
        let mut driver = build_driver(&mut core, options)?;
        for started in [1, 2, 2, 2] {
            let results = format!("{:?}", driver.turn(&mut core));
            let events = core.events_after(0).iter();
            let scopes = events.filter(|r| r.event().kind == "subcenter_scope").count();
            assert_eq!(scopes, started, "{results}");
        }
        Ok(())
    }
}
