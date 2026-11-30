//! Cap of line runs of a sub-center: counts starts and refuses past the cap (R-016).

use thiserror::Error;

/// The cap of line runs is reached; no further run may start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("cap of {cap} line runs reached")]
pub struct CapReached {
    pub cap: u32,
}

/// A cap of zero is refused at creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("cap of line runs must be at least 1")]
pub struct ZeroCap;

/// Counter of line runs started by a sub-center against its cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunCap {
    cap: u32,
    started: u32,
}

impl RunCap {
    /// Creates a counter with nothing started; a cap of 0 is refused.
    pub fn new(cap: u32) -> Result<Self, ZeroCap> {
        if cap == 0 {
            return Err(ZeroCap);
        }
        Ok(Self { cap, started: 0 })
    }

    /// Counts one line run and returns how many have started; refuses past the cap.
    pub fn start_line(&mut self) -> Result<u32, CapReached> {
        if self.started >= self.cap {
            return Err(CapReached { cap: self.cap });
        }
        self.started += 1;
        Ok(self.started)
    }

    /// True when the cap is reached and the sub-center must stop.
    pub fn should_stop(&self) -> bool {
        self.started >= self.cap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_three_allows_three_and_refuses_fourth() {
        let mut run = RunCap::new(3).expect("cap 3 is valid");
        assert_eq!(run.start_line(), Ok(1));
        assert_eq!(run.start_line(), Ok(2));
        assert_eq!(run.start_line(), Ok(3));
        assert_eq!(run.start_line(), Err(CapReached { cap: 3 }));
    }

    #[test]
    fn should_stop_after_third() {
        let mut run = RunCap::new(3).expect("cap 3 is valid");
        run.start_line().ok();
        run.start_line().ok();
        assert!(!run.should_stop());
        run.start_line().ok();
        assert!(run.should_stop());
    }

    #[test]
    fn cap_zero_refused() {
        assert_eq!(RunCap::new(0), Err(ZeroCap));
    }
}
