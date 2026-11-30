//! Check window rule: how many items are checked at once, and how it moves.

/// How the window shrinks after a failed check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shrink {
    /// Divide the size by two.
    Halve,
    /// Jump to a fixed size.
    Set(u32),
}

/// How the window grows after a successful check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grow {
    /// Add a fixed number of items.
    Add(u32),
    /// Leave the size unchanged.
    Keep,
}

/// The rule that moves the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowRule {
    pub on_failure: Shrink,
    pub on_success: Grow,
    /// Smallest allowed window.
    pub min: u32,
    /// Optional extra cap on the window.
    pub max_setting: Option<u32>,
}

impl Default for WindowRule {
    fn default() -> Self {
        Self {
            on_failure: Shrink::Halve,
            on_success: Grow::Add(1),
            min: 1,
            max_setting: None,
        }
    }
}

/// The current window size together with its rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub size: u32,
    pub rule: WindowRule,
}

impl Window {
    /// Size after a failed check (not limited by capacity).
    pub fn next_on_failure(&self) -> u32 {
        let raw = match self.rule.on_failure {
            Shrink::Halve => self.size / 2,
            Shrink::Set(n) => n,
        };
        self.limit(raw, u32::MAX)
    }

    /// Size after a successful check, limited by free capacity.
    pub fn next_on_success(&self, free_capacity: u32) -> u32 {
        let raw = match self.rule.on_success {
            Grow::Add(n) => self.size.saturating_add(n),
            Grow::Keep => self.size,
        };
        self.limit(raw, free_capacity)
    }

    /// Current size limited by free capacity and the rule.
    pub fn clamp(&self, free_capacity: u32) -> u32 {
        self.limit(self.size, free_capacity)
    }

    /// Replace the rule; the next step follows the new rule.
    pub fn set_rule(&mut self, rule: WindowRule) {
        self.rule = rule;
    }

    fn limit(&self, raw: u32, free_capacity: u32) -> u32 {
        let cap = self.rule.max_setting.map_or(free_capacity, |m| m.min(free_capacity));
        raw.min(cap).max(self.rule.min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(size: u32) -> Window {
        Window {
            size,
            rule: WindowRule::default(),
        }
    }

    #[test]
    fn failure_halves() {
        assert_eq!(win(4).next_on_failure(), 2);
        assert_eq!(win(1).next_on_failure(), 1);
    }

    #[test]
    fn success_grows_within_capacity() {
        assert_eq!(win(4).next_on_success(10), 5);
        assert_eq!(win(3).next_on_success(2), 2);
    }

    #[test]
    fn zero_capacity_gives_min() {
        assert_eq!(win(4).clamp(0), 1);
        assert_eq!(win(4).next_on_success(0), 1);
    }

    #[test]
    fn max_setting_caps() {
        let mut w = win(4);
        w.rule.max_setting = Some(3);
        assert_eq!(w.next_on_success(10), 3);
    }

    #[test]
    fn changed_rule_applies() {
        let mut w = win(4);
        w.set_rule(WindowRule {
            on_failure: Shrink::Set(1),
            on_success: Grow::Add(2),
            ..WindowRule::default()
        });
        assert_eq!(w.next_on_failure(), 1);
        assert_eq!(w.next_on_success(10), 6);
    }

    #[test]
    fn max_value_does_not_overflow() {
        let w = win(u32::MAX);
        assert_eq!(w.next_on_success(u32::MAX), u32::MAX);
        assert_eq!(w.next_on_failure(), u32::MAX / 2);
    }
}
