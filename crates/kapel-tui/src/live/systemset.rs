//! The live settings of a system: the model of a role and the usage action (R-013, R-039, R-106).

use kapel_link::Action;

use super::Live;
use crate::data::Refusal;

impl Live {
    /// Sends the model of a role of the system; the reason the core gave for a refusal is kept.
    pub(super) fn send_role_model(&mut self, system: &str, role: &str, model: &str, why: &str) -> Result<(), Refusal> {
        self.act_saying(&Action::SetRoleModel {
            system: system.to_owned(),
            role: role.to_owned(),
            model: model.to_owned(),
            why: why.to_owned(),
        })
    }

    /// Sends the usage action of the system: `stop` or `hand_over`.
    pub(super) fn send_usage_action(&mut self, system: &str, action: &str) -> Result<(), Refusal> {
        self.act_saying(&Action::SetUsageAction {
            system: system.to_owned(),
            action: action.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError, Page};

    use super::super::tests::live;
    use super::*;
    use crate::data::systems::SystemsSource;

    #[test]
    fn exact_actions_are_sent() {
        let (mut source, sent) = live(Ok(Page::Systems(Vec::new())), Ok(Done { seq: None }));
        assert_eq!(source.set_role_model("s", "runner", "m", "cheaper"), Ok(()));
        assert_eq!(source.set_usage_action("s", "hand_over"), Ok(()));
        let expected = [
            Action::SetRoleModel {
                system: "s".to_owned(),
                role: "runner".to_owned(),
                model: "m".to_owned(),
                why: "cheaper".to_owned(),
            },
            Action::SetUsageAction {
                system: "s".to_owned(),
                action: "hand_over".to_owned(),
            },
        ];
        assert_eq!(*sent.borrow(), expected);
    }

    #[test]
    fn refused_and_unavailable_are_mapped() {
        let page = Page::Systems(Vec::new());
        let reason = "no".to_owned();
        let (mut source, _) = live(Ok(page.clone()), Err(LinkError::Refused { reason }));
        assert_eq!(
            source.set_role_model("s", "r", "m", "w"),
            Err(Refusal::Said("no".to_owned()))
        );
        assert_eq!(
            source.set_usage_action("s", "stop"),
            Err(Refusal::Said("no".to_owned()))
        );
        let down = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Ok(page), Err(down));
        assert_eq!(source.set_role_model("s", "r", "m", "w"), Err(Refusal::Unavailable));
        assert_eq!(source.set_usage_action("s", "stop"), Err(Refusal::Unavailable));
    }
}
