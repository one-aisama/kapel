//! The head of a green snapshot gets its version number, and the owner's answer on a version is applied (R-080, R-081, R-082).

use kapel_core::core::Core;
use kapel_env::checkscope::Step as ReleaseStep;
use kapel_journal::Recorded;
use kapel_merge::changelog::{Entry, Group};
use kapel_merge::growth::Kind;
use kapel_merge::releasekeep::{Kept, StoreError};
use kapel_merge::version::Version;
use kapel_plan::PlanFile;
use kapel_plan::{ChangeGroup, ChangeKind};
use kapel_project::localproject::LocalProject;
use kapel_reqs::releaselog::latest_version_word;
use kapel_runs::local::{Limiter, Step};
use kapel_runs::sandbox::Sandbox;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_wire::releasekeepwire::{record, wanted};
use kapel_wire::releaserun::{ReleaseError, run_release};
use kapel_wire::skeletonchecks::step_checks;
use kapel_wire::systemchecks::SystemCheck;
use kapel_wire::unitclone::create_unit_folder;
use kapel_wire::versionanswer::{Answered, answer_version as apply_answer};
use kapel_wire::versions::{VersionsError, publish_version_noted};
use kapel_word::{InboxItem, InboxKind, Verdict};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::gatenotice::{fingerprint, raise};
use crate::recover::program_event;
use crate::stepoutput::run_step;

/// What the answer of a release starts with when the limiter said it was busy.
pub(crate) const LIMITER_BUSY: &str = "The limiter is busy";
const DEFERRED: &str = "release_files_deferred";
const FAILED: &str = "release_files_failed";

/// Why the files of a release were not had: a release check did not run as the limiter is busy, a release check is red,
/// a failure that may pass (the temporary copy or the stored files could not be written), or another reason.
#[derive(Debug)]
enum NotKept {
    Busy,
    Red(String),
    Passing(String),
    Why(String),
}

impl From<String> for NotKept {
    fn from(why: String) -> Self {
        Self::Why(why)
    }
}

/// What the release of `version` keeps: the release checks run in a clone of the repository at the commit of the
/// version, and the files they name are read from it and stored beside the journal. The clone is removed again.
fn kept_release(
    core: &Core,
    project: &str,
    repo: &Path,
    version: Version,
    channel: &str,
    limiter: &Limiter,
) -> Result<Option<Kept>, NotKept> {
    let beside = core.path().parent().unwrap_or(Path::new(""));
    kept_from(core.events_after(0), beside, project, repo, version, channel, limiter)
}

/// [`kept_release`] on the events and the folder of the journal, so that it can run in a thread.
fn kept_from(
    events: &[Recorded],
    beside: &Path,
    project: &str,
    repo: &Path,
    version: Version,
    channel: &str,
    limiter: &Limiter,
) -> Result<Option<Kept>, NotKept> {
    let named = |e: &&kapel_journal::Event| {
        let versioned = matches!(e.kind.as_str(), "version_published" | "version_restored");
        versioned && e.data.as_ref().and_then(|d| d["version"].as_str()) == Some(version.to_string().as_str())
    };
    let own = events.iter().map(Recorded::event).filter(|e| e.project == project);
    let commit = own.filter(named).find_map(|e| e.data.as_ref()?["commit"].as_str());
    let Some(commit) = commit else { return Ok(None) };
    let checks = step_checks(project, events, ReleaseStep::Release).map_err(|e| e.to_string())?;
    let wanted = wanted(events, project, channel);
    if checks.is_empty() && !wanted {
        return Ok(None);
    }
    // The name is one folder under `released`: not a path that leads elsewhere.
    if wanted && Path::new(project).file_name() != Some(project.as_ref()) {
        let why = format!("project name {project:?} cannot name a folder of released files");
        return Err(why.into());
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_nanos());
    let folder = std::env::temp_dir().join(format!("kapel-release-{}-{nanos}", std::process::id()));
    create_unit_folder(repo, &folder, "release", commit).map_err(|e| NotKept::Passing(e.to_string()))?;
    let sandbox = Sandbox::default();
    let (mut busy, mut red) = (false, false);
    let mut run = |check: &SystemCheck| {
        let step = Step {
            name: format!("release check {}", check.id),
            run: check.script.clone(),
            heavy: true,
            timeout_secs: 600,
        };
        let ended = run_step(&folder, step, limiter, &sandbox);
        busy |= ended.limiter_busy;
        red |= ended.exit != Some(0);
        let output = ended.output.unwrap_or_default();
        if ended.exit == Some(0) { Ok(output) } else { Err(output) }
    };
    let read = |path: &str| {
        let file = folder.join(path);
        // A link could lead out of the clone.
        file.symlink_metadata()
            .ok()?
            .is_file()
            .then(|| std::fs::read(file).ok())?
    };
    let released = beside.join("released").join(project).join(version.to_string());
    let kept = run_release(events, project, version, channel, &released, &mut run, &read);
    drop(std::fs::remove_dir_all(&folder));
    kept.map_err(|why| match (busy, red) {
        (true, _) => NotKept::Busy,
        (false, true) => NotKept::Red(why.to_string()),
        // The disk of the stored files failed, not the version.
        (false, false) if matches!(why, ReleaseError::Store(StoreError::Write(_))) => NotKept::Passing(why.to_string()),
        (false, false) => why.to_string().into(),
    })
}

/// The kinds and the lines of the list of changes of the `plan` units merged into the green snapshot headed at
/// `commit`; a unit without a kind is a fix. A line without a group is Fixed for a fix and Added for other kinds.
fn snapshot_kinds(core: &Core, plan: &PlanFile, commit: &str) -> (Vec<Kind>, Vec<Entry>) {
    let mut green = core.events_after(0).iter().map(Recorded::event);
    let green = green.rfind(|e| e.kind == "snapshot_green" && e.commit.as_deref() == Some(commit));
    let units = green.and_then(|e| e.data.as_ref()?["units"].as_array());
    let units = units.into_iter().flatten().filter_map(|unit| unit.as_str());
    let kind = |id: &str| match plan.units.iter().find(|u| u.id == id).and_then(|u| u.kind) {
        Some(ChangeKind::Feature) => Kind::Feature,
        Some(ChangeKind::Breaking) => Kind::Breaking,
        _ => Kind::Fix,
    };
    let units: Vec<&str> = units.collect();
    let kinds: Vec<Kind> = units.iter().map(|id| kind(id)).collect();
    let found = units.iter().filter_map(|id| plan.units.iter().find(|u| u.id == *id));
    let entry = |u: &kapel_plan::Unit| {
        let fix = !matches!(u.kind, Some(ChangeKind::Feature | ChangeKind::Breaking));
        let group = match u.change_group {
            Some(ChangeGroup::Added) => Group::Added,
            Some(ChangeGroup::Changed) => Group::Changed,
            Some(ChangeGroup::Deprecated) => Group::Deprecated,
            Some(ChangeGroup::Removed) => Group::Removed,
            Some(ChangeGroup::Fixed) => Group::Fixed,
            Some(ChangeGroup::Security) => Group::Security,
            None if fix => Group::Fixed,
            None => Group::Added,
        };
        u.change.clone().map(|line| Entry { group, line })
    };
    (kinds, found.filter_map(entry).collect())
}

/// The least time between two tries to keep the files of one version.
const RETRY: Duration = Duration::from_secs(30);
/// How long one failure lasts before the owner is told, and the time between two tries after that.
const TELL_AFTER: Duration = Duration::from_secs(30 * 60);
const SLOW_RETRY: Duration = Duration::from_secs(5 * 60);

/// True when an event of one of `kinds` of `project` names `version`.
fn journaled(events: &[Recorded], project: &str, kinds: &[&str], version: &str) -> bool {
    let mut own = events.iter().map(Recorded::event).filter(|e| e.project == project);
    own.any(|e| {
        kinds.contains(&e.kind.as_str()) && e.data.as_ref().and_then(|d| d["version"].as_str()) == Some(version)
    })
}

/// The versions of `project` whose keeping was put off and has no outcome yet, each once.
pub fn deferred(events: &[Recorded], project: &str) -> Vec<Version> {
    let own = events.iter().map(Recorded::event).filter(|e| e.project == project);
    let put_off = own.filter(|e| e.kind == DEFERRED);
    let named = put_off.filter_map(|e| e.data.as_ref()?["version"].as_str());
    let open = named.filter(|v| !journaled(events, project, &["release_files_kept", FAILED], v));
    let once: std::collections::BTreeSet<Version> = open.filter_map(|v| v.parse().ok()).collect();
    once.into_iter().collect()
}

/// Journals an event of `kind` about the files of a version; a failed write is only printed.
fn note(core: &mut Core, project: &str, kind: &str, data: serde_json::Value) {
    let mut event = program_event(project, kind, None);
    event.data = Some(data);
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

/// Publishes the version of the green snapshot head `commit` of the `plan`; a commit that has one keeps it. A
/// failure is printed, as the snapshot is already green (a journal fault stays set in the core). True when the
/// commit now has a version. A new version is a release to the fast channel: when release_files asks for files there,
/// they are kept from `repo`, with the release checks run through `limiter`; a failure of that is printed and the
/// version stays published. A version whose keeping is put off is added to `unkept` with the time of its next try.
pub fn published(
    core: &mut Core,
    plan: &PlanFile,
    project: &str,
    repo: &Path,
    commit: &str,
    limiter: &Limiter,
    unkept: &mut Vec<(Version, Instant)>,
) -> bool {
    let (kinds, entries) = snapshot_kinds(core, plan, commit);
    match publish_version_noted(core, project, commit, &kinds, &entries) {
        Ok(version) => {
            if wanted(core.events_after(0), project, "fast")
                && let Some(wait) = keep_fast(core, project, repo, version, limiter)
            {
                unkept.push((version, Instant::now() + wait));
            }
            true
        }
        Err(VersionsError::CommitPublished { .. }) => true,
        Err(error) => {
            eprintln!("kapel: version of {commit} not published: {error}");
            false
        }
    }
}

/// Notes at `now_ms` that keeping the files of `version` failed for `why`, which may pass; gives the wait for the next
/// try. The failure is recorded when it is not the one recorded last, and the owner is told once it has lasted.
fn put_off(core: &mut Core, project: &str, version: &str, why: &str, now_ms: u64) -> Duration {
    let mark = format!("{:016x}", fingerprint("", why));
    let last = |core: &Core| {
        let found = core.events_after(0).iter().rfind(|recorded| {
            let event = recorded.event();
            let named = event.data.as_ref().is_some_and(|data| data["version"] == version);
            event.project == project && event.kind == DEFERRED && named
        });
        found.and_then(|recorded| Some((recorded.at_ms(), recorded.event().data.clone()?)))
    };
    if last(core).is_none_or(|(_, data)| data["mark"] != mark.as_str()) {
        eprintln!("kapel: files of version {version} not kept yet: {why}");
        let data = json!({"version": version, "reason": why, "mark": mark});
        note(core, project, DEFERRED, data);
    }
    let Some((since, _)) = last(core) else { return RETRY };
    if u128::from(now_ms.saturating_sub(since)) < TELL_AFTER.as_millis() {
        return RETRY;
    }
    let id = format!("release/{project}/{version}/{since}");
    let title = format!("Release files of version {version} are not kept for 30 minutes\n{why}");
    raise(core, project, &id, &title, version);
    SLOW_RETRY
}

/// Withdraws the waiting notices that the files of `version` are not kept, as the files are kept or not wanted.
fn withdraw_notice(core: &mut Core, project: &str, version: &str) {
    let prefix = format!("release/{project}/{version}/");
    let mut over = waiting_from_events(core.events_after(0));
    over.retain(|item| item.project == project && item.id.starts_with(&prefix));
    for item in over {
        if let Err(error) = record_withdrawal(core, project, &item.id, "the files of the version are kept") {
            eprintln!("kapel: the inbox item {} is not withdrawn: {error}", item.id);
        }
    }
}

/// Keeps the files of the fast release of `version`, or prints why not. When the limiter is busy or the failure may
/// pass, they are still to be kept: gives how long to wait for the next try.
pub fn keep_fast(core: &mut Core, project: &str, repo: &Path, version: Version, limiter: &Limiter) -> Option<Duration> {
    let recorded = match kept_release(core, project, repo, version, "fast", limiter) {
        Ok(Some(kept)) => record(core, project, &version.to_string(), &kept).map_err(|e| format!("{e:?}")),
        Ok(None) => {
            withdraw_notice(core, project, &version.to_string());
            return None;
        }
        Err(not @ (NotKept::Busy | NotKept::Passing(_))) => {
            let why = match not {
                NotKept::Passing(why) => why,
                _ => "the run limiter is busy".to_owned(),
            };
            let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            let now = u64::try_from(since.as_millis()).unwrap_or(u64::MAX);
            return Some(put_off(core, project, &version.to_string(), &why, now));
        }
        // Recorded, so that a restart does not run the release checks of this version again.
        Err(NotKept::Red(why) | NotKept::Why(why)) => {
            let data = json!({"version": version.to_string(), "reason": why});
            note(core, project, FAILED, data);
            Err(why)
        }
    };
    match recorded {
        Ok(()) => withdraw_notice(core, project, &version.to_string()),
        Err(why) => eprintln!("kapel: files of version {version} not kept: {why}"),
    }
    None
}

/// The commit of the newest green snapshot of `project`, when no published or restored version holds it.
pub fn unversioned_green(events: &[Recorded], project: &str) -> Option<String> {
    let own = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    let green = own().rfind(|e| e.kind == "snapshot_green")?.commit.as_deref()?;
    let holds = own().any(|e| {
        let versioned = matches!(e.kind.as_str(), "version_published" | "version_restored");
        versioned && e.data.as_ref().and_then(|data| data["commit"].as_str()) == Some(green)
    });
    (!holds).then(|| green.to_owned())
}

/// Applies the owner's recorded word on `version` of the served `project`; gives one
/// sentence for the owner. A yes runs the release checks through `limiter`; when it is busy nothing is released.
pub fn answer_version(
    core: &mut Core,
    project: &LocalProject,
    repo: &Path,
    version: &str,
    limiter: &Limiter,
) -> Result<String, String> {
    let version: Version = version
        .parse()
        .map_err(|e| format!("{version:?} is not a version number: {e}"))?;
    let said_yes = latest_version_word(core.events_after(0), &project.name, version)
        .is_some_and(|w| w.verdict == Some(Verdict::Yes));
    if !said_yes && declined_since_yes(core.events_after(0), &project.name, version) {
        return Ok(format!(
            "Version {version} is kept; your no is recorded and the center decides on a correction."
        ));
    }
    let kept = if said_yes {
        let beside = core.path().parent().unwrap_or(Path::new(""));
        stable_kept(core.events_after(0), beside, &project.name, repo, version, limiter)?
    } else {
        None
    };
    answer_kept(core, project, version, kept)
}

/// Whether a decline of `version` by a red release check already follows the latest yes of the owner.
fn declined_since_yes(events: &[Recorded], project: &str, version: Version) -> bool {
    let target = version.to_string();
    let yes = events.iter().rposition(|r| {
        let word = r
            .event()
            .data
            .clone()
            .and_then(|d| serde_json::from_value::<kapel_word::OwnerWord>(d).ok());
        r.event().kind == "owner_word"
            && word.is_some_and(|w| {
                w.subject.project == project && w.subject.target == target && w.verdict == Some(Verdict::Yes)
            })
    });
    let named = |e: &kapel_journal::Event| {
        let data = e.data.as_ref();
        let red = data
            .and_then(|d| d["reason"].as_str())
            .is_some_and(|r| r.starts_with("release check "));
        red && data.and_then(|d| d["version"].as_str()) == Some(&target)
    };
    yes.is_some_and(|at| {
        events[at..]
            .iter()
            .map(Recorded::event)
            .any(|e| e.kind == "version_declined" && e.project == project && named(e))
    })
}

/// What the stable release of `version` keeps, from the events and the folder of the journal: it runs the release
/// checks and may be called in a thread.
pub fn stable_kept(
    events: &[Recorded],
    beside: &Path,
    project: &str,
    repo: &Path,
    version: Version,
    limiter: &Limiter,
) -> Result<Option<Kept>, String> {
    kept_from(events, beside, project, repo, version, "stable", limiter).map_err(|not| match not {
        NotKept::Busy => format!("{LIMITER_BUSY}, so version {version} is not released yet; answer again later."),
        NotKept::Red(why) | NotKept::Passing(why) | NotKept::Why(why) => why,
    })
}

/// Tells the owner that the release check named in `why`, the answer of [`stable_kept`], is red after the yes of
/// the word `key` (`<version>/<time>`): a yes on the item tries again, a no declines the version. The version stays
/// in the fast channel, and a decline record opens the fix case of the center. False when `why` is no red check.
pub(crate) fn release_red(core: &mut Core, project: &str, version: Version, key: &str, why: &str) -> bool {
    let named = why.strip_prefix("release check ");
    let Some((check, output)) = named.and_then(|named| named.split_once(" is not green: ")) else {
        return false;
    };
    let lines: Vec<&str> = output.trim_end().lines().rev().take(8).collect();
    let tail = lines.into_iter().rev().collect::<Vec<_>>().join("\n");
    let title =
        format!("Release check {check} failed for {version}: {tail}\nYes: Try again. No: Decline this version.");
    let item = InboxItem::new(
        &format!("release/{project}/{key}"),
        project,
        InboxKind::VersionRelease,
        &title,
        &version.to_string(),
    );
    if let Err(error) = item
        .map_err(|error| format!("{error:?}"))
        .and_then(|item| record_item(core, &item).map_err(|error| error.to_string()))
    {
        eprintln!("kapel: the owner is not told about the release check of {version}: {error}");
    }
    let reason = format!("release check {check} failed: {tail}");
    note(
        core,
        project,
        "version_declined",
        json!({"project": project, "version": version.to_string(), "reason": reason}),
    );
    true
}

/// Applies the answer on `version` with the files its release `kept`.
pub fn answer_kept(
    core: &mut Core,
    project: &LocalProject,
    version: Version,
    kept: Option<Kept>,
) -> Result<String, String> {
    let answered = apply_answer(core, &project.name, version, project.no_on_stable());
    if let (Ok(Answered::Released(released)), Some(kept)) = (&answered, &kept) {
        record(core, &project.name, &released.to_string(), kept)
            .map_err(|e| format!("The kept files were not recorded: {e:?}"))?;
        withdraw_notice(core, &project.name, &released.to_string());
    }
    Ok(
        match answered.map_err(|e| format!("Version {version} was not answered: {e:?}"))? {
            Answered::Released(v) => format!("Version {v} is released to the stable channel."),
            Answered::Declined { version, .. } => {
                format!("Version {version} is kept; your no is recorded and the center decides on a correction.")
            }
            Answered::NoSetting { version } => {
                format!("Version {version} is stable and the project has no on_stable_no setting; nothing was done.")
            }
            Answered::RollbackAsked { bad, restored } => {
                format!(
                    "The rollback of version {bad} to the code of {restored} is started; stable changes after it is merged."
                )
            }
        },
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_wire::fullrun::snapshot_green;
    #[cfg(target_os = "linux")]
    use {
        kapel_env::change::Actor,
        kapel_env::class::{Class, Element, ElementKind, Topic},
        kapel_env::package::{Package, Version as PackageVersion},
        kapel_journal::Who,
        kapel_model::Role,
        kapel_project::card::{ProjectKind, register},
        kapel_project::registry::registration_event,
        kapel_system::record::Author,
        kapel_system::system::System,
        kapel_wire::projectlife::switch_project_system,
        kapel_wire::systemword::{Asked, create_system},
    };
    #[cfg(target_os = "linux")]
    use {
        kapel_wire::word::record_word,
        kapel_word::{OwnerWord, Subject, WordKind},
    };

    type R = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn units_with_a_change_line_give_entries_under_their_groups() -> R {
        let dir = TestDir::new("kapel-wire-versions", "entries")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let unit = |id: &str, kind: &str, change: Option<&str>, group: &str| {
            let mut unit = json!({"id": id, "item": "I", "title": "t", "files": [], "size": 1, "what": "w"});
            for (key, value) in [
                ("kind", kind),
                ("change", change.unwrap_or("")),
                ("change_group", group),
            ] {
                if !value.is_empty() {
                    unit[key] = json!(value);
                }
            }
            unit
        };
        let units = [
            unit("U-1", "", Some("first"), ""),
            unit("U-2", "feature", Some("second"), ""),
            unit("U-3", "feature", None, ""),
            unit("U-4", "feature", Some("fourth"), "removed"),
        ];
        let plan: PlanFile = serde_json::from_value(json!({"wave": 1, "unit": units}))?;
        let ids: Vec<String> = ["U-1", "U-2", "U-3", "U-4"].map(str::to_owned).to_vec();
        snapshot_green(&mut core, "demo", 1, "abc", &ids, false)?;
        let (kinds, entries) = snapshot_kinds(&core, &plan, "abc");
        let entry = |group, line: &str| Entry {
            group,
            line: line.to_owned(),
        };
        let expected = vec![
            entry(Group::Fixed, "first"),
            entry(Group::Added, "second"),
            entry(Group::Removed, "fourth"),
        ];
        assert_eq!(entries, expected);
        assert_eq!(kinds, vec![Kind::Fix, Kind::Feature, Kind::Feature, Kind::Feature]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn publishing_keeps_the_files_only_with_the_value_all_and_a_green_check() -> R {
        let pack = "mkdir -p dist && echo app > dist/app.tar && echo 'file: dist/app.tar'";
        let cases = [
            ("stable", pack, "p", 0),
            ("all", pack, "p", 1),
            ("all", "false", "p", 0),
            ("all", pack, "../p", 0),
        ];
        for (case, (value, script, project, count)) in cases.into_iter().enumerate() {
            let dir = TestDir::new("kapel-wire-versions", &format!("fast-{case}"))?;
            let repo = dir.join("repo");
            std::fs::create_dir_all(&repo)?;
            let git = "git init -q -b main && git -c user.name=t -c user.email=t@localhost \
                -c commit.gpgsign=false commit -qm work --allow-empty && git rev-parse HEAD";
            let made = std::process::Command::new("sh")
                .current_dir(&repo)
                .args(["-c", git])
                .output()?;
            assert!(made.status.success(), "{made:?}");
            let commit = String::from_utf8(made.stdout)?.trim().to_owned();
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            with_system(&mut core, project, value, &format!("#kapel step: release\n{script}"))?;
            let plan = kapel_plan::parse_plan("wave = 1\n").map_err(|e| format!("{e:?}"))?;
            let calls = dir.join("calls");
            let prefix = ["bash", "-c", "echo run >> \"$0\"; exec \"$@\""].map(str::to_owned);
            let limiter = Limiter {
                prefix: prefix.into_iter().chain([calls.display().to_string()]).collect(),
                ..Limiter::default()
            };
            assert!(published(
                &mut core,
                &plan,
                project,
                &repo,
                &commit,
                &limiter,
                &mut Vec::new()
            ));
            // A release check that runs goes through the given limiter; with the value stable none runs.
            assert_eq!(calls.exists(), value == "all" && project == "p");
            let events = core.events_after(0).iter().map(Recorded::event);
            let kinds: Vec<&str> = events.map(|e| e.kind.as_str()).collect();
            let of = |kind: &str| kinds.iter().filter(|k| **k == kind).count();
            assert_eq!((of("version_published"), of("release_files_kept")), (1, count));
            if project != "p" {
                let mut events = core.events_after(0).iter().map(Recorded::event);
                let version = events.find_map(|e| e.data.as_ref()?["version"].as_str());
                let version: Version = version.ok_or("no version")?.parse()?;
                let refused = kept_release(&core, project, &repo, version, "fast", &limiter);
                assert!(
                    matches!(&refused, Err(NotKept::Why(why)) if why.contains("cannot name a folder")),
                    "{refused:?}"
                );
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_limiter_releases_nothing_and_says_to_answer_again() -> R {
        let dir = TestDir::new("kapel-wire-versions", "busy-stable")?;
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo)?;
        let git = "git init -q -b main && git -c user.name=t -c user.email=t@localhost \
            -c commit.gpgsign=false commit -qm work --allow-empty && git rev-parse HEAD";
        let made = std::process::Command::new("sh")
            .current_dir(&repo)
            .args(["-c", git])
            .output()?;
        assert!(made.status.success(), "{made:?}");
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
        let busy = Limiter {
            prefix: ["sh", "-c", "exit 78"].map(str::to_owned).to_vec(),
            ..Limiter::default()
        };
        let before = core.events_after(0).len();
        let answered = answer_version(&mut core, &project, &repo, &version.to_string(), &busy);
        let sentence = format!("The limiter is busy, so version {version} is not released yet; answer again later.");
        assert_eq!(answered, Err(sentence));
        assert_eq!(core.events_after(0).len(), before);
        // A store that fails to write may pass; a list that clashes does not.
        std::os::unix::fs::symlink(dir.join("missing/gone"), dir.join("released"))?;
        let one = "#kapel step: release\ntouch a && echo 'file: a'";
        let twice = "#kapel step: release\ntouch a && echo 'file: a' && echo 'file: a'";
        for (name, script, passing) in [("q", one, true), ("r", twice, false)] {
            let mut core = Core::open(&dir.join(format!("{name}.jsonl")))?;
            with_system(&mut core, name, "stable", script)?;
            let version = publish_version_noted(&mut core, name, &commit, &[], &[])?;
            let failed = kept_release(&core, name, &repo, version, "stable", &Limiter::default());
            assert!(
                matches!(
                    (&failed, passing),
                    (Err(NotKept::Passing(_)), true) | (Err(NotKept::Why(_)), false)
                ),
                "{failed:?}"
            );
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_clone_leaves_the_version_to_be_kept() -> R {
        let dir = TestDir::new("kapel-wire-versions", "no-clone")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        with_system(&mut core, "p", "all", "#kapel step: release\ntrue")?;
        let version = publish_version_noted(&mut core, "p", "abc", &[], &[])?;
        let absent = dir.join("no-repo");
        let wait = keep_fast(&mut core, "p", &absent, version, &Limiter::default());
        assert_eq!(wait, Some(RETRY));
        assert_eq!(deferred(core.events_after(0), "p"), [version]);
        assert!(!journaled(core.events_after(0), "p", &[FAILED], &version.to_string()));
        Ok(())
    }

    #[test]
    fn a_failure_that_lasts_30_minutes_is_told_once_and_a_changed_one_counts_anew() -> R {
        let dir = TestDir::new("kapel-wire-versions", "lasting")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let waiting = |core: &Core| kapel_wire::inbox::waiting_from_events(core.events_after(0));
        let recorded = |core: &Core| {
            let events = core.events_after(0).iter();
            let times = events.filter(|r| r.event().kind == DEFERRED).map(Recorded::at_ms);
            times.collect::<Vec<u64>>()
        };
        let lasted = u64::try_from(TELL_AFTER.as_millis())?;
        assert_eq!(put_off(&mut core, "p", "0.1.0", "disk 1 full", 0), RETRY);
        let first = recorded(&core)[0];
        let before = put_off(&mut core, "p", "0.1.0", "disk 2 full", first + lasted - 1);
        assert_eq!((before, waiting(&core).len()), (RETRY, 0));
        for later in [0, 1] {
            let wait = put_off(&mut core, "p", "0.1.0", "disk 3 full", first + lasted + later);
            assert_eq!(wait, SLOW_RETRY);
        }
        assert_eq!((recorded(&core).len(), waiting(&core).len()), (1, 1));
        assert!(waiting(&core)[0].title.ends_with("\ndisk 3 full"));
        // The new record must be clearly later than the first one, so that their 30 minutes differ.
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(put_off(&mut core, "p", "0.1.0", "clone failed", first), RETRY);
        let times = recorded(&core);
        assert_eq!((times.len(), waiting(&core).len()), (2, 1));
        let before = put_off(&mut core, "p", "0.1.0", "clone failed", times[1] + lasted - 1);
        assert_eq!((before, waiting(&core).len()), (RETRY, 1));
        let wait = put_off(&mut core, "p", "0.1.0", "clone failed", times[1] + lasted);
        assert_eq!((wait, waiting(&core).len()), (SLOW_RETRY, 2));
        assert!(waiting(&core)[1].title.ends_with("\nclone failed"));
        assert_eq!(deferred(core.events_after(0), "p"), ["0.1.0".parse::<Version>()?]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_notice_is_withdrawn_once_the_files_are_kept_or_not_wanted() -> R {
        let pack = "touch a && echo 'file: a'";
        let cases = [
            ("all", pack, false, 0),
            ("stable", "true", false, 0),
            ("all", "false", false, 1),
            ("stable", pack, true, 0),
        ];
        for (case, (value, script, stable, left)) in cases.into_iter().enumerate() {
            let dir = TestDir::new("kapel-wire-versions", &format!("withdrawn-{case}"))?;
            let repo = dir.join("repo");
            std::fs::create_dir_all(&repo)?;
            let git = "git init -q -b main && git -c user.name=t -c user.email=t@localhost \
                -c commit.gpgsign=false commit -qm work --allow-empty && git rev-parse HEAD";
            let made = std::process::Command::new("sh")
                .current_dir(&repo)
                .args(["-c", git])
                .output()?;
            assert!(made.status.success(), "{made:?}");
            let commit = String::from_utf8(made.stdout)?.trim().to_owned();
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            with_system(&mut core, "p", value, &format!("#kapel step: release\n{script}"))?;
            let version = publish_version_noted(&mut core, "p", &commit, &[], &[])?;
            let text = version.to_string();
            put_off(&mut core, "p", &text, "disk full", 0);
            put_off(&mut core, "p", &text, "disk full", u64::MAX);
            let waiting = |core: &Core| kapel_wire::inbox::waiting_from_events(core.events_after(0));
            let notices = |core: &Core| waiting(core).iter().filter(|w| w.id.starts_with("release/p/")).count();
            assert_eq!(notices(&core), 1);
            if stable {
                let subject = Subject {
                    project: "p".into(),
                    target: text.clone(),
                };
                let yes = Some(Verdict::Yes);
                let word = OwnerWord::new(WordKind::Version, "yes".into(), subject, 1, yes, None, None);
                record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
                let file = "name = 'p'\nmain_branch = 'main'\nplan = 'plan.toml'\nrequirements = 'r.md'\n\
                    env_version = '1'\nunits_folder = 'u'\nrequired_systems = ['linux']\n[roles.executor]\nmodel = 'm'\neffort = 'low'\n\
                    [roles.reviewer]\nmodel = 'm'\neffort = 'low'\n";
                let project = kapel_project::localproject::parse_project(file)?;
                answer_version(&mut core, &project, &repo, &text, &Limiter::default())?;
            } else {
                assert_eq!(keep_fast(&mut core, "p", &repo, version, &Limiter::default()), None);
            }
            assert_eq!(notices(&core), left, "case {case}");
        }
        Ok(())
    }

    /// Gives `project` a system with the release check `check` and release_files defaulting to `value`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_no_on_a_stable_version_still_asks_the_rollback_once_the_setting_is_there() -> R {
        let dir = TestDir::new("kapel-wire-versions", "stable-no")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let file = "name = 'p'\nmain_branch = 'main'\nplan = 'plan.toml'\nrequirements = 'r.md'\n\
            env_version = '1'\nunits_folder = 'u'\nrequired_systems = ['linux']\n[roles.executor]\nmodel = 'm'\neffort = 'low'\n\
            [roles.reviewer]\nmodel = 'm'\neffort = 'low'\n";
        let mut project = kapel_project::localproject::parse_project(file)?;
        let say = |core: &mut Core, v: Version, verdict, at| {
            let subject = Subject {
                project: "p".into(),
                target: v.to_string(),
            };
            let word = OwnerWord::new(
                WordKind::Version,
                "w".into(),
                subject,
                at,
                Some(verdict),
                Some("bad".into()),
                None,
            );
            record_word(core, &word.map_err(|e| format!("{e:?}"))?).map_err(|e| format!("{e:?}"))
        };
        let first = publish_version_noted(&mut core, "p", "aaa", &[], &[])?;
        let second = publish_version_noted(&mut core, "p", "bbb", &[], &[])?;
        for (at, v) in [(1, first), (2, second)] {
            say(&mut core, v, Verdict::Yes, at)?;
            apply_answer(&mut core, "p", v, None).map_err(|e| format!("{e:?}"))?;
        }
        say(&mut core, second, Verdict::No, 3)?;
        let (repo, limiter) = (dir.join("repo"), Limiter::default());
        let told = answer_version(&mut core, &project, &repo, &second.to_string(), &limiter)?;
        assert!(told.contains("no on_stable_no setting"), "{told}");
        project.on_stable_no = Some("rollback".into());
        say(&mut core, second, Verdict::No, 4)?;
        let told = answer_version(&mut core, &project, &repo, &second.to_string(), &limiter)?;
        assert!(told.contains("rollback"), "{told}");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn with_system(core: &mut Core, project: &str, value: &str, check: &str) -> R {
        let setting = format!(
            "name = 'release_files'\ngroup = 'release'\ndomain = {{ values = ['off', 'stable', 'all'] }}\n\
             default = '{value}'\nreason = 'norm'"
        );
        let element = |id: &str, kind, text: &str| Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.into(),
        };
        let package = Package {
            version: PackageVersion(1),
            elements: vec![
                element("release_files", ElementKind::Setting, &setting),
                element("pack", ElementKind::Check, check),
            ],
            docs: vec![],
        };
        let web = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: package.clone(),
        };
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project,
            actor: &Actor::Center,
            author: &author,
        };
        create_system(core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, project, ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who(Role::Owner))?)?;
        switch_project_system(core, project, who(Role::Owner), "web")?;
        Ok(())
    }
}
