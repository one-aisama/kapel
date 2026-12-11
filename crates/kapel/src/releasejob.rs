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

use crate::quiet::Quiet;
use crate::recover::program_event;
use crate::wire_versions::{LIMITER_BUSY, answer_kept, release_red, stable_kept};

/// The least time between two tries of a release the limiter answered busy.
const RETRY: Duration = Duration::from_secs(30);

/// A retried release still running after this time has its slot: a busy limiter answers quickly.
const OVER_AFTER: Duration = Duration::from_secs(5);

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
    pub(crate) running: Option<(Version, String, JoinHandle<Job>)>,
    used: HashSet<String>,
    /// Words whose release met a busy limiter, with the time from which it is tried again.
    retry_at: HashMap<String, Instant>,
    /// When the running release was started.
    since: Option<Instant>,
    /// Replaces `OVER_AFTER` in a test.
    over_after: Option<Duration>,
    /// The journal state of the last fold: a quiet journal has no new version or word to carry out.
    quiet: Quiet,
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
                let red = matches!(&kept, Err(why) if release_red(core, &project.name, version, &key, why));
                if !red && let Err(why) = kept.and_then(|kept| answer_kept(core, project, version, kept)) {
                    eprintln!("kapel: version {version} is not released: {why}");
                }
            }
        }
        if let Some((version, key, _)) = &self.running {
            let after = self.over_after.unwrap_or(OVER_AFTER);
            // The word stops waiting here; a busy answer after this records the wait again.
            if self.since.is_some_and(|at| at.elapsed() >= after) && self.retry_at.remove(key).is_some() {
                record_wait(core, &project.name, *version, true);
            }
            return;
        }
        // A waiting release is tried again by the clock; otherwise a journal that did not grow has nothing new.
        if self.retry_at.is_empty() && !self.quiet.due(core, 0, Duration::MAX) {
            return;
        }
        let channels = channels_from_journal(core.events_after(0), &project.name).unwrap_or_default();
        let events = core.events_after(0);
        // A yes counts as used when a release or decline of the version follows it (as `unused_word` in the wire).
        let word = |v: &Version| {
            let target = v.to_string();
            let ended = events.iter().rposition(|r| {
                let e = r.event();
                (e.kind == "version_released" || e.kind == "version_declined")
                    && e.project == project.name
                    && e.data.as_ref().and_then(|d| d.get("version")).and_then(|x| x.as_str()) == Some(&target)
            });
            let unused = &events[ended.map_or(0, |at| at + 1)..];
            latest_version_word(unused, &project.name, *v).filter(|w| w.verdict == Some(Verdict::Yes))
        };
        let due = channels
            .fast
            .iter()
            .filter(|v| !channels.stable.contains(v))
            .find_map(|v| {
                let key = format!("{v}/{}", word(v)?.at_ms);
                // A red outcome of this word is in the journal: the word is spent, also after a restart.
                let item = format!("release/{}/{key}", project.name);
                let red = events.iter().any(|r| {
                    let e = r.event();
                    e.kind == "inbox_item_added"
                        && e.data.as_ref().and_then(|d| d.get("id")).and_then(|x| x.as_str()) == Some(&item)
                });
                if red {
                    return None;
                }
                let again = self.retry_at.get(&key).is_some_and(|at| *at <= Instant::now());
                (self.used.insert(key.clone()) || again).then_some((*v, key))
            });
        self.quiet.done(core, 0);
        let Some((version, key)) = due else { return };
        let (events, name, repo, limiter) = (events.to_vec(), project.name.clone(), repo.to_owned(), limiter.clone());
        let beside = core.path().parent().unwrap_or(Path::new("")).to_owned();
        let job = move || stable_kept(&events, &beside, &name, &repo, version, &limiter);
        self.since = Some(Instant::now());
        self.running = Some((version, key, std::thread::spawn(job)));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wire_versions::{answer_version, tests::with_system};
    use kapel_wire::centercase::open_cases;
    use kapel_wire::inbox::{record_item, waiting_from_events};
    use kapel_wire::versions::publish_version_noted;
    use kapel_wire::word::record_word;
    use kapel_word::{InboxItem, InboxKind};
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
    fn a_quiet_journal_is_not_folded_and_a_new_event_folds_it() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("releasejob", "quiet")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        with_system(&mut core, "p", "stable", "#kapel step: release\ntrue")?;
        let version = publish_version_noted(&mut core, "p", "abc", &[], &[])?;
        let subject = Subject {
            project: "p".into(),
            target: version.to_string(),
        };
        let word = OwnerWord::new(
            WordKind::Version,
            "yes".into(),
            subject,
            1,
            Some(Verdict::Yes),
            None,
            None,
        );
        record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
        let file = "name = 'p'\nmain_branch = 'main'\nplan = 'plan.toml'\nrequirements = 'r.md'\n\
            env_version = '1'\nunits_folder = 'u'\nrequired_systems = ['linux']\n[roles.executor]\nmodel = 'm'\neffort = 'low'\n\
            [roles.reviewer]\nmodel = 'm'\neffort = 'low'\n";
        let project = kapel_project::localproject::parse_project(file)?;
        let (mut jobs, limiter, repo) = (ReleaseJobs::default(), Limiter::default(), dir.join("repo"));
        jobs.quiet.done(&core, 0);
        jobs.step(&mut core, &project, &repo, &limiter);
        assert!(jobs.running.is_none());
        core.record_owner_command("go", &json!({}))?;
        jobs.step(&mut core, &project, &repo, &limiter);
        assert!(jobs.running.is_some());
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
        let twice = format!(
            "[ -e {0}2 ] && exec \"$@\"; [ -e {0} ] && : > {0}2; : > {0}; exit 78",
            dir.join("seen").display()
        );
        let prefix = ["bash", "-c", &twice, "limiter"].map(str::to_owned).to_vec();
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
                .filter_map(|r| r.event().data.as_ref().map(|d| d["over"] == true))
                .collect::<Vec<_>>()
        };
        let stable = |core: &Core| channels_from_journal(core.events_after(0), "p").map(|c| c.stable);
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(30) && waits(&core).is_empty() {
            jobs.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        jobs.retry_at.values_mut().for_each(|at| *at = Instant::now());
        jobs.step(&mut core, &project, &repo, &limiter);
        while started.elapsed() < Duration::from_secs(30) && jobs.running.is_some() {
            jobs.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(dir.join("seen2").exists());
        assert_eq!(waits(&core), [false]);
        // The third try gets a slot: the wait is over while its slow check runs.
        jobs.over_after = Some(Duration::from_millis(200));
        jobs.retry_at.values_mut().for_each(|at| *at = Instant::now());
        jobs.step(&mut core, &project, &repo, &limiter);
        while started.elapsed() < Duration::from_secs(30) && waits(&core).len() == 1 {
            std::thread::sleep(Duration::from_millis(50));
            jobs.step(&mut core, &project, &repo, &limiter);
        }
        assert!(jobs.running.is_some());
        while started.elapsed() < Duration::from_secs(30) && jobs.running.is_some() {
            jobs.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(waits(&core), [false, true]);
        assert_eq!(stable(&core).map_err(|e| format!("{e:?}"))?, [version]);
        Ok(())
    }

    #[test]
    fn a_red_release_check_tells_the_owner_and_both_answers_work() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("releasejob", "red")?;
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
        with_system(
            &mut core,
            "p",
            "stable",
            "#kapel step: release
echo boom; exit 1",
        )?;
        let version = publish_version_noted(&mut core, "p", &commit, &[], &[])?;
        let subject = Subject {
            project: "p".into(),
            target: version.to_string(),
        };
        let say = |core: &mut Core, at, verdict, reason: Option<&str>| -> Result<(), Box<dyn std::error::Error>> {
            let reason = reason.map(str::to_owned);
            let word = OwnerWord::new(
                WordKind::Version,
                "w".into(),
                subject.clone(),
                at,
                Some(verdict),
                reason,
                None,
            );
            Ok(record_word(core, &word.map_err(|e| format!("{e:?}"))?)?)
        };
        let file = "name = 'p'\nmain_branch = 'main'\nplan = 'plan.toml'\nrequirements = 'r.md'\n\
            env_version = '1'\nunits_folder = 'u'\nrequired_systems = ['linux']\n[roles.executor]\nmodel = 'm'\neffort = 'low'\n\
            [roles.reviewer]\nmodel = 'm'\neffort = 'low'\n";
        let project = kapel_project::localproject::parse_project(file)?;
        let (mut jobs, limiter) = (ReleaseJobs::default(), Limiter::default());
        let items = |core: &Core| {
            let waiting = waiting_from_events(core.events_after(0));
            waiting
                .into_iter()
                .filter(|w| w.id.starts_with("release/p/"))
                .collect::<Vec<_>>()
        };
        let stable = |core: &Core| channels_from_journal(core.events_after(0), "p").map(|c| c.stable);
        let mut pump = |core: &mut Core, done: &dyn Fn(&Core) -> bool| {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(30) && !done(core) {
                jobs.step(core, &project, &repo, &limiter);
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        say(&mut core, 1, Verdict::Yes, None)?;
        pump(&mut core, &|core| !items(core).is_empty());
        let waiting = items(&core);
        let title = format!("Release check pack failed for {version}: boom\n");
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].title.starts_with(&title), "{}", waiting[0].title);
        assert_eq!(waiting[0].kind, "version_release");
        assert!(stable(&core).map_err(|e| format!("{e:?}"))?.is_empty());
        let plan =
            kapel_plan::parse_plan("wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let cases = open_cases(core.events_after(0), "p", &plan.map_err(|e| format!("{e:?}"))?);
        let case = cases.iter().find(|c| c.kind.name() == "declined_version");
        assert_eq!(case.map(|c| c.unit.clone()), Some(format!("version:{version}")));
        // The no declines the version; the yes after it tries again: the word is unused again, the check runs anew.
        say(&mut core, 2, Verdict::No, Some("bad"))?;
        let sentence = answer_version(&mut core, &project, &repo, &version.to_string(), &limiter)?;
        assert!(sentence.contains("your no is recorded"), "{sentence}");
        let noes = |core: &Core, kind: &str| core.events_after(0).iter().filter(|r| r.event().kind == kind).count();
        assert_eq!(noes(&core, "version_declined"), 1);
        let plan2 =
            kapel_plan::parse_plan("wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let cases = open_cases(core.events_after(0), "p", &plan2.map_err(|e| format!("{e:?}"))?);
        assert_eq!(cases.iter().filter(|c| c.kind.name() == "declined_version").count(), 1);
        say(&mut core, 3, Verdict::Yes, None)?;
        pump(&mut core, &|core| items(core).len() == 2);
        assert_eq!(items(&core).len(), 2);
        assert!(stable(&core).map_err(|e| format!("{e:?}"))?.is_empty());
        // A restart (a fresh job list) on the same journal adds no second item and no second decline.
        let declines = |core: &Core| {
            core.events_after(0)
                .iter()
                .filter(|r| r.event().kind == "version_declined")
                .count()
        };
        let before = (items(&core).len(), declines(&core));
        let mut restarted = ReleaseJobs::default();
        for _ in 0..20 {
            restarted.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!((items(&core).len(), declines(&core)), before);
        Ok(())
    }

    #[test]
    fn a_red_release_outcome_survives_a_core_restart() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("releasejob", "restart")?;
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo)?;
        let git = "git init -q -b main && git -c user.name=t -c user.email=t@localhost \
            -c commit.gpgsign=false commit -qm work --allow-empty && git rev-parse HEAD";
        let made = std::process::Command::new("sh")
            .current_dir(&repo)
            .args(["-c", git])
            .output()?;
        let commit = String::from_utf8(made.stdout)?.trim().to_owned();
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        with_system(&mut core, "p", "stable", "#kapel step: release\necho boom; exit 1")?;
        let version = publish_version_noted(&mut core, "p", &commit, &[], &[])?;
        let subject = Subject {
            project: "p".into(),
            target: version.to_string(),
        };
        let word = OwnerWord::new(
            WordKind::Version,
            "w".into(),
            subject,
            1,
            Some(Verdict::Yes),
            None,
            None,
        );
        record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
        let file = "name = 'p'\nmain_branch = 'main'\nplan = 'plan.toml'\nrequirements = 'r.md'\n\
            env_version = '1'\nunits_folder = 'u'\nrequired_systems = ['linux']\n[roles.executor]\nmodel = 'm'\neffort = 'low'\n\
            [roles.reviewer]\nmodel = 'm'\neffort = 'low'\n";
        let project = kapel_project::localproject::parse_project(file)?;
        let limiter = Limiter::default();
        let items = |core: &Core| {
            let waiting = waiting_from_events(core.events_after(0));
            waiting.iter().filter(|w| w.id.starts_with("release/p/")).count()
        };
        // The red item is in the journal, but its decline record never got written.
        let red = InboxItem::new(
            &format!("release/p/{version}/1"),
            "p",
            InboxKind::VersionRelease,
            "red",
            &version.to_string(),
        );
        record_item(&mut core, &red.map_err(|e| format!("{e:?}"))?)?;
        drop(core);
        let mut core = Core::open(&path)?;
        let mut restarted = ReleaseJobs::default();
        for _ in 0..20 {
            restarted.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(items(&core), 1);
        // A run would have ended red and recorded a decline.
        assert!(
            core.events_after(0)
                .iter()
                .all(|r| r.event().kind != "version_declined")
        );
        Ok(())
    }
}
