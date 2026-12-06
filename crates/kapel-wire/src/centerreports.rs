//! What a new center session is told: the unread sub-center reports and what each sub-center leads (R-016).

use crate::base::draft_in;
use crate::subcenter::led_by;
use crate::subcenterhandoff::center_number;
use crate::subcenterreport::unread_reports;
use kapel_core::core::{Core, CoreError};
use kapel_model::Role;
use serde_json::json;

/// The text for the next center session, or none when there is no unread report and nothing is led.
pub fn reports_text(core: &Core, project: &str) -> Option<String> {
    let mut lines = Vec::new();
    for report in unread_reports(core.events_after(0), project) {
        let data = report.data.as_ref()?;
        let (session, items, reason) = (&data["session"], &data["items"], &data["reason"]);
        lines.push(format!(
            "Report of sub-center {session}: items {items}, ended by {reason}."
        ));
    }
    for led in led_by(core, &center_number(core.events_after(0), project))
        .iter()
        .filter(|l| !l.active.is_empty())
    {
        let ids: Vec<&str> = led.active.iter().map(|a| a.id.as_str()).collect();
        lines.push(format!("Sub-center {} leads {}.", led.subcenter, ids.join(", ")));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Records as the center that it read the reports with these seqs.
pub fn mark_read(core: &mut Core, project: &str, seqs: &[u64]) -> Result<(), CoreError> {
    core.batch(|core| {
        for seq in seqs {
            let mut event = draft_in(
                project,
                "center_report_read",
                Role::Center,
                None,
                json!({"report": seq}),
            );
            event.cause = Some(*seq);
            core.record(event)?;
        }
        Ok(())
    })
}
