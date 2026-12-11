//! The owner's reply to a retelling item that carries an open point is recorded as a No verdict (R-111).

use crate::answer::refused;
use kapel_core::pages::Refusal;
use kapel_link::Reply;

/// Whether the item is a retelling asked with more than the options Yes and No.
pub(crate) fn is_open_point(id: &str, subject: &str, options: &[String]) -> bool {
    id.starts_with("step/") && subject.starts_with("retelling-") && options != ["Yes", "No"]
}

/// The No verdict a choice among the `options` stands for; a bare yes is refused.
pub(crate) fn verdict(options: &[String], reply: Reply) -> Result<Reply, Refusal> {
    match reply {
        Reply::Choice { index, text } => {
            let at = usize::try_from(index).ok().filter(|at| *at < options.len());
            let at = at.ok_or_else(|| refused("choose one of the options"))?;
            if at + 1 == options.len() {
                return Ok(Reply::No { reason: text });
            }
            let reason = format!("Still to settle, answered: {}", options[at]);
            Ok(Reply::No { reason })
        }
        Reply::No { .. } => Ok(reply),
        _ => Err(refused("choose one of the options")),
    }
}

#[cfg(test)]
mod tests;
