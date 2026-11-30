//! Routing of a session question to the center or to the owner's inbox (R-006).

use crate::inbox::{Inbox, InboxError, InboxItem};
use crate::inbox_kind::InboxKind;
use crate::reason::CallReason;
use kapel_model::Role;

/// Class of the rule a question touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleClass {
    /// A rule of security.
    Security,
    /// A rule of quality.
    Quality,
}

/// Why a question is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteRefusal {
    /// The asker may not ask, or the security rule forbids it.
    NotAllowedToAsk,
    /// The center asks without one of the four occasions.
    OutsideFourOccasions,
}

/// Where a question goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Goes to the center.
    ToCenter,
    /// Goes to the owner's inbox as an item of this kind.
    OwnerInbox(InboxKind),
    /// Refused.
    Refused(RouteRefusal),
}

/// A question raised by a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub asker: Role,
    pub session: String,
    pub project: String,
    pub text: String,
    pub class: Option<RuleClass>,
    /// True when the matched rule is "ask"; false when it is "forbid". Read only for Security.
    pub ask_rule: bool,
    pub call: Option<CallReason>,
}

/// Routes a question: the security class first, then the asker.
pub fn route(q: &Question) -> Route {
    match (q.class, q.ask_rule) {
        (Some(RuleClass::Security), true) => return Route::OwnerInbox(InboxKind::SecurityPermission),
        (Some(RuleClass::Security), false) => return Route::Refused(RouteRefusal::NotAllowedToAsk),
        _ => {}
    }
    match (q.asker, q.call) {
        (Role::Executor, _) => Route::ToCenter,
        (Role::Center, Some(_)) => Route::OwnerInbox(InboxKind::CenterQuestion),
        (Role::Center, None) => Route::Refused(RouteRefusal::OutsideFourOccasions),
        _ => Route::Refused(RouteRefusal::NotAllowedToAsk),
    }
}

/// A session cannot answer its own request.
pub fn may_answer(request_session: &str, answering_session: &str) -> bool {
    request_session != answering_session
}

/// The inbox item for an owner route; `None` for every other route.
pub fn to_inbox_item(q: &Question, id: &str) -> Result<Option<InboxItem>, InboxError> {
    let Route::OwnerInbox(kind) = route(q) else {
        return Ok(None);
    };
    let first = q.text.lines().next().unwrap_or("");
    let title: String = first.chars().take(80).collect();
    InboxItem::new(id, &q.project, kind, &title, &q.session).map(Some)
}

/// Routes a question and, for an owner route, adds its item to the inbox at once (R-018).
pub fn raise_now(inbox: &mut Inbox, q: &Question, id: &str) -> Result<Route, InboxError> {
    if let Some(item) = to_inbox_item(q, id)? {
        inbox.add(item)?;
    }
    Ok(route(q))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(asker: Role, class: Option<RuleClass>, ask_rule: bool, call: Option<CallReason>) -> Question {
        Question {
            asker,
            session: "s1".into(),
            project: "p1".into(),
            text: "Need a decision\nsecond line".into(),
            class,
            ask_rule,
            call,
        }
    }

    #[test]
    fn executor_goes_to_center() -> Result<(), InboxError> {
        let question = q(Role::Executor, None, false, None);
        assert_eq!(route(&question), Route::ToCenter);
        assert_eq!(to_inbox_item(&question, "i1")?, None);
        Ok(())
    }

    #[test]
    fn center_with_reason_gets_item() -> Result<(), InboxError> {
        let question = q(Role::Center, None, false, Some(CallReason::Money));
        assert_eq!(route(&question), Route::OwnerInbox(InboxKind::CenterQuestion));
        let item = to_inbox_item(&question, "i1")?.ok_or(InboxError::EmptySubject)?;
        assert_eq!(item.kind, InboxKind::CenterQuestion);
        assert_eq!(item.title, "Need a decision");
        assert_eq!(item.subject, "s1");
        assert_eq!(item.project, "p1");
        let mut inbox = Inbox::default();
        inbox.add(item)?;
        assert_eq!(inbox.open_count(), 1);
        Ok(())
    }

    #[test]
    fn center_without_reason_refused() -> Result<(), InboxError> {
        let question = q(Role::Center, None, false, None);
        assert_eq!(route(&question), Route::Refused(RouteRefusal::OutsideFourOccasions));
        assert_eq!(to_inbox_item(&question, "i1")?, None);
        Ok(())
    }

    #[test]
    fn security_ask_gives_permission_item() -> Result<(), InboxError> {
        let question = q(Role::Executor, Some(RuleClass::Security), true, None);
        assert_eq!(route(&question), Route::OwnerInbox(InboxKind::SecurityPermission));
        assert_eq!(
            to_inbox_item(&question, "i1")?.map(|i| i.kind),
            Some(InboxKind::SecurityPermission)
        );
        Ok(())
    }

    #[test]
    fn security_forbid_refused() -> Result<(), InboxError> {
        let question = q(Role::Center, Some(RuleClass::Security), false, Some(CallReason::Money));
        assert_eq!(route(&question), Route::Refused(RouteRefusal::NotAllowedToAsk));
        assert_eq!(to_inbox_item(&question, "i1")?, None);
        assert_eq!(
            route(&q(Role::Reviewer, None, false, None)),
            Route::Refused(RouteRefusal::NotAllowedToAsk)
        );
        Ok(())
    }

    #[test]
    fn session_cannot_answer_own_request() {
        assert!(!may_answer("s1", "s1"));
        assert!(may_answer("s1", "s2"));
    }

    #[test]
    fn center_question_reaches_inbox_at_once() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        let question = q(Role::Center, None, false, Some(CallReason::Money));
        let routed = raise_now(&mut inbox, &question, "i1")?;
        assert_eq!(routed, Route::OwnerInbox(InboxKind::CenterQuestion));
        assert_eq!(inbox.open_count(), 1);
        Ok(())
    }

    #[test]
    fn security_ask_reaches_inbox_at_once() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        let question = q(Role::Executor, Some(RuleClass::Security), true, None);
        let routed = raise_now(&mut inbox, &question, "i1")?;
        assert_eq!(routed, Route::OwnerInbox(InboxKind::SecurityPermission));
        assert_eq!(inbox.open_count(), 1);
        Ok(())
    }

    #[test]
    fn executor_and_refused_leave_inbox_empty() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        let executor = q(Role::Executor, None, false, None);
        assert_eq!(raise_now(&mut inbox, &executor, "i1")?, Route::ToCenter);
        let refused = q(Role::Center, None, false, None);
        let routed = raise_now(&mut inbox, &refused, "i2")?;
        assert_eq!(routed, Route::Refused(RouteRefusal::OutsideFourOccasions));
        assert_eq!(inbox.open_count(), 0);
        Ok(())
    }
}
