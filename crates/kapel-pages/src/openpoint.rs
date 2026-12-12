//! The owner's reply to a retelling item that carries an open point: a chosen option or a No (R-111).

use crate::answer::refused;
use kapel_core::pages::Refusal;
use kapel_link::Reply;

/// Whether the item is a retelling asked with more than the options Yes and No.
pub(crate) fn is_open_point(id: &str, subject: &str, options: &[String]) -> bool {
    id.starts_with("step/") && subject.starts_with("retelling-") && options != ["Yes", "No"]
}

/// The open question of the item `title`, which holds it after the retelling or within it.
fn question(title: &str) -> &str {
    title
        .rsplit_once("\nStill to settle: ")
        .map_or(title, |(_, question)| question)
}

/// A choice among the `options` that says what was chosen, or the No of the last one; a bare yes is refused.
pub(crate) fn reply(title: &str, options: &[String], reply: Reply) -> Result<Reply, Refusal> {
    match reply {
        Reply::Choice { index, text } => {
            let at = usize::try_from(index).ok().filter(|at| *at < options.len());
            let at = at.ok_or_else(|| refused("choose one of the options"))?;
            if at + 1 == options.len() {
                return Ok(Reply::No { reason: text });
            }
            let text = format!("Chose \"{}\" for the open point: {}", options[at], question(title));
            Ok(Reply::Choice { index, text })
        }
        Reply::No { .. } => Ok(reply),
        _ => Err(refused("choose one of the options")),
    }
}

#[cfg(test)]
mod tests;
