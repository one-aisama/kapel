//! The first plan item of an added existing project stays in one part of it (R-113).

use std::path::Path;

use kapel_journal::Recorded;
use kapel_plan::{Item, PlanFile};
use kapel_project::projectparts::parts;
use kapel_wire::confirmgate::added_existing;

/// The item with units of the lowest wave, the first such in the plan; items of the program alone do not count.
fn first_item(plan: &PlanFile) -> Option<&Item> {
    let own = |item: &&Item| item.parent.is_empty() || !item.parent.iter().all(|p| p.starts_with("kapel:"));
    let worked = |item: &&Item| plan.units.iter().any(|unit| unit.item == item.id);
    plan.items
        .iter()
        .filter(own)
        .filter(worked)
        .min_by_key(|item| item.wave)
}

/// Why the plan of the project is refused for the files of its first item.
pub(crate) fn refusal(events: &[Recorded], project: &str, repo: &Path, plan: &PlanFile) -> Option<String> {
    if !added_existing(project, events) {
        return None;
    }
    let item = first_item(plan)?;
    let files: Vec<String> = plan
        .units
        .iter()
        .filter(|unit| unit.item == item.id)
        .flat_map(|unit| &unit.files)
        .map(|file| match repo.join(file).is_dir() {
            true => format!("{}/", file.trim_end_matches('/')),
            false => file.clone(),
        })
        .collect();
    let touched: Vec<String> = parts(files.iter().map(String::as_str)).into_iter().collect();
    (touched.len() > 1).then(|| {
        format!(
            "plan item {} is the first change and touches {} parts of the project ({}): split it so the first \
             change stays in one part",
            item.id,
            touched.len(),
            touched.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corehold::tests::{Added, Outcome, who};
    use crate::wire_steps::record_step;
    use kapel_project::steplog::{progress, step_event};
    use kapel_project::template::Step;

    fn plan(files: &str) -> String {
        format!(
            "wave = 1\n[[item]]\nid = \"P-001\"\ntitle = \"buy\"\nparent = [\"R-001\"]\nwave = 1\n\
             [[unit]]\nid = \"U-001\"\nitem = \"P-001\"\ntitle = \"buy\"\nwhat = \"soap\"\nfiles = {files}\n\
             size = 40\ncheck = \"cargo test\"\nkind = \"feature\"\nchange = \"Soap\"\nchange_group = \"added\"\n"
        )
    }

    #[test]
    fn an_added_repository_takes_a_first_item_in_one_part_only() -> Outcome {
        let mut added = Added::new("first-change")?;
        std::fs::write(
            added.folder.join(".kapel/template/principles.toml"),
            "principles = ['tests first']",
        )?;
        added.record(Step::Principles)?;
        for step in Step::all()
            .into_iter()
            .skip_while(|step| *step != Step::Requirements)
            .take_while(|step| *step != Step::Plan)
        {
            let mut event = step_event(&added.name, step, who());
            if step == Step::BaseVersion {
                event.data = Some(serde_json::json!({ "step": step, "baseline": 1 }));
            }
            added.core.record(event)?;
        }
        let file = added.folder.join("plan/plan.toml");
        std::fs::write(&file, plan("['src/app/main.py', 'src/store']"))?;
        let refusal = added.step(Step::Plan)?.err().ok_or("a wider item passed")?;
        for told in ["P-001", "src/app, src/store", "split it"] {
            assert!(refusal.contains(told), "{refusal}");
        }
        std::fs::write(
            &file,
            plan("['src/app/main.py', 'tests/test_app.py', 'pyproject.toml']"),
        )?;
        added.record(Step::Plan)?;
        assert_eq!(progress(&added.name, added.core.events_after(0)).next(), None);
        Ok(())
    }

    #[test]
    fn a_new_project_takes_a_first_item_in_two_parts() -> Outcome {
        let mut dir = crate::wire_steps::tests::Dir::new("first-change-new")?;
        crate::wire_steps::tests::walk(&mut dir, Step::Plan)?;
        std::fs::write(dir.0.join("plan.toml"), plan("['src/app/a.py', 'src/store/b.py']"))?;
        let env = crate::wire_steps::StepEnv {
            claude: "claude".into(),
            limiter: Default::default(),
            review_timeout: std::time::Duration::from_secs(10),
        };
        record_step(&dir.0, &dir.events()?, who(), Step::Plan, &env)?;
        Ok(())
    }

    #[test]
    fn the_first_item_is_the_earliest_of_the_lowest_wave_with_units_and_not_of_the_program_alone() -> Outcome {
        let item = |id: &str, parent: &str, wave: u32| {
            format!("[[item]]\nid = '{id}'\ntitle = 't'\nparent = ['{parent}']\nwave = {wave}\n")
        };
        let unit = |item: &str| {
            format!("[[unit]]\nid = 'U-{item}'\nitem = '{item}'\ntitle = 't'\nfiles = []\nsize = 1\nwhat = 'w'\n")
        };
        let text = [
            "wave = 1\n".to_owned(),
            item("P-own", "kapel:R-114", 1),
            item("P-empty", "R-001", 1),
            item("P-late", "R-001", 2),
            item("P-first", "R-001", 1),
            item("P-second", "R-001", 1),
            ["P-own", "P-late", "P-first", "P-second"].map(unit).concat(),
        ]
        .concat();
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        assert_eq!(first_item(&plan).map(|item| item.id.as_str()), Some("P-first"));
        Ok(())
    }
}
