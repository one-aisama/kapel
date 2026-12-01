//! The top line of `kapel status` that shows a journal write failure (R-103).

/// The line for the core's journal fault: `journal write failure: <message>`; none while the journal is healthy.
pub fn fault_line(fault: Option<&str>) -> Option<String> {
    fault.map(|message| format!("journal write failure: {message}"))
}

#[cfg(test)]
mod tests {
    use super::fault_line;

    #[test]
    fn a_healthy_journal_has_no_line() {
        assert_eq!(fault_line(None), None);
    }

    #[test]
    fn a_fault_becomes_the_failure_line() {
        assert_eq!(
            fault_line(Some("disk full")),
            Some("journal write failure: disk full".to_string())
        );
    }
}
