//! The log of the core on stderr: every line is scrubbed of secret values (R-102).

use std::sync::OnceLock;

use crate::secrets::Secrets;

static SECRETS: OnceLock<Secrets> = OnceLock::new();

/// Keeps the secrets of the process (only the first call counts) and installs a panic hook that
/// writes the panic report through `line`.
pub fn set_secrets(pairs: Vec<(String, String)>) {
    if SECRETS.set(Secrets::new(pairs)).is_ok() {
        std::panic::set_hook(Box::new(|report| line(format_args!("{report}"))));
    }
}

/// The text with secret values replaced by references; unchanged before `set_secrets`.
pub fn scrubbed(text: &str) -> String {
    SECRETS.get().map_or_else(|| text.to_owned(), |s| s.scrub_text(text))
}

/// Writes one scrubbed line of the log to stderr.
pub fn line(args: std::fmt::Arguments<'_>) {
    std::eprintln!("{}", scrubbed(&args.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The global and the panic hook are process-wide, so they are set in a child test process,
    /// which also lets the parent read what reached stderr.
    #[test]
    fn line_and_panic_report_are_scrubbed_after_set_secrets() {
        const CHILD: &str = "KAPEL_CORELOG_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            line(format_args!("before {}", "hunter2"));
            set_secrets(vec![("token".into(), "hunter2".into())]);
            set_secrets(vec![("late".into(), "after".into())]);
            line(format_args!("after {}", "hunter2"));
            assert_eq!(scrubbed("is hunter2"), "is secret:token");
            assert!(std::panic::catch_unwind(|| panic!("boom hunter2")).is_err());
            return;
        }
        let name = "corelog::tests::line_and_panic_report_are_scrubbed_after_set_secrets";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{log}");
        assert!(log.contains("before hunter2"), "{log}");
        assert!(log.contains("after secret:token"), "{log}");
        assert!(log.contains("boom secret:token"), "{log}");
        assert_eq!(log.matches("hunter2").count(), 1, "{log}");
    }
}
