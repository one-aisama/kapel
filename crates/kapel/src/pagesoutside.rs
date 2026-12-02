//! The sessions started outside Kapel as the pages show them, read from the harness listing (R-009).

use kapel_device::sshchild::{SshRunError, run_bounded};
use kapel_journal::Recorded;
use kapel_sessions::{Registry, SeenSession, outside_sessions, parse_listing};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long one run of the listing may take.
const LIMIT: Duration = Duration::from_secs(5);
/// How long a listing is used before the program runs again.
const KEEP: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Kept {
    /// When the last run ended and what it listed; a failed run lists nothing.
    listing: Option<(Instant, Vec<SeenSession>)>,
    /// The errors already printed.
    said: BTreeSet<String>,
}

/// The listing of the harness on this device.
pub struct OutsideListing {
    claude: PathBuf,
    kept: Mutex<Kept>,
}

fn read(claude: &Path) -> Result<Vec<SeenSession>, String> {
    let mut command = Command::new(claude);
    command.args(["agents", "--json"]);
    let (status, stdout, _) = run_bounded(command, b"", LIMIT).map_err(|error| match error {
        SshRunError::Start(why) => format!("the program did not start: {why}"),
        SshRunError::TimedOut => "the program timed out".to_string(),
        SshRunError::Unreachable(why) => format!("the program gave no result: {why}"),
    })?;
    if !status.success() {
        return Err(format!("the program failed: {status}"));
    }
    parse_listing(&String::from_utf8_lossy(&stdout)).map_err(|error| error.to_string())
}

impl OutsideListing {
    pub fn new(claude: PathBuf) -> OutsideListing {
        OutsideListing {
            claude,
            kept: Mutex::default(),
        }
    }

    /// One line per open session in `folder` or inside it that is not one of Kapel's in `events`.
    pub fn lines(&self, folder: &Path, events: &[Recorded]) -> Vec<String> {
        // Held over the run, so that queries at the same time start one process.
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let Kept { listing, said } = &mut *kept;
        if listing.as_ref().is_some_and(|(at, _)| at.elapsed() >= KEEP) {
            *listing = None;
        }
        let (_, seen) = listing.get_or_insert_with(|| {
            let seen = read(&self.claude).unwrap_or_else(|error| {
                if said.insert(error.clone()) {
                    eprintln!("kapel: the sessions outside Kapel were not listed: {error}");
                }
                Vec::new()
            });
            (Instant::now(), seen)
        });
        outside_sessions(&Registry::from_events(events), seen)
            .into_iter()
            .filter(|session| Path::new(&session.folder).starts_with(folder))
            .map(|session| format!("{} in {}", session.name.unwrap_or(session.kind), session.folder))
            .collect()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use kapel_journal::Journal;
    use kapel_model::Role;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use serde_json::json;
    use std::error::Error;
    use std::fs;

    type R = Result<(), Box<dyn Error>>;

    /// A stand-in harness in its own folder that notes each run and then does `body`.
    fn stand_in(name: &str, body: &str) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pagesoutside-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let (program, runs) = (dir.join("claude"), dir.join("runs"));
        let script = format!("#!/bin/sh\necho \"$*\" >> '{}'\n{body}\n", runs.display());
        // A child writes the program: a file this process wrote may be busy while other tests fork.
        let write = "printf %s \"$1\" > \"$0\" && chmod 755 \"$0\"";
        let status = Command::new("sh")
            .args(["-c", write])
            .arg(&program)
            .arg(script)
            .status()?;
        assert!(status.success());
        drop(fs::remove_file(&runs));
        Ok((program, runs))
    }

    /// The journal of one Kapel session whose harness id is "h-own".
    fn own_events(dir: &Path) -> Result<Vec<Recorded>, Box<dyn Error>> {
        let record = SessionRecord {
            number: "1".into(),
            device: "local".into(),
            folder: "/work/p".into(),
            role: Role::Executor,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: None,
            connection: None,
        };
        let mut init = created_event(&record, "p");
        init.kind = "session_init".into();
        init.data = json!({"harness_session": "h-own"});
        let path = dir.join("journal.jsonl");
        drop(fs::remove_file(&path));
        let mut journal = Journal::open(&path)?;
        let first = journal.append(created_event(&record, "p").into_event(1))?;
        Ok(vec![first, journal.append(init.into_event(2))?])
    }

    #[test]
    fn only_outside_sessions_of_the_folder_are_listed_and_the_listing_is_kept() -> R {
        let listing = r#"[
            {"sessionId":"h-own","cwd":"/work/p","kind":"interactive","startedAt":1,"pid":10},
            {"sessionId":"h-a","cwd":"/work/p","kind":"interactive","startedAt":2,"pid":11,"name":"fix"},
            {"sessionId":"h-b","cwd":"/work/p/sub","kind":"background","startedAt":3,"pid":12},
            {"sessionId":"h-c","cwd":"/work/pq","kind":"interactive","startedAt":4,"pid":13}
        ]"#;
        let (program, runs) = stand_in("listed", &format!("echo '{listing}'"))?;
        let events = own_events(program.parent().ok_or("no folder")?)?;
        let outside = OutsideListing::new(program);
        let expected = ["fix in /work/p", "background in /work/p/sub"];
        assert_eq!(outside.lines(Path::new("/work/p"), &events), expected);
        assert_eq!(outside.lines(Path::new("/work/p"), &events), expected);
        assert_eq!(fs::read_to_string(runs)?, "agents --json\n");
        Ok(())
    }

    #[test]
    fn a_failing_program_gives_nothing() -> R {
        let body = r#"echo '[{"cwd":"/work/p","kind":"interactive","startedAt":1,"pid":10}]'; exit 1"#;
        let (program, runs) = stand_in("failing", body)?;
        let outside = OutsideListing::new(program);
        assert!(outside.lines(Path::new("/work/p"), &[]).is_empty());
        assert_eq!(fs::read_to_string(runs)?, "agents --json\n");
        Ok(())
    }
}
