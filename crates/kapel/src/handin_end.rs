//! The ended turns whose hand-in is being read from a remote device, off the core's turn (R-010, R-058, R-064).

use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_metrics::kind;
use kapel_runs::run::RunId;
use kapel_wire::linestart::open_run;
use kapel_wire::unitclone::HandInRead;
use serde_json::Value;

use crate::handinjobs::HandInJobs;
use crate::host::Tag;

/// What a read of a hand-in gives.
pub type Read = Result<HandInRead, String>;

/// An ended turn of a session, kept while its hand-in is read.
#[derive(Clone)]
pub struct EndedTurn {
    pub tag: Tag,
    pub text: String,
    pub is_error: bool,
    /// Why the session closed, when it did while the read was pending.
    pub closed: Option<Option<String>>,
    /// The open run of the unit when the read was asked for.
    run: Option<RunId>,
}

impl EndedTurn {
    pub fn new(tag: &Tag, text: &str, is_error: bool) -> Self {
        let (tag, text) = (tag.clone(), text.to_owned());
        Self {
            tag,
            text,
            is_error,
            closed: None,
            run: None,
        }
    }

    /// Whether the run of the turn was returned meanwhile, as one lost with its device (R-063, R-064).
    pub fn lost(&self, events: &[Recorded]) -> bool {
        let Some(run) = self.run else { return false };
        (events.iter().map(Recorded::event))
            .filter(|e| e.kind == kind::RUN_RETURNED)
            .any(|e| e.data.as_ref().and_then(|data| data.get("run").and_then(Value::as_u64)) == Some(run.0))
    }
}

/// The pending reads and the turns they belong to, in order of asking.
#[derive(Default)]
pub struct HandInEnds {
    jobs: HandInJobs,
    turns: Vec<EndedTurn>,
}

impl HandInEnds {
    /// Queues the read of the turn's hand-in by the session's device.
    pub fn ask(&mut self, core: &Core, project: &str, mut turn: EndedTurn, job: Box<dyn FnOnce() -> Read + Send>) {
        turn.run = open_run(core.events_after(0), project, &turn.tag.unit).map(|(run, _)| run);
        self.jobs.ask(&turn.tag.record.number, &turn.tag.record.device, job);
        self.turns.push(turn);
    }

    /// Notes that the session closed; false when no read of it is pending.
    pub fn closed(&mut self, number: &str, why: &Option<String>) -> bool {
        for turn in self.turns.iter_mut().filter(|turn| turn.tag.record.number == number) {
            turn.closed = Some(why.clone());
        }
        self.jobs.reading(number)
    }

    /// The turns whose reads ended, each with what was read; does not block.
    pub fn finished(&mut self) -> Vec<(EndedTurn, Read)> {
        let mut done = Vec::new();
        for (number, read) in self.jobs.finished() {
            if let Some(at) = self.turns.iter().position(|turn| turn.tag.record.number == number) {
                done.push((self.turns.remove(at), read));
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self, Sender};
    use std::time::{Duration, Instant};

    // Unix only, here and below: the ssh stand-in of `Fixture` and `LOCAL_SH` runs real shell commands.
    #[cfg(unix)]
    use std::sync::Arc;

    use crate::recover::program_event;
    use kapel_runs::run::RunId;
    #[cfg(unix)]
    use kapel_wire::buildloop::Signal;
    use kapel_wire::runevents::{record_run_queued, record_run_started};
    use serde_json::json;

    use super::*;
    use crate::sessiontask::tests::launching;
    use crate::testdir::TestDir;
    #[cfg(unix)]
    use crate::{
        drive::Feed,
        feed::{FeedParts, LocalFeed},
        host::{Host, Seen},
        lostline::broken_connection,
        remoteclone::tests::{Fixture, LOCAL_SH},
        remoteclone::{core_git, create},
    };

    type R = Result<(), Box<dyn std::error::Error>>;
    type Asked = (TestDir, Core, HandInEnds, Sender<Read>);

    /// The time limit of every wait here, in the test and inside its jobs.
    const LIMIT: Duration = Duration::from_secs(10);

    /// A fresh journal and the turn of session 7, asked with a read that waits for what the sender gives.
    fn asked(name: &str) -> Result<Asked, Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-handin-end", name)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        record_run_queued(&mut core, "p", RunId(1), "U-001")?;
        record_run_started(&mut core, "p", RunId(1), "U-001", "device-a")?;
        let (release, wait) = mpsc::channel();
        let job = move || wait.recv_timeout(LIMIT).unwrap_or_else(|error| Err(error.to_string()));
        let mut ends = HandInEnds::default();
        let turn = EndedTurn::new(&launching("sh")?.tag, "done", true);
        ends.ask(&core, "p", turn, Box::new(job));
        Ok((dir, core, ends, release))
    }

    fn collect(ends: &mut HandInEnds) -> Vec<(EndedTurn, Read)> {
        let deadline = Instant::now() + LIMIT;
        let mut done = ends.finished();
        while done.is_empty() && Instant::now() < deadline {
            std::thread::yield_now();
            done = ends.finished();
        }
        done
    }

    #[test]
    fn a_turn_comes_back_with_its_read_and_a_close_during_the_read_is_noted() -> R {
        let (_dir, _core, mut ends, release) = asked("close")?;
        assert!(ends.finished().is_empty());
        let why = Some("gone".to_owned());
        assert!(!ends.closed("8", &None));
        assert!(ends.closed("7", &why));
        release.send(Ok(HandInRead::Dirty))?;
        let done = collect(&mut ends);
        let [(turn, read)] = done.as_slice() else {
            return Err("one turn was expected".into());
        };
        assert_eq!(
            (turn.tag.unit.as_str(), turn.text.as_str(), turn.is_error),
            ("U-001", "done", true)
        );
        assert_eq!((&turn.closed, read), (&Some(why), &Ok(HandInRead::Dirty)));
        assert!(!ends.closed("7", &None));
        Ok(())
    }

    #[test]
    fn a_turn_whose_run_was_returned_reads_as_lost() -> R {
        let (_dir, mut core, mut ends, release) = asked("lost")?;
        release.send(Ok(HandInRead::NoCommit))?;
        let done = collect(&mut ends);
        let [(turn, _)] = done.as_slice() else {
            return Err("one turn was expected".into());
        };
        assert!(turn.closed.is_none() && !turn.lost(core.events_after(0)));
        let mut returned = program_event("", kind::RUN_RETURNED, None);
        returned.data = Some(json!({"run": 1}));
        core.record(returned)?;
        assert!(turn.lost(core.events_after(0)));
        Ok(())
    }

    #[cfg(unix)]
    /// A feed whose session 7, working on run 1, has ended its turn while the read of its hand-in is held back by the stand-in.
    struct Held {
        fixture: Fixture,
        feed: LocalFeed,
        core: Core,
        host: Arc<Host>,
        /// The head of the unit folder: a new commit only when one was asked for.
        tip: String,
    }

    #[cfg(unix)]
    impl Held {
        /// Lets the read go on and polls the feed until `done`; gives the signals.
        fn release(&mut self, done: impl Fn(&Core, &[Signal]) -> bool) -> Result<Vec<Signal>, std::io::Error> {
            std::fs::write(self.fixture.0.join("ssh.go"), "")?;
            let deadline = Instant::now() + LIMIT;
            let mut given = Vec::new();
            while !done(&self.core, &given) && Instant::now() < deadline {
                given.extend(self.feed.signals(&mut self.core));
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(given)
        }

        /// Closes session 7 and polls the feed until the pending read has noted it.
        fn close(&mut self) {
            self.host.close("7");
            let deadline = Instant::now() + LIMIT;
            while self.feed.handins.turns.iter().all(|turn| turn.closed.is_none()) && Instant::now() < deadline {
                assert!(self.feed.signals(&mut self.core).is_empty());
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(self.feed.handins.turns.iter().any(|turn| turn.closed.is_some()));
            assert!(!seen(&self.core, "session_dropped"));
        }
    }

    #[cfg(unix)]
    fn seen(core: &Core, kind: &str) -> bool {
        core.events_after(0).iter().any(|r| r.event().kind == kind)
    }

    #[cfg(unix)]
    fn held(name: &str, committed: bool) -> Result<Held, Box<dyn std::error::Error>> {
        // The stand-in answers only after it is released, or after a minute.
        let blocked =
            format!(r#"n=0; while [ ! -e "$0.go" ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n+1)); done; {LOCAL_SH}"#);
        let fixture = Fixture::new(name, &blocked);
        let (repo, base) = (fixture.0.join("repo"), fixture.commit());
        let (units, go) = (fixture.0.join("units"), fixture.0.join("ssh.go"));
        std::fs::create_dir(&units)?;
        std::fs::write(units.join("U-001.base"), &base)?;
        std::fs::write(&go, "")?;
        let remote = Arc::new(fixture.remote());
        create(&remote, &repo, "U-001", &base)?;
        let folder = remote.folder("U-001");
        let commit = [
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "work",
        ];
        let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
        if committed {
            core_git(folder.as_ref(), &[&identity[..], &commit[..]].concat())?;
        }
        let tip = String::from_utf8(core_git(folder.as_ref(), &["rev-parse", "HEAD"])?)?;
        std::fs::remove_file(&go)?;
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let host = Arc::new(Host::new()?);
        let mut feed = LocalFeed::new(FeedParts {
            repo,
            units,
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::clone(&host),
            limiter: toml::from_str("")?,
            assumed: None,
        })
        .with_remote(remote);
        let mut core = Core::open(&fixture.0.join("journal.jsonl"))?;
        record_run_queued(&mut core, "demo", RunId(1), "U-001")?;
        record_run_started(&mut core, "demo", RunId(1), "U-001", "device-a")?;
        host.launch(launching("sh")?)?;
        let deadline = Instant::now() + LIMIT;
        while !seen(&core, "session_result") && Instant::now() < deadline {
            assert!(feed.signals(&mut core).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(seen(&core, "session_result"));
        assert!(feed.signals(&mut core).is_empty());
        let tip = tip.trim().to_owned();
        Ok(Held {
            fixture,
            feed,
            core,
            host,
            tip,
        })
    }

    #[cfg(unix)]
    fn handed_in(commit: String) -> Signal {
        let (session, unit) = ("7".to_owned(), "U-001".to_owned());
        Signal::HandedIn { session, unit, commit }
    }

    #[cfg(unix)]
    #[test]
    fn signals_returns_while_a_remote_hand_in_is_read_and_gives_it_afterwards() -> R {
        let mut held = held("handin-end", true)?;
        let given = held.release(|_, given| !given.is_empty())?;
        assert_eq!(given.first(), Some(&handed_in(held.tip.clone())));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_session_closed_during_the_read_still_hands_in_its_commit() -> R {
        let mut held = held("handin-closed", true)?;
        held.close();
        let given = held.release(|_, given| !given.is_empty())?;
        assert_eq!(given.first(), Some(&handed_in(held.tip.clone())));
        assert!(!seen(&held.core, "session_dropped"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_session_closed_during_a_read_without_a_commit_ends_as_a_broken_connection() -> R {
        let mut held = held("handin-cut", false)?;
        held.close();
        let given = held.release(|core, _| seen(core, "session_dropped"))?;
        assert!(given.is_empty(), "{given:?}");
        assert!(seen(&held.core, "session_dropped") && seen(&held.core, kind::RUN_RETURNED));
        assert!(!seen(&held.core, "executor_nudged"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_read_whose_run_was_lost_meanwhile_only_closes_the_session() -> R {
        let mut held = held("handin-lost", true)?;
        assert!(broken_connection(&mut held.core, "demo", "U-001", "device-a")?);
        // The unit has no running status, so the lost lines leave the session to the end of its read.
        assert!(held.feed.signals(&mut held.core).is_empty());
        assert!(!held.feed.handins.turns.is_empty() && !held.feed.finished.contains("7"));
        std::fs::write(held.fixture.0.join("ssh.go"), "")?;
        let deadline = Instant::now() + LIMIT;
        while !held.feed.finished.contains("7") && Instant::now() < deadline {
            let given = held.feed.signals(&mut held.core);
            assert!(given.is_empty(), "{given:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(held.feed.finished.contains("7") && held.feed.handins.turns.is_empty());
        // The feed is not polled meanwhile, so the end of the session is still there to be drained.
        let deadline = Instant::now() + LIMIT;
        let mut closed = false;
        while !closed && Instant::now() < deadline {
            closed = (held.host.drain().iter()).any(|event| matches!(event.seen, Seen::Closed(_)));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(closed);
        assert!(held.feed.signals(&mut held.core).is_empty());
        assert!(!seen(&held.core, "executor_nudged") && !seen(&held.core, "executor_gave_up"));
        Ok(())
    }
}
