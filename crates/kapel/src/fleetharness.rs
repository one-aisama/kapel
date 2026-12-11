//! The harness of a fleet: executors go where the placer picks, reviewers stay on the core (R-005, R-057, R-058).

use crate::harness::LocalHarness;
use crate::placer::Placer;
use crate::remoteclone::RemoteRepo;
use crate::remoteharness::launch_remote;
use crate::unitdirs;
use kapel_gate::reviewtask::ParentText;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_runs::run::Requirements;
use kapel_sessions::{SessionGift, Started, WorkerRequest, reviewer_rules};
use kapel_wire::sessionexec::Harness;
use kapel_wire::unitclone::create_unit_folder;
use kapel_wire::unitdiff::UnitDiffError;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

/// Asks for the sessions of a run over this device and the ssh devices of the fleet.
pub struct FleetHarness {
    pub local: LocalHarness,
    pub fleet: BTreeMap<String, Arc<RemoteRepo>>,
    pub placer: Placer,
    /// Executor's session number -> its unit and the ssh device it was placed on; None is this device.
    placed: HashMap<String, (String, Option<Arc<RemoteRepo>>)>,
    /// Unit -> whether its latest launched executor ran on an ssh device.
    on_ssh: HashMap<String, bool>,
    /// Reviewer's session number -> its unit, for a reviewer that needs a clone on the core.
    reviews: HashMap<String, String>,
}

impl FleetHarness {
    pub fn new(local: LocalHarness, fleet: BTreeMap<String, Arc<RemoteRepo>>, placer: Placer) -> FleetHarness {
        FleetHarness {
            local,
            fleet,
            placer,
            placed: HashMap::new(),
            on_ssh: HashMap::new(),
            reviews: HashMap::new(),
        }
    }

    /// R-067: what the unit's run needs, as its plan says; nothing when the plan names nothing.
    fn needs(&self, unit: &str) -> Result<Requirements, String> {
        let units = &self.local.parts().plan.units;
        let found = units.iter().find(|planned| planned.id == unit);
        let Some(text) = found.and_then(|planned| planned.needs.as_deref()) else {
            return Ok(Requirements::default());
        };
        Requirements::from_json(text).map_err(|error| format!("the needs of unit {unit} are refused: {error:?}"))
    }

    /// Moves an executor's request to the picked device; the local one stays as it is.
    fn place(&mut self, request: &mut WorkerRequest, unit: &str) -> Result<(), String> {
        let needs = self.needs(unit)?;
        let device = self.placer.pick(&self.local.parts().project.name, unit, &needs)?;
        if device == "local" {
            self.placed.insert(request.number.clone(), (unit.into(), None));
            return Ok(());
        }
        let unknown = || format!("the picked device {device} is not in the fleet");
        let remote = self.fleet.get(&device).ok_or_else(unknown)?.clone();
        request.session.folder = remote.folder(unit);
        request.session.device = device;
        self.placed.insert(request.number.clone(), (unit.into(), Some(remote)));
        Ok(())
    }

    /// A reviewer always runs on the core (R-057): after an executor on an ssh device, in its own clone.
    /// Without a memory of the executor, a missing local unit folder says it ran elsewhere.
    fn review_in_clone(&mut self, request: &mut WorkerRequest, unit: &str) {
        let units = &self.local.parts().units;
        let remembered = self.on_ssh.get(unit).copied();
        if remembered.unwrap_or_else(|| !units.join(unit).is_dir()) {
            let folder = units.join(format!("review-{unit}-{}", request.number));
            request.session.folder = folder.to_string_lossy().into_owned();
            self.reviews.insert(request.number.clone(), unit.into());
        }
    }

    /// Starts an executor on the ssh device it was placed on, or on this one.
    fn launch_placed(&mut self, started: &Started, remote: Option<&Arc<RemoteRepo>>) -> Result<(), String> {
        let Some(remote) = remote else {
            return self.local.launch(started);
        };
        let project = self.local.parts().project.clone();
        launch_remote(&mut self.local, remote, started, Some(project))
    }
}

/// Makes the reviewer's clone at the tip of the unit branch of the core repository and starts it there.
pub(crate) fn launch_review(local: &LocalHarness, started: &Started, unit: String) -> Result<(), String> {
    let repo = &local.parts().repo;
    let branch = format!("unit/{unit}");
    let tip = unitdirs::main_tip(repo, &branch).ok_or_else(|| format!("no tip of branch {branch}"))?;
    let folder = Path::new(&started.record.folder);
    create_unit_folder(repo, folder, &unit, &tip).map_err(|error| error.to_string())?;
    local.start_in(started, unit, folder, reviewer_rules())
}

impl Harness for FleetHarness {
    fn unit_system(&mut self, system: Option<String>) {
        self.local.unit_system(system);
    }

    fn role_model(&mut self, model: Option<String>) {
        self.local.role_model(model);
    }

    fn gift(&mut self, gift: SessionGift) {
        self.local.gift(gift);
    }

    fn replan(&mut self, plan: &PlanFile) {
        self.local.replan(plan);
    }

    fn reparent(&mut self, pairs: &[(String, String)]) {
        self.local.reparent(pairs);
    }

    fn must_wait(&mut self, unit: &str, needs: &Requirements) -> bool {
        let project = &self.local.parts().project.name;
        let lacking = *needs != Requirements::default() && !self.placer.can_take(project, needs);
        lacking || self.placer.must_hold(project, unit, needs)
    }

    fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        let mut request = self.local.request(role, unit)?;
        if role == Role::Executor
            && let Err(error) = self.place(&mut request, unit)
        {
            // The number is never launched.
            drop(self.local.take_asked(&request.number));
            return Err(error);
        }
        if role == Role::Reviewer {
            self.review_in_clone(&mut request, unit);
        }
        Ok(request)
    }

    /// A batch reviewer starts in the project repository, with no clone (R-057).
    fn batch_request(&mut self, first: &str) -> Result<WorkerRequest, String> {
        self.local.batch_request(first)
    }

    fn parents(&mut self, unit: &str) -> Vec<ParentText> {
        self.local.parents(unit)
    }

    fn base(&mut self, unit: &str) -> Option<String> {
        self.local.base(unit)
    }

    fn unit_diff(&self, unit: &str, commit: &str) -> Result<String, UnitDiffError> {
        self.local.unit_diff(unit, commit)
    }

    fn launch(&mut self, started: &Started) -> Result<(), String> {
        let launched = self.launch_routed(started);
        // A gift serves one launch: a refused one forgets it too.
        self.local.take_gift();
        launched
    }
}

impl FleetHarness {
    /// Starts the session where its request sent it.
    fn launch_routed(&mut self, started: &Started) -> Result<(), String> {
        let number = &started.record.number;
        if let Some(unit) = self.reviews.remove(number) {
            // A number is launched once, also when the launch fails.
            drop(self.local.take_asked(number));
            return launch_review(&self.local, started, unit);
        }
        let Some((unit, remote)) = self.placed.remove(number) else {
            return self.local.launch(started);
        };
        self.launch_placed(started, remote.as_ref())?;
        self.on_ssh.insert(unit, remote.is_some());
        Ok(())
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::harness::tests::{Dir, harness};
    use crate::host::Seen;
    use crate::placer::Offer;
    use crate::remoteclone::core_git;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use crate::remoteenv;
    use crate::remotehandin::read_remote_hand_in;
    use kapel_core::core::Core;
    use kapel_env::class::{Class, ElementKind, Topic, create_element};
    use kapel_env::package::{Package, Version};
    use kapel_model::UnitStatus;
    use kapel_plan::MoveProof;
    use kapel_runs::device::DeviceView;
    use kapel_runs::run::{Os, RunId};
    use kapel_sessions::startreview::{Additions, BatchReview, start_batch_reviewer};
    use kapel_wire::linestart::{LineStart, start_line, start_waiting};
    use kapel_wire::sessionexec::SessionExecutor;
    use kapel_wire::status::record_move_in;
    use kapel_wire::unitclone::HandInRead;
    use std::process::Command;
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A fleet of the stand-in ssh device `dev-a`; the placer is offered the device `offered` only.
    fn setup(name: &str, offered: Option<&str>) -> Result<(Fixture, FleetHarness), Box<dyn std::error::Error>> {
        setup_over(name, offered, LOCAL_SH)
    }

    /// [`setup`] with this body of the stand-in ssh.
    fn setup_over(
        name: &str,
        offered: Option<&str>,
        ssh: &str,
    ) -> Result<(Fixture, FleetHarness), Box<dyn std::error::Error>> {
        let fixture = Fixture::new(name, ssh);
        fixture.commit();
        core_git(&fixture.0.join("repo"), &["branch", "-M", "main"])?;
        let claude = fixture.0.join("claude");
        let script =
            "#!/bin/sh\n{ pwd; printf '%s\\n' \"$@\"; } > \"$0.part\" && mv \"$0.part\" \"$0.seen\"\ncat > /dev/null\n";
        // A child writes the script, so it is never busy when run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = Command::new("sh");
        assert!(sh.args(["-c", write, "sh", script]).arg(&claude).status()?.success());
        // The fixture removes the folder; the borrowed Dir must not.
        let dir = std::mem::ManuallyDrop::new(Dir(fixture.0.to_path_buf()));
        let local = harness(&dir, &claude.to_string_lossy())?;
        let placer = Placer::default();
        if let Some(id) = offered {
            let text = format!(
                "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
                 env_version = \"1\"\nprojects = [\"demo\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n"
            );
            let mut offer = Offer::default();
            let card = kapel_device::parse_devices(&text).map_err(|e| e.to_string())?.remove(0);
            offer.cards.insert(id.into(), card);
            offer.views.push(DeviceView {
                name: id.into(),
                os: Os::Linux,
                programs: Default::default(),
                total_memory_mb: 1024,
                free_memory_mb: 1024,
                free_cpu_percent: 80,
            });
            placer.publish(offer);
        }
        let fleet = BTreeMap::from([("dev-a".to_string(), Arc::new(fixture.remote()))]);
        Ok((fixture, FleetHarness::new(local, fleet, placer)))
    }

    /// Asks for an executor of U-1, checks where it was asked for, and launches it.
    fn launched(harness: &mut FleetHarness, device: &str, folder: &str) -> Outcome {
        let request = harness.request(Role::Executor, "U-1")?;
        let session = &request.session;
        assert_eq!((session.device.as_str(), session.folder.as_str()), (device, folder));
        let statuses = HashMap::from([("U-1".to_string(), kapel_model::UnitStatus::Running)]);
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = &harness.local.parts().plan;
        let started = kapel_sessions::start_executor(request, "demo", "U-1", plan, &statuses, &rules, None)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        Ok(())
    }

    /// [`launched`], then checks where the stand-in claude ran.
    fn runs_on(fixture: &Fixture, harness: &mut FleetHarness, device: &str, folder: &str) -> Outcome {
        launched(harness, device, folder)?;
        assert_eq!(seen(fixture)?, folder);
        Ok(())
    }

    /// The folder the stand-in claude ran in, once the prepared session has started it and it has written it.
    fn seen(fixture: &Fixture) -> Result<String, std::io::Error> {
        let seen_file = fixture.0.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let words = std::fs::read_to_string(seen_file)?;
        Ok(words.lines().next().unwrap_or_default().to_string())
    }

    #[test]
    fn a_pick_of_the_ssh_device_installs_the_package_and_launches_there() -> Outcome {
        let (fixture, mut harness) = setup("fleet-ssh", Some("dev-a"))?;
        let remote = fixture.remote();
        harness.gift(SessionGift::default());
        runs_on(&fixture, &mut harness, "dev-a", &remote.folder("U-1"))?;
        let words = std::fs::read_to_string(fixture.0.join("claude.seen"))?;
        for flag in ["--append-system-prompt", "--mcp-config"] {
            assert!(words.lines().any(|line| line == flag), "{flag}: {words}");
        }
        assert!(remoteenv::installed(&remote)?.is_some());
        Ok(())
    }

    #[test]
    fn a_launch_returns_while_ssh_blocks_and_an_unreachable_device_ends_the_session_with_the_reason() -> Outcome {
        // Blocked while the file `block` lies beside it (about ten seconds at most), then unreachable.
        let ssh = r#"n=0; while [ -e "${0%/*}/block" ] && [ $n -lt 1000 ]; do n=$((n+1)); sleep 0.01; done
            echo 'no route' >&2; exit 255"#;
        let (fixture, mut harness) = setup_over("fleet-down", Some("dev-a"), ssh)?;
        std::fs::write(fixture.0.join("block"), "")?;
        let folder = harness.fleet["dev-a"].folder("U-1");
        let before = Instant::now();
        launched(&mut harness, "dev-a", &folder)?;
        assert!(before.elapsed() < Duration::from_secs(5));
        std::fs::remove_file(fixture.0.join("block"))?;
        let host = &harness.local.parts().host;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut events = Vec::new();
        while events.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            events = host.drain();
        }
        let reason = "the device is unreachable: no route";
        assert!(matches!(&events[..], [event] if matches!(&event.seen, Seen::Closed(Some(e)) if e == reason)));
        assert!(!fixture.0.join("claude.seen").exists());
        assert_eq!(harness.base("U-1"), None);
        Ok(())
    }

    #[test]
    fn a_refused_install_on_a_reachable_device_ends_the_session_with_its_reason_before_any_folder() -> Outcome {
        let (fixture, mut harness) = setup("fleet-refused", Some("dev-a"))?;
        let remote = fixture.remote();
        // The device holds an older package with a security rule that the project's one drops.
        let (topic, class) = (Topic::Secrets, Some(Class::Security));
        let rule = create_element("s", ElementKind::Rule, topic, class, "x").map_err(|e| format!("{e:?}"))?;
        let old = Package {
            version: Version(2),
            elements: vec![rule],
            docs: Vec::new(),
        };
        let repository = format!("{}/{}/.environment.git", remote.device.root, remote.project);
        let dir = format!("--git-dir={repository}");
        remote.git(&["init", "-q", "--bare", &repository], &[], b"")?;
        let text = serde_json::to_vec(&old)?;
        let id = remote.git(&[&dir, "hash-object", "-w", "--stdin"], &[], &text)?.stdout;
        let id = String::from_utf8(id)?;
        remote.git(&[&dir, "update-ref", "refs/kapel/environment", id.trim()], &[], b"")?;
        let folder = remote.folder("U-1");
        launched(&mut harness, "dev-a", &folder)?;
        let host = &harness.local.parts().host;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut events = Vec::new();
        while events.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            events = host.drain();
        }
        let reason = "install needs the owner's word";
        assert!(matches!(&events[..], [event] if matches!(&event.seen, Seen::Closed(Some(e)) if e == reason)));
        assert!(!Path::new(&folder).exists() && !Path::new(&remote.judge("U-1")).exists());
        assert!(!fixture.0.join("claude.seen").exists());
        assert_eq!(harness.base("U-1"), None);
        assert_eq!(remoteenv::installed(&remote)?, Some(old));
        Ok(())
    }

    #[test]
    fn a_pick_of_local_launches_locally() -> Outcome {
        let (fixture, mut harness) = setup("fleet-local", Some("local"))?;
        let folder = fixture.0.join("units").join("U-1");
        runs_on(&fixture, &mut harness, "local", &folder.to_string_lossy())?;
        assert_eq!(remoteenv::installed(&fixture.remote())?, None);
        Ok(())
    }

    #[test]
    fn a_reviewer_of_a_remote_unit_starts_in_a_core_clone_holding_the_handed_in_commit() -> Outcome {
        let (fixture, mut harness) = setup("fleet-review", Some("dev-a"))?;
        let remote = fixture.remote();
        runs_on(&fixture, &mut harness, "dev-a", &remote.folder("U-1"))?;
        let folder = std::path::PathBuf::from(remote.folder("U-1"));
        let commit = [
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "work",
        ];
        core_git(&folder, &commit)?;
        let base = harness.base("U-1").ok_or("no base")?;
        let repo = fixture.0.join("repo");
        let handed = read_remote_hand_in(&remote, &repo, &fixture.0, "U-1", &base)?;
        let HandInRead::Commit(tip) = handed else {
            return Err(format!("not handed in: {handed:?}").into());
        };
        // The handed-in commit is empty; the trait's default would be an error.
        assert_eq!(harness.unit_diff("U-1", &tip)?, "");
        std::fs::remove_file(fixture.0.join("claude.seen"))?;
        let request = harness.request(Role::Reviewer, "U-1")?;
        let clone = fixture.0.join("units").join(format!("review-U-1-{}", request.number));
        let session = &request.session;
        assert_eq!(
            (session.device.as_str(), Path::new(&session.folder)),
            ("local", clone.as_path())
        );
        let (plan, parents) = (harness.local.parts().plan.clone(), harness.parents("U-1"));
        let started = kapel_sessions::start_reviewer(request, "demo", "U-1", &plan, &parents, &base, &tip)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        assert_eq!(seen(&fixture)?, clone.to_string_lossy());
        let head = core_git(&clone, &["rev-parse", "HEAD"])?;
        assert_eq!(String::from_utf8(head)?.trim(), tip);
        // A harness that remembers nothing finds no local unit folder, so it asks for a clone too.
        harness.on_ssh.clear();
        let again = harness.request(Role::Reviewer, "U-1")?;
        assert!(again.session.folder.ends_with(&format!("review-U-1-{}", again.number)));
        Ok(())
    }

    #[test]
    fn a_batch_reviewer_starts_in_the_project_repository_without_a_clone() -> Outcome {
        let (fixture, mut harness) = setup("fleet-batch", Some("dev-a"))?;
        let repo = fixture.0.join("repo");
        let request = harness.batch_request("U-1")?;
        assert_eq!(Path::new(&request.session.folder), repo);
        let (plan, parents) = (harness.local.parts().plan.clone(), harness.parents("U-1"));
        let review = BatchReview {
            unit_id: "U-1",
            parents: &parents,
            base: "b0",
            commit: "c1",
        };
        let started = start_batch_reviewer(request, "demo", &plan, &[review], &Additions::default())
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        assert_eq!(seen(&fixture)?, repo.to_string_lossy());
        Ok(())
    }

    #[test]
    fn the_needs_of_the_unit_in_its_plan_decide_the_pick() -> Outcome {
        let (_fixture, mut harness) = setup("fleet-needs", Some("dev-a"))?;
        let mut plan = harness.local.parts().plan.clone();
        for (needs, error) in [
            (r#"{"os":"windows"}"#, "no device can take the line of unit U-1 of demo"),
            (
                r#"{"gpu":"big"}"#,
                r#"the needs of unit U-1 are refused: Unknown { field: "gpu" }"#,
            ),
        ] {
            plan.units[0].needs = Some(needs.into());
            harness.replan(&plan);
            assert_eq!(harness.request(Role::Executor, "U-1").err(), Some(error.to_string()));
        }
        plan.units[0].needs = Some(r#"{"os":"linux","device":"dev-a"}"#.into());
        harness.replan(&plan);
        assert_eq!(harness.request(Role::Executor, "U-1")?.session.device, "dev-a");
        Ok(())
    }

    #[test]
    fn a_run_with_needs_waits_while_no_offered_device_fits_it() -> Outcome {
        let (_fixture, mut harness) = setup("fleet-wait", Some("dev-a"))?;
        let needs = |text| Requirements::from_json(text).map_err(|e| format!("{e:?}"));
        let linux = needs(r#"{"os":"linux"}"#)?;
        assert!(!harness.must_wait("U-1", &linux));
        assert!(harness.must_wait("U-1", &needs(r#"{"os":"windows"}"#)?));
        // A device that fits but is busy does not count.
        let mut busy = std::mem::take(&mut *harness.placer.offer());
        busy.min_free_cpu = 90;
        harness.placer.publish(busy);
        assert!(harness.must_wait("U-1", &linux));
        harness.placer.publish(Offer::default());
        assert!(harness.must_wait("U-1", &linux));
        assert!(!harness.must_wait("U-1", &Requirements::default()));
        Ok(())
    }

    #[test]
    fn a_unit_back_from_the_only_device_waits_until_it_is_confirmed_again() -> Outcome {
        let (fixture, harness) = setup("fleet-held", Some("dev-a"))?;
        let placer = harness.placer.clone();
        placer.offer().avoid.insert("U-1".into(), vec!["dev-a".into()]);
        let plan = harness.local.parts().plan.clone();
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let mut executor = SessionExecutor::new(harness, "demo".into(), plan, rules, None);
        let mut core = Core::open(&fixture.0.join("journal.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();
        let held = start_line(&mut core, "demo", &mut executor, "U-1").map_err(|e| format!("{e:?}"))?;
        assert_eq!(held, LineStart::Waiting(RunId(1)));
        let recorded = core.events_after(0).iter().skip(before);
        let kinds: Vec<_> = recorded.map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds, ["run_queued"]);
        placer.offer().avoid.clear();
        let later = start_waiting(&mut core, "demo", &mut executor, "U-1", RunId(1)).map_err(|e| format!("{e:?}"))?;
        assert_eq!(later, LineStart::Started(RunId(1)));
        assert_eq!(seen(&fixture)?, fixture.remote().folder("U-1"));
        Ok(())
    }

    #[test]
    fn a_unit_waits_once_the_picks_filled_the_places_of_the_only_device() -> Outcome {
        let (_fixture, mut harness) = setup("fleet-full", Some("dev-a"))?;
        harness.placer.offer().places.insert("dev-a".into(), 1);
        let needs = Requirements::default();
        assert!(!harness.must_wait("U-1", &needs));
        assert_eq!(harness.request(Role::Executor, "U-1")?.session.device, "dev-a");
        assert!(harness.must_wait("U-2", &needs));
        let refused = harness.request(Role::Executor, "U-1").err();
        assert_eq!(
            refused,
            Some("no device can take the line of unit U-1 of demo".to_string())
        );
        Ok(())
    }

    #[test]
    fn a_sub_center_stays_on_this_device_without_a_pick() -> Outcome {
        let (fixture, mut harness) = setup("fleet-center", None)?;
        let request = harness.request(Role::Center, "")?;
        assert_eq!(request.session.device, "local");
        let folder = request.session.folder.clone();
        let started =
            kapel_sessions::start_center(request, "demo", "", "lead".into()).map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        assert_eq!(seen(&fixture)?, folder);
        Ok(())
    }

    #[test]
    fn no_pick_and_a_pick_outside_the_fleet_are_errors() -> Outcome {
        for (name, offered, error) in [
            ("fleet-none", None, "no device can take the line of unit U-1 of demo"),
            (
                "fleet-ghost",
                Some("ghost"),
                "the picked device ghost is not in the fleet",
            ),
        ] {
            let (_fixture, mut harness) = setup(name, offered)?;
            assert_eq!(harness.request(Role::Executor, "U-1").err(), Some(error.to_string()));
            // The harness of the tests starts its numbers at 7.
            assert!(harness.local.take_asked("7").is_err());
        }
        Ok(())
    }
}
