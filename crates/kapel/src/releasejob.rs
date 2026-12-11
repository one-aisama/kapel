//! The stable release of a version the owner said yes to runs in a thread of the feed, not in the answer (R-081, R-125).

use std::collections::HashSet;
use std::path::Path;
use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_merge::releasekeep::Kept;
use kapel_merge::version::Version;
use kapel_project::localproject::LocalProject;
use kapel_reqs::releaselog::latest_version_word;
use kapel_runs::local::Limiter;
use kapel_wire::versions::channels_from_journal;
use kapel_word::Verdict;

use crate::wire_versions::{answer_kept, release_failed, stable_kept};

/// The running release, and the words already carried out: a word is used once, also when it ended red.
#[derive(Default)]
pub(crate) struct ReleaseJobs {
    running: Option<(Version, JoinHandle<Result<Option<Kept>, String>>)>,
    used: HashSet<String>,
}

impl ReleaseJobs {
    /// Applies the answer of a release that ended; starts the release of one published version with an unused
    /// yes and no stable release. Never waits for a release check.
    pub(crate) fn step(&mut self, core: &mut Core, project: &LocalProject, repo: &Path, limiter: &Limiter) {
        if self.running.as_ref().is_some_and(|(_, thread)| thread.is_finished())
            && let Some((version, thread)) = self.running.take()
        {
            let kept = thread
                .join()
                .unwrap_or_else(|_| Err("the release job stopped".to_owned()));
            if let Err(why) = kept.and_then(|kept| answer_kept(core, project, version, kept)) {
                eprintln!("kapel: version {version} is not released: {why}");
                release_failed(core, &project.name, version, &why);
            }
        }
        if self.running.is_some() {
            return;
        }
        let Ok(channels) = channels_from_journal(core.events_after(0), &project.name) else {
            return;
        };
        let events = core.events_after(0);
        let word =
            |v: &Version| latest_version_word(events, &project.name, *v).filter(|w| w.verdict == Some(Verdict::Yes));
        let due = channels
            .fast
            .iter()
            .filter(|v| !channels.stable.contains(v))
            .find_map(|v| {
                let key = format!("{v}/{}", word(v)?.at_ms);
                self.used.insert(key).then_some(*v)
            });
        let Some(version) = due else { return };
        let (events, name, repo, limiter) = (events.to_vec(), project.name.clone(), repo.to_owned(), limiter.clone());
        let beside = core.path().parent().unwrap_or(Path::new("")).to_owned();
        let job = move || stable_kept(&events, &beside, &name, &repo, version, &limiter);
        self.running = Some((version, std::thread::spawn(job)));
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
        let (mut jobs, limiter) = (ReleaseJobs::default(), Limiter::default());
        let started = Instant::now();
        jobs.step(&mut core, &project, &repo, &limiter);
        jobs.step(&mut core, &project, &repo, &limiter);
        assert!(started.elapsed() < Duration::from_secs(1));
        let stable = |core: &Core| channels_from_journal(core.events_after(0), "p").map(|c| c.stable);
        assert!(stable(&core).map_err(|e| format!("{e:?}"))?.is_empty());
        while started.elapsed() < Duration::from_secs(30) && jobs.running.is_some() {
            jobs.step(&mut core, &project, &repo, &limiter);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(started.elapsed() >= Duration::from_secs(3));
        assert_eq!(stable(&core).map_err(|e| format!("{e:?}"))?, [version]);
        Ok(())
    }
}
