//! Whether an ssh device holds the Python gate environment of a project, and the once-only record of why it cannot (R-064, R-110).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kapel_core::core::Core;
use kapel_device::sshrun;
use kapel_device::{linux_script, quote_sh};
use kapel_journal::Recorded;
use kapel_runs::envrunners;

use crate::devlife::noted;
use crate::remoteclone::RemoteRepo;
use crate::remoterun::deps_folder;
use crate::reviews::{ReviewCtx, program_event, record};

/// The kind of the event that tells a device cannot make the environment of a project.
pub(crate) const UNFIT: &str = "device_env_unfit";

/// The interpreter the device makes the gate environment with.
pub(crate) const PYTHON: &str = "/usr/bin/python3";

/// Why a step has no result when the environment its project needs is not there.
pub(crate) const ENVIRONMENT_MISSING: &str = "the gate environment of the project is missing or unusable on the device";

/// How long the questions to the device may take.
const ASK_SECS: u64 = 120;

/// Why the Python environment of the project in `folder` could not be made on the device, after a
/// failed prepare; `None` when the project has no Python part, so the failure is not this one.
pub(crate) fn unfit_reason(remote: &RemoteRepo, folder: &str, runners: &[&str], python: &str) -> Option<String> {
    let script = format!(
        r#"cd / && D={}; R={}; P={};
if test -z "$R"; then M=; for f in "$D"/pyproject.toml "$D"/uv.lock "$D"/requirements*.txt "$D"/tox.ini "$D"/setup.cfg "$D"/Pipfile "$D"/setup.py; do test -e "$f" && M=1; done; test -n "$M" || exit 0; fi;
test -x "$P" || {{ echo 'the device has no python3'; exit 0; }};
if ! {{ test -f "$D/pyproject.toml" && command -v uv >/dev/null; }} && ! "$P" -I -c 'import ensurepip, venv' 2>/dev/null; then echo 'the python3 of the device has no venv module'; exit 0; fi;
echo 'the Python environment could not be installed on the device'"#,
        quote_sh(folder),
        quote_sh(&runners.join(" ")),
        quote_sh(python)
    );
    let done = sshrun::run(
        &remote.device.target,
        &linux_script(&script),
        b"",
        Duration::from_secs(ASK_SECS),
    )
    .ok()?;
    let reason = String::from_utf8_lossy(&done.stdout).trim().to_owned();
    (done.code == 0 && !reason.is_empty()).then_some(reason)
}

/// Whether the environment of the gate in `folder` is whole on the device, when the project `needed` one;
/// a device that cannot be asked has none.
pub(crate) fn environment_ready(remote: &RemoteRepo, folder: &str, needed: bool) -> bool {
    if !needed {
        return true;
    }
    let venv = quote_sh(&deps_folder(remote, folder));
    let script = format!("test -f {venv}/done && test -d {venv}/bin");
    let asked = noted(
        &remote.device.id,
        sshrun::run(
            &remote.device.target,
            &linux_script(&script),
            b"",
            Duration::from_secs(ASK_SECS),
        ),
    );
    asked.is_ok_and(|done| done.code == 0)
}

/// The `runners` that the venv of the gate in `folder` holds as files; `None` if the device cannot be asked.
pub(crate) fn held(remote: &RemoteRepo, folder: &str, runners: &[&str]) -> Option<Vec<String>> {
    let venv = quote_sh(&deps_folder(remote, folder));
    let library = envrunners::LIBRARY;
    let script = format!(
        "for r in {}; do if test $r = {library}; then for p in {venv}/lib/python*/site-packages/$r/__init__.py; do \
         test -f $p && echo $r && break; done; else test -f {venv}/bin/$r && echo $r; fi; done; exit 0",
        runners.join(" ")
    );
    let done = sshrun::run(
        &remote.device.target,
        &linux_script(&script),
        b"",
        Duration::from_secs(ASK_SECS),
    )
    .ok()?;
    (done.code == 0).then(|| {
        String::from_utf8_lossy(&done.stdout)
            .lines()
            .map(str::to_owned)
            .collect()
    })
}

/// The first runner the step `script` runs itself that the venv does not `held`.
pub(crate) fn missing_runner(script: &str, held: &[String]) -> Option<&'static str> {
    let named = envrunners::named_by([script]);
    named.into_iter().find(|runner| !held.iter().any(|name| name == runner))
}

/// The kind of the event that tells a device made the environment of a project after it was told unfit.
pub(crate) const MADE: &str = "device_env_made";

/// The setting that holds how many minutes a device told unfit is left out of the placement.
pub(crate) const UNFIT_MINUTES: &str = "device_env_unfit_minutes";

/// The devices of `fleet` that are not unfit for `project` now: told unfit by their latest record of it,
/// after the last core start and the last record that they made the environment, and not longer ago than
/// the setting [`UNFIT_MINUTES`] holds.
pub(crate) fn usable(
    fleet: &BTreeMap<String, Arc<RemoteRepo>>,
    events: &[Recorded],
    project: &str,
) -> BTreeMap<String, Arc<RemoteRepo>> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX));
    usable_at(fleet, events, project, now)
}

/// [`usable`] at the time `now_ms` (ms since epoch).
pub(crate) fn usable_at(
    fleet: &BTreeMap<String, Arc<RemoteRepo>>,
    events: &[Recorded],
    project: &str,
    now_ms: u64,
) -> BTreeMap<String, Arc<RemoteRepo>> {
    let kept = fleet
        .iter()
        .filter(|(_, remote)| active(events, project, remote.device.id.as_str(), now_ms).is_none());
    kept.map(|(name, remote)| (name.clone(), Arc::clone(remote))).collect()
}

/// The reason `device` is left out of the placement for `project` at `now_ms`, by its latest record of
/// it, when no core start or record of a made environment follows and the setting [`UNFIT_MINUTES`] has not run out.
fn active(events: &[Recorded], project: &str, device: &str, now_ms: u64) -> Option<String> {
    let window_ms = crate::busyseen::setting(events, project, UNFIT_MINUTES).saturating_mul(60_000);
    let latest = events.iter().rev().find_map(|recorded| {
        let e = recorded.event();
        let mine = e.project == project && e.device.as_deref() == Some(device);
        match e.kind.as_str() {
            "core_started" => Some(None),
            MADE if mine => Some(None),
            UNFIT if mine => Some(Some(recorded)),
            _ => None,
        }
    });
    let recorded = latest
        .flatten()
        .filter(|r| now_ms.saturating_sub(r.at_ms()) < window_ms)?;
    let reason = recorded.event().data.as_ref().and_then(|data| data["reason"].as_str());
    Some(reason.unwrap_or_default().to_owned())
}

/// Journals that `device` made the environment of the project, when it was told unfit before.
pub(crate) fn note_made(core: &mut Core, ctx: &ReviewCtx, unit: &str, device: &str) {
    let events = core.events_after(0).iter().rev().map(Recorded::event);
    let mut own = events.filter(|e| e.project == ctx.project && e.device.as_deref() == Some(device));
    if own
        .find(|e| e.kind == UNFIT || e.kind == MADE)
        .is_none_or(|e| e.kind == MADE)
    {
        return;
    }
    let mut event = program_event(ctx, MADE, unit, serde_json::json!({"device": device}));
    event.device = Some(device.to_owned());
    record(core, event);
}

/// Journals why `device` cannot make the environment of the project, unless its latest record of
/// this holds the same reason.
pub(crate) fn note_once(core: &mut Core, ctx: &ReviewCtx, unit: &str, device: &str, reason: &str) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX));
    note_once_at(core, ctx, unit, device, reason, now);
}

fn note_once_at(core: &mut Core, ctx: &ReviewCtx, unit: &str, device: &str, reason: &str, now_ms: u64) {
    if active(core.events_after(0), ctx.project, device, now_ms).as_deref() == Some(reason) {
        return;
    }
    let mut event = program_event(
        ctx,
        UNFIT,
        unit,
        serde_json::json!({"device": device, "reason": reason}),
    );
    event.device = Some(device.to_owned());
    record(core, event);
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use crate::testdir::TestDir;
    use kapel_device::card::Os;
    use std::path::Path;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn python_ending(dir: &Path, name: &str, code: i32) -> R<String> {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\nexit {code}\n"))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(path.display().to_string())
    }

    #[test]
    fn a_device_without_python_or_a_venv_module_or_an_install_says_why() -> R {
        let fixture = Fixture::new("envfit-reason", LOCAL_SH);
        let remote = fixture.remote();
        let folder = fixture.0.join("unit");
        std::fs::create_dir_all(&folder)?;
        let folder = folder.display().to_string();
        let reason = |runners: &[&str], python: &str| unfit_reason(&remote, &folder, runners, python);
        assert_eq!(reason(&[], "/none/python3"), None, "no Python part");
        let missing = Some("the device has no python3".to_owned());
        assert_eq!(reason(&["ruff"], "/none/python3"), missing);
        std::fs::write(fixture.0.join("unit/requirements.txt"), "demo==1\n")?;
        assert_eq!(reason(&[], "/none/python3"), missing);
        let no_venv = python_ending(&fixture.0, "no-venv", 1)?;
        let text = "the python3 of the device has no venv module";
        assert_eq!(reason(&[], &no_venv).as_deref(), Some(text));
        let whole = python_ending(&fixture.0, "whole", 0)?;
        let text = "the Python environment could not be installed on the device";
        assert_eq!(reason(&[], &whole).as_deref(), Some(text));
        Ok(())
    }

    #[test]
    fn the_runners_the_venv_holds_are_told_and_the_first_one_a_step_lacks_is_found() -> R {
        let fixture = Fixture::new("envfit-held", LOCAL_SH);
        let remote = fixture.remote();
        let folder = remote.folder("U-1");
        let bin = format!("{}/bin", deps_folder(&remote, &folder));
        std::fs::create_dir_all(&bin)?;
        std::fs::write(format!("{bin}/ruff"), "")?;
        let held = held(&remote, &folder, &["pytest", "ruff"]).ok_or("not asked")?;
        assert_eq!(held, ["ruff"]);
        assert_eq!(missing_runner("ruff check && pytest -q", &held), Some("pytest"));
        assert_eq!(missing_runner("ruff check; cargo test", &held), None);
        assert_eq!(missing_runner("python3 -m pytest", &held), Some("pytest"));
        let asked = ["ruff", "setuptools"];
        let without = super::held(&remote, &folder, &asked).ok_or("not asked")?;
        assert_eq!(missing_runner("python3 setup.py sdist", &without), Some("setuptools"));
        let package = format!(
            "{}/lib/python3.12/site-packages/setuptools",
            deps_folder(&remote, &folder)
        );
        std::fs::create_dir_all(&package)?;
        std::fs::write(format!("{package}/__init__.py"), "")?;
        let with = super::held(&remote, &folder, &asked).ok_or("not asked")?;
        assert_eq!(with, ["ruff", "setuptools"]);
        Ok(())
    }

    #[test]
    fn a_reason_is_journaled_once_for_each_device_and_project_while_it_holds() -> R {
        let dir = TestDir::new("kapel-envfit", "once")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let ctx = ReviewCtx {
            repo: &dir,
            project: "demo",
            env_version: "1",
            system: Os::Linux,
        };
        let other = ReviewCtx {
            project: "other",
            ..ctx
        };
        let told = |core: &Core| {
            let events = core
                .events_after(0)
                .iter()
                .map(Recorded::event)
                .filter(|e| e.kind == UNFIT);
            events
                .map(|e| (e.project.clone(), e.device.clone(), e.data.clone()))
                .collect::<Vec<_>>()
        };
        for (ctx, device, reason) in [
            (&ctx, "dev-a", "the device has no python3"),
            (&ctx, "dev-a", "the device has no python3"),
            (&ctx, "dev-b", "the device has no python3"),
            (&other, "dev-a", "the device has no python3"),
            (&ctx, "dev-a", "the python3 of the device has no venv module"),
            (&ctx, "dev-a", "the python3 of the device has no venv module"),
        ] {
            note_once(&mut core, ctx, "U-1", device, reason);
        }
        let told = told(&core);
        assert_eq!(told.len(), 4, "{told:?}");
        let (project, device, data) = &told[0];
        assert_eq!((project.as_str(), device.as_deref()), ("demo", Some("dev-a")));
        assert_eq!(
            data.as_ref().map(|data| &data["reason"]),
            Some(&serde_json::json!("the device has no python3"))
        );
        assert_eq!(
            told[3].2.as_ref().map(|data| &data["device"]),
            Some(&serde_json::json!("dev-a"))
        );
        Ok(())
    }

    fn at(core: &mut Core, ctx: &ReviewCtx, kind: &str, device: &str) {
        let mut event = program_event(ctx, kind, "U-1", serde_json::json!({"device": device}));
        event.device = Some(device.to_owned());
        record(core, event);
    }

    #[test]
    fn a_device_told_unfit_is_left_out_until_the_time_a_core_start_or_a_made_environment() -> R {
        let fixture = Fixture::new("envfit-usable", LOCAL_SH);
        let remote = Arc::new(fixture.remote());
        let device = remote.device.id.as_str().to_owned();
        let fleet = BTreeMap::from([(device.clone(), remote)]);
        let dir = TestDir::new("kapel-envfit", "usable")?;
        let ctx = ReviewCtx {
            repo: &dir,
            project: "demo",
            env_version: "1",
            system: Os::Linux,
        };
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        at(&mut core, &ctx, UNFIT, &device);
        let told = core.events_after(0).last().map_or(0, Recorded::at_ms);
        let usable = |core: &Core, ms: u64| usable_at(&fleet, core.events_after(0), "demo", told + ms).len();
        let minute = 60_000;
        assert_eq!(usable(&core, 29 * minute), 0, "before the time");
        assert_eq!(usable(&core, 30 * minute), 1, "after the time");
        let elsewhere = ReviewCtx {
            project: "other",
            ..ctx
        };
        assert_eq!(usable_at(&fleet, core.events_after(0), "other", told).len(), 1);
        at(&mut core, &elsewhere, MADE, &device);
        assert_eq!(usable(&core, minute), 0, "made for another project");
        at(&mut core, &ctx, MADE, &device);
        assert_eq!(usable(&core, minute), 1, "after a made environment");
        at(&mut core, &ctx, UNFIT, &device);
        assert_eq!(usable(&core, minute), 0);
        core.record(crate::recover::program_event("", "core_started", None))?;
        assert_eq!(usable(&core, minute), 1, "after a core start");
        Ok(())
    }

    #[test]
    fn a_reason_is_journaled_again_after_the_time_or_a_core_start() -> R {
        let dir = TestDir::new("kapel-envfit", "again")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let ctx = ReviewCtx {
            repo: &dir,
            project: "demo",
            env_version: "1",
            system: Os::Linux,
        };
        let reason = "the device has no python3";
        let count = |core: &Core| core.events_after(0).iter().filter(|r| r.event().kind == UNFIT).count();
        note_once(&mut core, &ctx, "U-1", "dev-a", reason);
        let told = core.events_after(0).last().map_or(0, Recorded::at_ms);
        let minute = 60_000;
        note_once_at(&mut core, &ctx, "U-1", "dev-a", reason, told + 29 * minute);
        assert_eq!(count(&core), 1, "still excluded");
        note_once_at(&mut core, &ctx, "U-1", "dev-a", reason, told + 31 * minute);
        assert_eq!(count(&core), 2, "after the time");
        core.record(crate::recover::program_event("", "core_started", None))?;
        let now = core.events_after(0).last().map_or(0, Recorded::at_ms);
        note_once_at(&mut core, &ctx, "U-1", "dev-a", reason, now);
        assert_eq!(count(&core), 3, "after a core start");
        let remote = Arc::new(Fixture::new("envfit-again", LOCAL_SH).remote());
        let device = remote.device.id.as_str().to_owned();
        let fleet = BTreeMap::from([(device.clone(), remote)]);
        note_once_at(&mut core, &ctx, "U-1", &device, reason, now);
        let at = core.events_after(0).last().map_or(0, Recorded::at_ms);
        assert!(usable_at(&fleet, core.events_after(0), "demo", at + minute).is_empty());
        Ok(())
    }

    #[test]
    fn a_made_environment_is_journaled_only_after_an_unfit_record() -> R {
        let dir = TestDir::new("kapel-envfit", "made")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let ctx = ReviewCtx {
            repo: &dir,
            project: "demo",
            env_version: "1",
            system: Os::Linux,
        };
        let count = |core: &Core| core.events_after(0).iter().filter(|r| r.event().kind == MADE).count();
        note_made(&mut core, &ctx, "U-1", "dev-a");
        assert_eq!(count(&core), 0);
        note_once(&mut core, &ctx, "U-1", "dev-a", "the device has no python3");
        note_made(&mut core, &ctx, "U-1", "dev-a");
        note_made(&mut core, &ctx, "U-1", "dev-a");
        assert_eq!(count(&core), 1);
        Ok(())
    }
}
