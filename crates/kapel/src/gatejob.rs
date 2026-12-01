//! The gate steps of a handed-in unit (R-053, R-058).

use kapel_project::localproject::LocalProject;
use kapel_runs::local::Step;

/// Time limit of the unit check when the project declares no gate step.
const CHECK_TIMEOUT_SECS: u64 = 600;

/// The project's gate steps, then the unit's own check when it is not blank.
pub fn gate_steps(project: &LocalProject, unit_check: &str) -> Vec<Step> {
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
            timeout_secs: longest.unwrap_or(CHECK_TIMEOUT_SECS),
        });
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_project::localproject::{GateStep, parse_project};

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
                heavy,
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
        assert_eq!(gate_steps(&project, "make check"), checked);
        for blank in ["", " \n\t"] {
            assert_eq!(gate_steps(&project, blank), mapped);
        }
        Ok(())
    }

    #[test]
    fn without_project_steps_the_unit_check_has_its_own_limit() -> Result<(), Box<dyn std::error::Error>> {
        let got = gate_steps(&project(&[])?, "make check");
        assert_eq!(got, [step("unit check", "make check", true, 600)]);
        Ok(())
    }
}
