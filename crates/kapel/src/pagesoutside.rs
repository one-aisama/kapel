//! The sessions started outside Kapel as the pages show them, read from the harness listing (R-009).

use kapel_device::sshchild::{SshRunError, run_bounded};
use kapel_device::{SshDevice, linux_script, run};
use kapel_sessions::{OutsideSession, Registry, SeenSession, outside_sessions, parse_listing};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long one run of the listing may take.
const LIMIT: Duration = Duration::from_secs(5);
/// How long a listing is used before the program runs again.
const KEEP: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Kept {
    /// Per ssh device id, empty for this device: when the last run ended and what it listed;
    /// a failed run lists nothing.
    listings: BTreeMap<String, (Instant, Vec<SeenSession>)>,
    /// The errors already printed.
    said: BTreeSet<String>,
}

/// The listings of the harness on this device and on ssh devices.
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

/// The listing run on `device`. No error holds what ssh or the device printed.
fn read_far(device: &SshDevice, windows: bool) -> Result<Vec<SeenSession>, String> {
    let plain = "claude agents --json";
    let command = if windows {
        plain.to_string()
    } else {
        linux_script(&format!("exec {plain}"))
    };
    let listed = run(&device.target, &command, b"", LIMIT)
        .map_err(|error| match error {
            SshRunError::Unreachable(_) => "it is unreachable".to_string(),
            other => other.to_string(),
        })
        .and_then(|output| match output.code {
            0 => parse_listing(&String::from_utf8_lossy(&output.stdout))
                .map_err(|_| "the listing was not readable".to_string()),
            code => Err(format!("exit code {code} on the device")),
        });
    listed.map_err(|why| format!("on the device {}: {why}", device.id.as_str()))
}

/// The parts of a path written with either slash.
fn parts(path: &str) -> Vec<&str> {
    path.split(['/', '\\']).filter(|part| !part.is_empty()).collect()
}

fn line(session: OutsideSession) -> String {
    format!("{} in {}", session.name.unwrap_or(session.kind), session.folder)
}

impl OutsideListing {
    pub fn new(claude: PathBuf) -> OutsideListing {
        OutsideListing {
            claude,
            kept: Mutex::default(),
        }
    }

    /// The open sessions of the listing kept for `key` that are not Kapel's in `registry`.
    fn open(
        &self,
        key: &str,
        registry: &Registry,
        read: impl FnOnce() -> Result<Vec<SeenSession>, String>,
    ) -> Vec<OutsideSession> {
        // Held over the run, so that queries at the same time start one process.
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let Kept { listings, said } = &mut *kept;
        if listings.get(key).is_some_and(|(at, _)| at.elapsed() >= KEEP) {
            listings.remove(key);
        }
        let (_, seen) = listings.entry(key.to_string()).or_insert_with(|| {
            let seen = read().unwrap_or_else(|error| {
                if said.insert(error.clone()) {
                    eprintln!("kapel: the sessions outside Kapel were not listed: {error}");
                }
                Vec::new()
            });
            (Instant::now(), seen)
        });
        outside_sessions(registry, seen)
    }

    /// One line per open session in `folder` or inside it that is not one of Kapel's in `registry`.
    pub fn lines(&self, folder: &Path, registry: &Registry) -> Vec<String> {
        self.open("", registry, || read(&self.claude))
            .into_iter()
            .filter(|session| Path::new(&session.folder).starts_with(folder))
            .map(line)
            .collect()
    }

    /// The same for `folder` on the ssh `device`; each line ends with the device id.
    pub fn far_lines(&self, device: &SshDevice, windows: bool, folder: &str, registry: &Registry) -> Vec<String> {
        let id = device.id.as_str();
        let wanted = parts(folder);
        self.open(id, registry, || read_far(device, windows))
            .into_iter()
            .filter(|session| parts(&session.folder).starts_with(&wanted))
            .map(|session| format!("{} on {id}", line(session)))
            .collect()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::pageslive::HostLive;
    use crate::wire_register::register_event;
    use kapel_device::{DeviceId, parse_ssh_devices};
    use kapel_journal::{Journal, Recorded, Who, read_all};
    use kapel_model::Role;
    use kapel_pages::live::Live;
    use kapel_project::card::ProjectKind;
    use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use kapel_wire::device::device_event;
    use serde_json::json;
    use std::error::Error;
    use std::fs;

    use kapel_model::testdir::TestDir;

    type R = Result<(), Box<dyn Error>>;

    /// A stand-in harness in its own folder that notes each run and then does `body`.
    fn stand_in(name: &str, body: &str) -> Result<(TestDir, PathBuf, PathBuf), Box<dyn Error>> {
        let dir = TestDir::new(&format!("pagesoutside-{name}"))?;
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
        Ok((dir, program, runs))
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
        let (_program_dir, program, runs) = stand_in("listed", &format!("echo '{listing}'"))?;
        let own = Registry::from_events(&own_events(program.parent().ok_or("no folder")?)?);
        let outside = OutsideListing::new(program);
        let expected = ["fix in /work/p", "background in /work/p/sub"];
        assert_eq!(outside.lines(Path::new("/work/p"), &own), expected);
        assert_eq!(outside.lines(Path::new("/work/p"), &own), expected);
        assert_eq!(fs::read_to_string(runs)?, "agents --json\n");
        Ok(())
    }

    #[test]
    fn a_failing_program_gives_nothing() -> R {
        let body = r#"echo '[{"cwd":"/work/p","kind":"interactive","startedAt":1,"pid":10}]'; exit 1"#;
        let (_program_dir, program, runs) = stand_in("failing", body)?;
        let outside = OutsideListing::new(program);
        assert!(outside.lines(Path::new("/work/p"), &Registry::default()).is_empty());
        assert_eq!(fs::read_to_string(runs)?, "agents --json\n");
        Ok(())
    }

    #[test]
    fn a_listing_is_reused_while_younger_than_30_s_and_then_read_again() -> R {
        let outside = OutsideListing::new(PathBuf::new());
        let mut runs = 0;
        // The kept listing is dated back instead of waiting.
        for (age, expected) in [(0, 1), (29, 1), (30, 2)] {
            if let Some((at, _)) = outside.kept.lock().map_err(|_| "poisoned")?.listings.get_mut("") {
                *at = Instant::now().checked_sub(Duration::from_secs(age)).ok_or("clock")?;
            }
            outside.open("", &Registry::default(), || {
                runs += 1;
                Ok(Vec::new())
            });
            assert_eq!(runs, expected, "at the age of {age} s");
        }
        Ok(())
    }

    /// The journal of project "p" with a folder on three ssh devices, "win" with a windows card.
    fn far_events(dir: &Path) -> Result<Vec<Recorded>, Box<dyn Error>> {
        let who = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let (_, registered) = register_event(&[], "p", ProjectKind::New, who.clone())?.ok_or("registered")?;
        let on = |device: &str, folder: &str| DeviceFolder {
            device: device.into(),
            folder: folder.into(),
        };
        let folders = ProjectFolders {
            primary: on("far", "/work/p/"),
            others: vec![on("win", "C:/work/p"), on("lost", "/work/p")],
        };
        let card = json!({"os": "windows", "os_version": "1", "memory_mib": 1, "cores": 1, "cpu_model": "c",
            "programs": {}, "env_version": "1", "projects": ["p"], "kind": "own"});
        let win = DeviceId::new("win").map_err(|why| format!("{why:?}"))?;
        let path = dir.join("far.jsonl");
        drop(fs::remove_file(&path));
        let mut journal = Journal::open(&path)?;
        journal.append(registered)?;
        journal.append(folders_event("p", who, &folders).map_err(|why| format!("{why:?}"))?)?;
        journal.append(device_event("device_added", &win, card))?;
        Ok(read_all(&path)?.events)
    }

    #[test]
    fn sessions_of_ssh_devices_end_with_the_device_and_an_unreachable_one_gives_nothing() -> R {
        let listing = r#"[
            {"cwd":"/work/p/sub","kind":"interactive","startedAt":1,"pid":10,"name":"fix"},
            {"cwd":"C:\\work\\p","kind":"background","startedAt":2,"pid":11},
            {"cwd":"/work/pq","kind":"interactive","startedAt":3,"pid":12}
        ]"#;
        let (_claude_dir, claude, runs) = stand_in("farclaude", &format!("cat <<'EOF'\n{listing}\nEOF"))?;
        let home = claude.parent().ok_or("no folder")?.display().to_string();
        let body = format!(
            "for last; do :; done\ncase \"$*\" in *@gone*) echo \"$*\" >&2; exit 255 ;; esac\n\
             HOME='{home}' PATH='{home}':\"$PATH\" exec sh -c \"$last\""
        );
        let (_ssh_dir, ssh, calls) = stand_in("farssh", &body)?;
        let table = |(id, address): (&str, &str)| {
            format!(
                "[[ssh_device]]\nid = '{id}'\nuser = 'someone'\naddress = '{address}'\nkey = '/test-key'\n\
                 root = '/work'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
                ssh.display()
            )
        };
        let config = [("far", "host"), ("win", "other"), ("lost", "gone")].map(table);
        let devices = parse_ssh_devices(&config.concat())?;
        let events = far_events(Path::new(&home))?;
        let mut live = HostLive::new(std::sync::Arc::new(Host::new()?))
            .with_ssh_devices(devices)
            .with_outside(claude);
        let expected = ["fix in /work/p/sub on far", "background in C:\\work\\p on win"];
        assert_eq!(live.outside(&events, "p"), expected);
        assert_eq!(live.outside(&events, "p"), expected);
        assert_eq!(fs::read_to_string(runs)?, "agents --json\n".repeat(2));
        let calls = fs::read_to_string(calls)?;
        assert_eq!(calls.lines().count(), 3);
        assert!(calls.contains("@host sh -c ") && calls.contains("@other claude agents --json\n"));
        Ok(())
    }
}
