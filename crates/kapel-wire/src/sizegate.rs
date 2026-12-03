//! The size and formatting checks of a unit's real diff as gate steps, judged once per commit (R-035).

use crate::diffcheck::{check_format, check_size};
use crate::gatepath::GateInput;
use kapel_core::core::{Core, CoreError};
use kapel_gate::fixsize::SizeVerdict;
use kapel_gate::steps::StepResult;

pub(crate) const SIZE_STEP: &str = "unit size";
pub(crate) const FORMAT_STEP: &str = "formatting";
const FIX_REASON: &str = "fix round after a failed review";

/// The two gate steps of the unit's diff. Call before this attempt's verdict is recorded: an earlier failed
/// review makes it a fix round. A commit whose steps are journalled keeps them and records no size or format fact.
pub fn size_steps(
    core: &mut Core,
    input: &GateInput,
    diff: &str,
    limits: &kapel_plan::Settings,
) -> Result<Vec<StepResult>, CoreError> {
    let (project, unit) = (input.project, input.unit);
    let events = core.events_after(0).iter().map(|r| r.event());
    let mut own = events.filter(|e| e.project == project && e.unit.as_deref() == Some(unit));
    let judged: Vec<StepResult> = own
        .clone()
        .filter(|e| e.kind == "code_check" && e.commit.as_deref() == Some(input.commit))
        .filter_map(|e| e.data.as_ref())
        .filter_map(|data| {
            let name = data["step"].as_str()?;
            let exit = data["exit"].as_i64().and_then(|exit| i32::try_from(exit).ok());
            [SIZE_STEP, FORMAT_STEP].contains(&name).then(|| step(name, exit))
        })
        .take(2)
        .collect();
    if !judged.is_empty() {
        return Ok(judged);
    }
    let fix_round = own.any(|e| e.kind == "review_verdict" && e.data.as_ref().is_some_and(|d| d["accepted"] == false));
    let (limit, tolerance) = (limits.unit_size_limit, limits.review_fix_tolerance);
    let size = check_size(core, project, unit, diff, limit, tolerance, fix_round, FIX_REASON)?;
    let format_ok = check_format(core, project, unit, diff)?;
    let red = [matches!(size, SizeVerdict::Red { .. }), !format_ok];
    Ok([SIZE_STEP, FORMAT_STEP]
        .into_iter()
        .zip(red)
        .map(|(name, red)| step(name, Some(i32::from(red))))
        .collect())
}

fn step(name: &str, exit: Option<i32>) -> StepResult {
    StepResult {
        name: name.to_string(),
        exit,
    }
}
