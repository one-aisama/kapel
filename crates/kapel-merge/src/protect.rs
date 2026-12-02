//! Main branch protection: the decision that refuses a direct write to the main branch (R-077).

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    Queue,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateKind {
    Advance,
    Force,
    Delete,
    Create,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefUpdate {
    pub reference: String,
    pub kind: UpdateKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectWriteRefused {
    pub branch: String,
}

impl fmt::Display for DirectWriteRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "direct write to the main branch '{}' is refused: merging goes through the Kapel queue",
            self.branch
        )
    }
}

impl std::error::Error for DirectWriteRefused {}

pub(crate) fn short_name(reference: &str) -> &str {
    reference
        .strip_prefix("refs/heads/")
        .or_else(|| reference.strip_prefix("heads/"))
        .unwrap_or(reference)
}

/// Only the queue may write the main branch, and only by advancing it; other branches are free.
pub fn check_update(main_branch: &str, writer: Writer, update: &RefUpdate) -> Result<(), DirectWriteRefused> {
    let main = short_name(main_branch);
    if short_name(&update.reference) != main {
        return Ok(());
    }
    match (writer, update.kind) {
        (Writer::Queue, UpdateKind::Advance) => Ok(()),
        _ => Err(DirectWriteRefused {
            branch: main.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [UpdateKind; 4] = [
        UpdateKind::Advance,
        UpdateKind::Force,
        UpdateKind::Delete,
        UpdateKind::Create,
    ];

    fn check(main: &str, writer: Writer, reference: &str, kind: UpdateKind) -> Result<(), DirectWriteRefused> {
        let update = RefUpdate {
            reference: reference.to_string(),
            kind,
        };
        check_update(main, writer, &update)
    }

    fn refused() -> Result<(), DirectWriteRefused> {
        Err(DirectWriteRefused {
            branch: "main".to_string(),
        })
    }

    #[test]
    fn agent_is_refused_every_update_of_main() {
        for kind in KINDS {
            assert_eq!(check("main", Writer::Agent, "main", kind), refused());
        }
    }

    #[test]
    fn queue_may_only_advance_main() {
        for kind in KINDS {
            let want = if kind == UpdateKind::Advance { Ok(()) } else { refused() };
            assert_eq!(check("main", Writer::Queue, "main", kind), want);
        }
    }

    #[test]
    fn short_and_full_names_match() {
        for main in ["main", "heads/main", "refs/heads/main"] {
            for reference in ["main", "heads/main", "refs/heads/main"] {
                for kind in KINDS {
                    assert_eq!(
                        check(main, Writer::Agent, reference, kind),
                        refused(),
                        "{main} {reference}"
                    );
                }
            }
        }
    }

    #[test]
    fn other_references_are_not_restricted() {
        let others = [
            "main-2",
            "feature/main",
            "refs/heads/main-2",
            "refs/heads/feature/main",
            "old-main",
            "refs/tags/main",
            "feature/heads/main",
            "heads/main-2",
        ];
        for reference in others {
            for writer in [Writer::Queue, Writer::Agent] {
                for kind in KINDS {
                    assert_eq!(check("main", writer, reference, kind), Ok(()), "{reference}");
                }
            }
        }
    }

    #[test]
    fn error_names_branch_and_queue() {
        let text = check("refs/heads/main", Writer::Agent, "main", UpdateKind::Force).map_err(|e| e.to_string());
        let want = "direct write to the main branch 'main' is refused: merging goes through the Kapel queue";
        assert_eq!(text, Err(want.to_string()));
    }
}
