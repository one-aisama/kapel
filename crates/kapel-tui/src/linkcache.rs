//! A link that keeps the answer of each query for a moment, so that one frame asks the core only once (R-129).

use std::time::{Duration, Instant};

use kapel_link::{Action, Done, Link, LinkError, Page, Query};

/// How long an answer is kept.
const KEPT: Duration = Duration::from_millis(500);

/// One kept answer.
struct Answer {
    query: Query,
    at: Instant,
    page: Result<Page, LinkError>,
}

/// The wrapper of a link: a query asked again within the kept time is answered without the link.
pub struct LinkCache<L> {
    link: L,
    now: Box<dyn Fn() -> Instant>,
    answers: Vec<Answer>,
}

impl<L: Link> LinkCache<L> {
    /// A cache over this link, timed by the system clock.
    pub fn new(link: L) -> Self {
        Self::with_clock(link, Box::new(Instant::now))
    }

    /// A cache over this link, timed by this clock.
    pub fn with_clock(link: L, now: Box<dyn Fn() -> Instant>) -> Self {
        Self {
            link,
            now,
            answers: Vec::new(),
        }
    }
}

impl<L: Link> Link for LinkCache<L> {
    fn page(&mut self, q: &Query) -> Result<Page, LinkError> {
        let now = (self.now)();
        self.answers.retain(|answer| now.duration_since(answer.at) < KEPT);
        if let Some(answer) = self.answers.iter().find(|answer| answer.query == *q) {
            return answer.page.clone();
        }
        let page = self.link.page(q);
        // Timed after the answer: the wait for the core does not shorten the kept time.
        self.answers.push(Answer {
            query: q.clone(),
            at: (self.now)(),
            page: page.clone(),
        });
        page
    }

    fn act(&mut self, a: &Action) -> Result<Done, LinkError> {
        let done = self.link.act(a);
        // A failed action may have changed the core too.
        self.answers.clear();
        done
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;

    /// A stand-in link: it records the queries it was sent and fails every request.
    struct StandIn(Rc<RefCell<Vec<Query>>>);

    impl Link for StandIn {
        fn page(&mut self, q: &Query) -> Result<Page, LinkError> {
            self.0.borrow_mut().push(q.clone());
            let reason = self.0.borrow().len().to_string();
            Err(LinkError::Transport { reason })
        }

        fn act(&mut self, _: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn a_repeated_query_is_sent_again_only_after_the_time_or_an_action() {
        let sent = Rc::default();
        let passed = Rc::new(Cell::new(Duration::ZERO));
        let (start, clock) = (Instant::now(), Rc::clone(&passed));
        let mut cache = LinkCache::with_clock(StandIn(Rc::clone(&sent)), Box::new(move || start + clock.get()));
        let first = cache.page(&Query::Projects);
        passed.set(KEPT - Duration::from_millis(1));
        assert_eq!(cache.page(&Query::Projects), first);
        assert_eq!(sent.borrow().len(), 1);
        assert_ne!(cache.page(&Query::Sessions), first);
        assert_eq!(sent.borrow().len(), 2);
        passed.set(KEPT);
        assert_ne!(cache.page(&Query::Projects), first);
        assert_eq!(sent.borrow().len(), 3);
        let project = "a".to_owned();
        assert!(cache.act(&Action::ArchiveProject { project }).is_ok());
        assert!(cache.page(&Query::Projects).is_err());
        assert!(cache.page(&Query::Sessions).is_err());
        assert_eq!(sent.borrow().len(), 5);
    }
}
