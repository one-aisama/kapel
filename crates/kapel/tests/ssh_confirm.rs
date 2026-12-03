//! An ssh device whose check is rejected gets no unit from `kapel serve --device` (R-062).
#![cfg(target_os = "linux")]

use kapel::localdevices::connect_device;
use kapel::remoteclone::RemoteRepo;
use kapel::serve::{ServeOptions, build_with, with_ssh_desk};
use kapel_core::core::Core;
use kapel_device::{Os, parse_ssh_devices};
use std::path::{Path, PathBuf};
use std::process::Command;

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "2"
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
    { id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" },
]
"#;

/// A stand-in claude that names its version, answers every prompt and does no work.
const CLAUDE: &str = r#"#!/bin/sh
if [ "$1" = --version ]; then echo 2.1.0; exit 0; fi
while read -r line; do
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"ok"}'
done
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Writes an executable script from a child, so that no writer of it is open in this process when it is run.
fn script(path: &Path, text: &str) -> R {
    let write = r#"printf '%s\n' "$1" > "$2" && chmod +x "$2""#;
    let mut command = Command::new("sh");
    assert!(command.args(["-c", write, "sh", text]).arg(path).status()?.success());
    Ok(())
}

/// The sample project in a git repository, and a stand-in ssh that runs its command on this machine
/// with a home of its own, whose program folder holds the stand-in programs.
fn sample(dir: &Dir) -> R {
    let (repo, home) = (dir.0.join("repo"), dir.0.join("home"));
    let programs = home.join(".local/bin");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    std::fs::create_dir_all(&programs)?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "start"],
    ] {
        let git = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        let mut command = Command::new("git");
        assert!(command.arg("-C").arg(&repo).args(git).args(args).status()?.success());
    }
    script(&programs.join("claude"), CLAUDE)?;
    for name in ["bwrap", "cargo", "socat"] {
        script(&programs.join(name), &format!("#!/bin/sh\necho '{name} version 1.0'"))?;
    }
    let ssh = format!(
        "#!/bin/sh\nfor last; do :; done\nHOME='{}' exec sh -c \"$last\"",
        home.display()
    );
    script(&dir.0.join("ssh"), &ssh)
}

#[test]
fn a_rejected_ssh_device_gets_no_unit_until_its_check_is_confirmed() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-ssh-confirm-{}", std::process::id())));
    sample(&dir)?;
    let at = |name: &str| dir.0.join(name).display().to_string();
    let devices = format!(
        "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nkey = '{}'\nssh = '{}'\n\
         root = '{}'\nprojects = ['sample']\nenv_version = '2'\nkind = 'own'\n",
        at("key"),
        at("ssh"),
        at("root")
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let pinned = |pin: &str| format!("claude_version = '{pin}'\n{devices}");
    let refused = connect_device(&mut core, &pinned("2.0.0"), "dev-a", "sample");
    let error = refused.err().ok_or("the check passed")?;
    assert!(error.contains("not the pinned version"), "{error}");

    let device = parse_ssh_devices(&devices)?.pop().ok_or("no device")?;
    let remote = RemoteRepo {
        device,
        os: Os::Linux,
        project: "sample".into(),
    };
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: format!("usage_assumed_percent = 10\n{devices}"),
        claude: at("home/.local/bin/claude"),
    };
    let driver = build_with(&mut core, options, None, Some(remote))?;
    let mut driver = with_ssh_desk(&mut core, driver, "sample", &devices, "dev-a")?;
    for _ in 0..4 {
        let turn = format!("{:?}", driver.turn(&mut core));
        assert!(!turn.contains("Started { unit"), "{turn}");
    }
    let events = core.events_after(0).iter().map(|r| r.event());
    let rejected: Vec<_> = events.filter(|e| e.kind == "device_rejected").collect();
    let [event] = rejected.as_slice() else {
        return Err(format!("{rejected:?}").into());
    };
    assert_eq!(event.device.as_deref(), Some("dev-a"));

    connect_device(&mut core, &pinned("2.1.0"), "dev-a", "sample")?;
    let turn = format!("{:?}", driver.turn(&mut core));
    assert!(turn.contains(r#"Started { unit: "U-1""#), "{turn}");
    Ok(())
}
