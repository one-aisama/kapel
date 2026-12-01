//! The task text of a center session: the preamble, the case, its unit and the answer format (R-091).

use crate::centeranswer::ANSWER_FORMAT;
use crate::centercase::Case;
use kapel_gate::reviewtask::ParentText;
use kapel_journal::Recorded;
use kapel_plan::PlanFile;

const PREAMBLE: &str = "You are the center of this project's build; one unit waits for you. \
You only read and decide, the program carries the decision out.
Decide one of:
- rework: the executor works again with your note.
- cut: split the unit into 2 or more smaller parts; the old unit is dropped.
- withdraw: the unit is not needed; for an item that carries the owner's view only after the owner's word.
- ask: the owner, only about how the product is built, money, risk to data or security, or release of a version; \
set withdraw_item true to ask to withdraw the item of this unit.
";

/// The whole task of a fresh center session about one case.
#[allow(
    unused_variables,
    reason = "the next unit adds what the journal says, read from the events of the project"
)]
pub fn case_prompt(
    events: &[Recorded],
    project: &str,
    plan: &PlanFile,
    case: &Case,
    parents: &[ParentText],
    folder: &str,
) -> String {
    let mut text = format!("{PREAMBLE}\nCase: {}\n", case.kind.name());
    if let Some(unit) = plan.units.iter().find(|u| u.id == case.unit) {
        text += &format!("Unit {}: {}\nWhat: {}\n", unit.id, unit.title, unit.what);
        text += &format!("Files: {}\nSize: {}\n", unit.files.join(", "), unit.size);
        text += &format!("Check: {}\n", unit.check);
        text += &format!("Cut target: {}\n", plan.settings.cut_target_lines);
        if let Some(item) = plan.items.iter().find(|i| i.id == unit.item) {
            let view = if item.view { "yes" } else { "no" };
            text += &format!("Plan item {}: {}\nOwner's view: {view}\n", item.id, item.title);
        }
    }
    for parent in parents {
        text += &format!("Parent {}: {}\n", parent.id, parent.text);
    }
    text + &format!("Code: {folder}\n\n## Answer\n{ANSWER_FORMAT}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::CaseKind;

    const PLAN: &str = "wave=1
settings={cut_target_lines=77}
item=[{id='P-1',title='the item',wave=1,view=true}]
unit=[{id='U-1',item='P-1',title='the title',what='the what',files=['a.rs','b.rs'],size=55,check='the check'}]";

    #[test]
    fn the_parts_are_present_in_order() -> Result<(), Box<dyn std::error::Error>> {
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::RolledBack,
            seq: 1,
        };
        let parents = [("R-1", "first"), ("R-2", "second")].map(|(id, text)| ParentText {
            id: id.to_string(),
            text: text.to_string(),
        });
        let text = case_prompt(&[], "mine", &plan, &case, &parents, "/code");
        let mut rest = text.as_str();
        let parts = "You are the center|waits for you|only read and decide|rework:|cut:|withdraw:|owner's word|\
            ask:|set withdraw_item true|Case: rolled_back|Unit U-1: the title|What: the what|Files: a.rs, b.rs|\
            Size: 55|Check: the check|Cut target: 77|Plan item P-1: the item|Owner's view: yes|\
            Parent R-1: first|Parent R-2: second|Code: /code|## Answer";
        for part in parts.split('|') {
            let (_, after) = rest.split_once(part).ok_or(part)?;
            rest = after;
        }
        assert_eq!(rest, format!("\n{ANSWER_FORMAT}"));
        Ok(())
    }
}
