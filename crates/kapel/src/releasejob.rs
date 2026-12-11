//! The stable release of a version the owner said yes to runs in a thread of the feed, not in the answer (R-081, R-125).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::json;

use kapel_core::core::Core;
use kapel_merge::releasekeep::Kept;
use kapel_merge::version::Version;
use kapel_project::localproject::LocalProject;
use kapel_reqs::releaselog::latest_version_word;
use kapel_runs::local::Limiter;
use kapel_wire::versions::channels_from_journal;
use kapel_word::Verdict;

use crate::recover::program_event;
use crate::wire_versions::{LIMITER_BUSY, answer_kept, stable_kept};

/// The least time between two tries of a release the limiter answered busy.
const RETRY: Duration = Duration::from_secs(30);

/// Records that the release of `version` waits for a run slot, or (`over`) that the wait ended.
fn record_wait(core: &mut Core, project: &str, version: Version, over: bool) {
    let mut event = program_event(project, "release_waits_slot", None);
    event.data = Some(json!({"version": version.to_string(), "over": over}));
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

type Job = Result<Option<Kept>, String>;

/// The running release, and the words already carried out: a word is used once, also when it ended red, but for a
/// release that waits for a run slot: that is tried again, at most every 30 s.
#[derive(Default)]
pub(crate) struct ReleaseJobs {
    running: Option<(Version, String, JoinHandle<Job>)>,
    used: HashSet<String>,
    /// Words whose release met a busy limiter, with the time from which it is tried again.
    retry_at: HashMap<String, Instant>,
}

impl ReleaseJobs {
    /// Applies the answer of a release that ended; starts the release of one published version with an unused
    /// yes and no stable release. Never waits for a release check.
    pub(crate) fn step(&mut self, core: &mut Core, project: &LocalProject, repo: &Path, limiter: &Limiter) {
        if let Some((version, key, thread)) = self.running.take_if(|(_, _, thread)| thread.is_finished()) {
            let kept = thread
                .join()
                .unwrap_or_else(|_| Err("the release job stopped".to_owned()));
            if matches!(&kept, Err(why) if why.starts_with(LIMITER_BUSY)) {
                if self.retry_at.insert(key, Instant::now() + RETRY).is_none() {
                    record_wait(core, &project.name, version, false);
                }
            } else {
                if self.retry_at.remove(&key).is_some() {
                    record_wait(core, &project.name, version, true);
                }
                if let Err(why) = kept.and_then(|kept| answer_kept(core, project, version, kept)) {
                    eprintln!("kapel: version {version} is not released: {why}");
                }
            }
        }
        if self.running.is_some() {
            return;
        }
        let channels = channels_from_journal(core.events_after(0), &project.name).unwrap_or_default();
        let events = core.events_after(0);
        let word =
            |v: &Version| latest_version_word(events, &project.name, *v).filter(|w| w.verdict == Some(Verdict::Yes));
        let due = channels
            .fast
            .iter()
            .filter(|v| !channels.stable.contains(v))
            .find_map(|v| {
                let key = format!("{v}/{}", word(v)?.at_ms);
                let again = self.retry_at.get(&key).is_some_and(|at| *at <= Instant::now());
                (self.used.insert(key.clone()) || again).then_some((*v, key))
            });
        let Some((version, key)) = due else { return };
        let (events, name, repo, limiter) = (events.to_vec(), project.name.clone(), repo.to_owned(), limiter.clone());
        let beside = core.path().parent().unwrap_or(Path::new("")).to_owned();
        let job = move || stable_kept(&events, &beside, &name, &repo, version, &limiter);
        self.running = Some((version, key, std::thread::spawn(job)));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wire_versions::tests::with_system;
    use kapel_wire::versions::publish_version_noted;
    use kapel_wire::word::record_word;
    use kapel_word::{OwnerWord, Subject, WordKind};
    use std::time::{Duration, Instant};

    #[test]
    fn a_yes_releases_in_a_thread_while_the_core_keeps_turning() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("releasejob", "sleeps")?;
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo)?;
        let git = "git init -q -b main && git -c user.name=t -c user.email=t@localhost \
            -c commit.gpgsign=false commit -qm work --allow-empty && git rev-parse HEAD";
        let made = std::process::Command::new("sh")
            .current_dir(&repo)
            .args(["-c", git])
            .output()?;
        let commit = String::from_utf8(made.stdout)?.trim().to_owned();
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        with_system(&mut core, "p", "stable", "#kapel step: release\nsleep 3")?;
        let version = publish_version_noted(&mut core, "p", &commit, &[], &[])?;
        let subject = Subject {
            project: "p".into(),
            target: version.to_string(),
        };
        let yes = Some(Verdict::Yes);
        let word = OwnerWord::new(WordKind::Version, "yes".into(), subject, 1, yes, None, None);
        record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
        let file = "name = 'p'\nmain_branch = 'main'\nplan = 'plan.toml'\nrequirements = 'r.md'\n\
            env_version = '1'\nunits_folder = 'u'\nrequired_systems = ['linux']\n[roles.executor]\nmodel = 'm'\neffort = 'low'\n\
            [roles.reviewer]\nmodel = 'm'\neffort = 'low'\n";
        let project = kapel_project::localproject::parse_project(file)?;
        let (mut jobs, limiter) = (ReleaseJobs::default(), Limiter::default());
        let started = Instant::now();
        jobs.step(&mut core, &project, &repo, &limiter);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(jobs.running.is_some());
        while started.elapsed() < Duration::from_secs(30) && jobs.running.is_some() {
            jobs.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        let stable = channels_from_journal(core.events_after(0), "p").map(|c| c.stable);
        assert_eq!(stable.map_err(|e| format!("{e:?}"))?, [version]);
        Ok(())
    }

    #[test]
    fn a_busy_limiter_makes_the_release_wait_and_try_again() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("releasejob", "busy")?;
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo)?;
        let git = "git init -q -b main && git -c user.name=t -c user.email=t@localhost \
            -c commit.gpgsign=false commit -qm work --allow-empty && git rev-parse HEAD";
        let made = std::process::Command::new("sh")
            .current_dir(&repo)
            .args(["-c", git])
            .output()?;
        let commit = String::from_utf8(made.stdout)?.trim().to_owned();
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        with_system(&mut core, "p", "stable", "#kapel step: release\ntrue")?;
        let version = publish_version_noted(&mut core, "p", &commit, &[], &[])?;
        let subject = Subject {
            project: "p".into(),
            target: version.to_string(),
        };
        let yes = Some(Verdict::Yes);
        let word = OwnerWord::new(WordKind::Version, "yes".into(), subject, 1, yes, None, None);
        record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
        let file = "name = 'p'\nmain_branch = 'main'\nplan = 'plan.toml'\nrequirements = 'r.md'\n\
            env_version = '1'\nunits_folder = 'u'\nrequired_systems = ['linux']\n[roles.executor]\nmodel = 'm'\neffort = 'low'\n\
            [roles.reviewer]\nmodel = 'm'\neffort = 'low'\n";
        let project = kapel_project::localproject::parse_project(file)?;
        let once = format!(
            "[ -e {0} ] && exec \"$@\"; : > {0}; exit 78",
            dir.join("seen").display()
        );
        let prefix = ["bash", "-c", &once, "limiter"].map(str::to_owned).to_vec();
        let (mut jobs, limiter) = (
            ReleaseJobs::default(),
            Limiter {
                prefix,
                ..Limiter::default()
            },
        );
        let waits = |core: &Core| {
            core.events_after(0)
                .iter()
                .filter(|r| r.event().kind == "release_waits_slot")
                .filter(|r| r.event().data.as_ref().is_some_and(|d| d["over"] == false))
                .count()
        };
        let stable = |core: &Core| channels_from_journal(core.events_after(0), "p").map(|c| c.stable);
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) && waits(&core) == 0 {
            jobs.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(waits(&core), 1);
        assert!(stable(&core).map_err(|e| format!("{e:?}"))?.is_empty());
        jobs.retry_at.values_mut().for_each(|at| *at = Instant::now());
        while started.elapsed() < Duration::from_secs(30) && !stable(&core).is_ok_and(|s| s == [version]) {
            jobs.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            (waits(&core), stable(&core).map_err(|e| format!("{e:?}"))?),
            (1, vec![version])
        );
        Ok(())
    }
}
