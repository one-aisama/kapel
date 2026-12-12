//! The sandbox prefix and the gate of a remote device: prepare, steps, Windows (R-077, R-053, R-064, R-133).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use kapel_device::sshrun::{self, SshOutput};
use kapel_device::{Os, linux_script, quote_sh};
use kapel_gate::steps::{Gate, outcome_of};
use kapel_model::RunOutcome;
use kapel_project::localproject::launcher_unfit;
use kapel_runs::envrunners;
use kapel_runs::local::Step;
use kapel_runs::toolmiss::{REPORT_VAR, TOOL_MISSING_EXIT, read_report};

use crate::devlife::noted;
use crate::gatejudge::KnownJudge;
use crate::remoteclone::RemoteRepo;
use crate::remotedeps::{INSTALL_SECS, KILL_SECS, PYTHON_FAILED_EXIT, script_for};
use crate::remoteenvfit::{ENVIRONMENT_MISSING, PYTHON, environment_ready, held, missing_runner, unfit_reason};
use crate::remotelists::{drop_lists, gate_dir, make_lists};
use crate::remotemanifests::{Declared, Unread, read_declared};
use crate::remotesandbox::{list_words, sandbox_words};
use crate::remotestepjournal::Notes;
use crate::remotetools::{self, BANDIT_DIR, DONE, ESLINT_DIR};
use crate::stepoutput::JUDGED_BYTES;

/// How long the home question and the probe may take.
const SHORT_SECS: u64 = 120;
/// The longest the fetch of the cargo dependencies runs.
const FETCH_SECS: u64 = 600;
/// The limit of the prepare: every step its script can run, each to its end.
const PREPARE_SECS: u64 = FETCH_SECS + KILL_SECS + remotetools::SECS + INSTALL_SECS + SHORT_SECS;
/// The most bytes of a tool report read back from the device.
const REPORT_BYTES: usize = 4096;

/// One command on the device; a run that reached it is a sign of life of the device.
fn ssh(remote: &RemoteRepo, command: &str, limit: Duration) -> Result<SshOutput, kapel_device::sshchild::SshRunError> {
    noted(
        &remote.device.id,
        sshrun::run(&remote.device.target, command, b"", limit),
    )
}

/// The venv of the gate in `folder`: one per gate, so gates of one project never share it.
pub(crate) fn deps_folder(remote: &RemoteRepo, folder: &str) -> String {
    let gate = folder.rsplit('/').next().unwrap_or_default();
    format!("{}/{}.deps/{gate}", remote.device.root, remote.project)
}

/// The `node_modules` of the gate in `folder`: it lives in the install copy that `remotedeps` makes.
fn modules_folder(remote: &RemoteRepo, folder: &str) -> String {
    format!("{}-cache/node/node_modules", deps_folder(remote, folder))
}

/// The project store's folder of the check tools, shared by the gates of the project.
fn tools_folder(remote: &RemoteRepo) -> String {
    format!("{}/{}.tools", remote.device.root, remote.project)
}

/// The quoted sandbox words to put before a command run in `folder` on the device. `None` if
/// the device cannot be asked or the sandbox does not work: a step never runs unsandboxed. The list
/// folder is shown read-only and the list variables set when `lists` has any.
pub fn sandbox_prefix(remote: &RemoteRepo, folder: &str, lists: &[(String, String)]) -> Option<String> {
    let ask = |script: &str| -> Option<SshOutput> {
        let limit = Duration::from_secs(SHORT_SECS);
        ssh(remote, &linux_script(script), limit).ok()
    };
    let (root, project) = (&remote.device.root, &remote.project);
    let deps = deps_folder(remote, folder);
    let modules = modules_folder(remote, folder);
    let tools = tools_folder(remote);
    let (bandit, eslint) = (format!("{tools}/{BANDIT_DIR}"), format!("{tools}/{ESLINT_DIR}"));
    // After the home a newline starts the marks: `v` for a venv made whole, `n` for node_modules,
    // `b` and `e` for the installed bandit and eslint.
    let home = ask(&format!(
        r#"printf %s "$HOME"; test -f {}/done && printf '\nv'; test -d {} && printf '\nn'; test -f {}/{DONE} && printf '\nb'; test -f {}/{DONE} && printf '\ne'"#,
        quote_sh(&deps),
        quote_sh(&modules),
        quote_sh(&bandit),
        quote_sh(&eslint)
    ))?;
    let home = String::from_utf8(home.stdout).ok().filter(|home| !home.is_empty())?;
    let (home, marks) = home.split_once('\n').unwrap_or((&home, ""));
    let (venv, modules) = (
        marks.contains('v').then_some(deps.as_str()),
        marks.contains('n').then_some(modules.as_str()),
    );
    let (cargo, build) = (format!("{root}/{project}.cargo"), format!("{root}/{project}.build"));
    let shown = [(marks.contains('b'), &bandit), (marks.contains('e'), &eslint)];
    let shown: Vec<&str> = shown
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, path)| path.as_str())
        .collect();
    let wrap = sandbox_words(home, folder, &cargo, &build, venv, modules, &shown)?;
    let wrap = match gate_dir(lists) {
        Some(dir) => list_words(wrap, dir, lists)?,
        None => wrap,
    };
    let wrap = wrap.iter().map(|word| quote_sh(word)).collect::<Vec<_>>().join(" ");
    let make = format!("mkdir -p {} {}", quote_sh(&cargo), quote_sh(&build));
    let probe = ask(&format!(
        "{make} && cd {} && timeout -k {KILL_SECS} 30 {wrap} true",
        quote_sh(folder)
    ))?;
    (probe.code == 0).then_some(wrap)
}

/// Exit code of one step run in `folder` on the device; `None` is no result (R-064). A heavy step
/// goes through the limiter of the device; the connection is cut a little after the step's limit.
pub fn run_step(remote: &RemoteRepo, folder: &str, step: &Step) -> Option<i32> {
    run_step_noting(remote, folder, step, &[], (&mut None, &mut Printed::default()))
}

/// Why a step gave no text: its limiter was busy, or it did not run green or its output was cut.
#[derive(Debug, PartialEq)]
pub(crate) enum Miss {
    Busy,
    Failed(String),
}

/// What a step printed, whether its limiter answered busy and whether the kept text lost its start.
#[derive(Default)]
struct Printed {
    text: String,
    busy: bool,
    cut: bool,
}

/// What `step` printed when it ran green in `folder` on the device, after the prepare there. A heavy
/// step goes through the limiter of the device; a busy limiter is told apart from a failure, and an
/// output longer than the kept text is a failure so a list is never read from a part.
pub(crate) fn step_text(remote: &RemoteRepo, folder: &str, step: &Step) -> Result<String, Miss> {
    let mut printed = Printed::default();
    let code = if remote.os == Os::Windows {
        run_windows_step(remote, folder, step, &mut printed)
    } else {
        let runners = envrunners::named_by([step.run.as_str()]);
        let declared = read_declared(remote, folder).map_err(|unread| Miss::Failed(unread.to_string()))?;
        if !prepare(remote, folder, &runners, &declared) {
            return Err(Miss::Failed("the prepare did not succeed on the device".to_owned()));
        }
        if !environment_ready(remote, folder, !declared.is_empty() || !runners.is_empty()) {
            return Err(Miss::Failed(ENVIRONMENT_MISSING.to_owned()));
        }
        run_step_noting(remote, folder, step, &[], (&mut None, &mut printed))
    };
    match code {
        _ if printed.busy => Err(Miss::Busy),
        Some(0) if printed.cut => Err(Miss::Failed("the output is longer than the kept text".to_owned())),
        Some(0) => Ok(printed.text),
        _ => Err(Miss::Failed("the step did not run green on the device".to_owned())),
    }
}

/// Whether both streams of a step are longer than [`captured`] keeps.
fn is_cut(done: &SshOutput) -> bool {
    done.stdout.len() + 1 + done.stderr.len() > JUDGED_BYTES as usize
}

/// The last megabyte of both streams of a step, with a partial first line dropped (R-112).
fn captured(done: &SshOutput) -> String {
    let mut bytes = done.stdout.clone();
    bytes.extend_from_slice(b"\n");
    bytes.extend_from_slice(done.stderr.as_bytes());
    let cut = bytes.len().saturating_sub(JUDGED_BYTES as usize);
    let mut text = String::from_utf8_lossy(&bytes[cut..]).into_owned();
    if cut > 0 && bytes[cut - 1] != b'\n' {
        let whole = text.find('\n').map_or(text.len(), |end| end + 1);
        text.drain(..whole);
    }
    text
}

/// [`run_step`], and `missing` is `Some` with the tool names of the report file of the step when
/// it ended with the missing-tool code (R-064); `text` gets the output of the step.
fn run_step_noting(
    remote: &RemoteRepo,
    folder: &str,
    step: &Step,
    lists: &[(String, String)],
    (missing, text): (&mut Option<Vec<String>>, &mut Printed),
) -> Option<i32> {
    if step.timeout_secs == 0 {
        return None;
    }
    let wrap = sandbox_prefix(remote, folder, lists)?;
    let limiter = if step.heavy {
        remote.device.limiter.as_slice()
    } else {
        &[]
    };
    let words: String = limiter.iter().map(|word| format!("{} ", quote_sh(word))).collect();
    // The report lies in the build area of the device, which the sandbox lets the step write.
    let name = folder.rsplit('/').next().unwrap_or(folder);
    let report = quote_sh(&format!(
        "{}/{}.build/{name}.report",
        remote.device.root, remote.project
    ));
    let script = format!(
        "exec 2>&1; rm -f {report}; cd {} && {words}timeout -k {KILL_SECS} {} {wrap} bash -c {}",
        quote_sh(folder),
        step.timeout_secs,
        quote_sh(&format!("export {REPORT_VAR}={report}; set -o pipefail; {}", step.run))
    );
    let limit = Duration::from_secs(step.timeout_secs.saturating_add(SHORT_SECS));
    let done = ssh(remote, &linux_script(&script), limit).ok()?;
    let code = done.code;
    let busy = !limiter.is_empty() && code == remote.device.busy_code;
    *text = Printed {
        text: captured(&done),
        busy,
        cut: is_cut(&done),
    };
    *missing = (!busy && code == TOOL_MISSING_EXIT).then(|| read_back(remote, &report));
    // 124 is a timeout, 128+N a signal, 255 a lost connection.
    (!matches!(code, 124 | TOOL_MISSING_EXIT | 129..=192 | 255) && !busy).then_some(code)
}

/// The tool names of the report file `report` on the device, read with a size limit; none if it
/// cannot be read.
fn read_back(remote: &RemoteRepo, report: &str) -> Vec<String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Only a plain file: the step could have put a link or a pipe there.
    let script = format!(
        "test -f {report} && test ! -L {report} && head -c {REPORT_BYTES} -- {report} 2>/dev/null; rm -f {report}"
    );
    let limit = Duration::from_secs(SHORT_SECS);
    let Ok(done) = sshrun::run(&remote.device.target, &linux_script(&script), b"", limit) else {
        return Vec::new();
    };
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let local = std::env::temp_dir().join(format!("kapel-report-{}-{number}", std::process::id()));
    let written = std::fs::OpenOptions::new().write(true).create_new(true).open(&local);
    let names = written
        .and_then(|mut file| std::io::Write::write_all(&mut file, &done.stdout))
        .map(|()| read_report(&local));
    drop(std::fs::remove_file(&local));
    names.unwrap_or_default()
}

/// One prepare of a cargo project in `folder`, outside the sandbox and the limiter (R-077): the
/// fetch of its dependencies and the gate environment with the `runners`. `false` if it cannot be
/// asked or does not succeed.
fn prepare(remote: &RemoteRepo, folder: &str, runners: &[&str], declared: &Declared) -> bool {
    prepare_exit(remote, folder, runners, declared) == Some(0)
}

/// [`prepare`] with the exit code of the script; `None` if the device cannot be asked.
fn prepare_exit(remote: &RemoteRepo, folder: &str, runners: &[&str], declared: &Declared) -> Option<i32> {
    crate::remotelock::give(remote, folder, &deps_folder(remote, folder), declared);
    let script = prepare_script(remote, folder, runners, declared);
    let done = ssh(remote, &linux_script(&script), Duration::from_secs(PREPARE_SECS));
    done.ok().map(|done| done.code)
}

fn prepare_script(remote: &RemoteRepo, folder: &str, runners: &[&str], declared: &Declared) -> String {
    let cargo = format!("{}/{}.cargo", remote.device.root, remote.project);
    // From `/`, never the project: cargo and rustup read config and toolchain files of the
    // working directory, which would run the agent's code outside the sandbox.
    let dir = quote_sh(folder);
    let venv = deps_folder(remote, folder);
    format!(
        "cd / && {} D={dir}; if test -f \"$D/Cargo.toml\"; then for n in Cargo.toml Cargo.lock target; do test -L \"$D/$n\" && exit 1; done; L=; test -f \"$D/Cargo.lock\" && L=--locked; CARGO_CACHE_RUSTC_INFO=0 CARGO_HOME={} CARGO_NET_GIT_FETCH_WITH_CLI=true GIT_ALLOW_PROTOCOL=https:ssh timeout -k {KILL_SECS} {FETCH_SECS} cargo fetch --manifest-path \"$D/Cargo.toml\" $L || exit 1; fi; {}",
        remotetools::script(folder, &tools_folder(remote), "/usr/bin/python3"),
        quote_sh(&cargo),
        script_for(folder, &venv, PYTHON, runners, declared)
    )
}

/// Exit code of one step on a Windows device, which has no sandbox; `None` is no result.
fn run_windows_step(remote: &RemoteRepo, folder: &str, step: &Step, text: &mut Printed) -> Option<i32> {
    let bad = |text: &str| launcher_unfit(text).is_some();
    if step.timeout_secs == 0 || bad(&step.run) || bad(folder) {
        return None;
    }
    let limiter = if step.heavy {
        remote.device.limiter.as_slice()
    } else {
        &[]
    };
    let words: String = limiter.iter().map(|word| format!("{word} ")).collect();
    let command = format!("cd /d \"{folder}\" && {words}cmd /d /s /c \"{}\" 2>&1", step.run);
    let limit = Duration::from_secs(step.timeout_secs);
    let done = sshrun::run(&remote.device.target, &command, b"", limit).ok()?;
    let code = done.code;
    let busy = !limiter.is_empty() && code == remote.device.busy_code;
    *text = Printed {
        text: captured(&done),
        busy,
        cut: is_cut(&done),
    };
    (!busy).then_some(code)
}

/// Exit code of [`declares_dependencies`] when the folder holds a manifest of dependencies.
const DECLARED_EXIT: i32 = 7;

/// Whether the folder on a Windows device holds a Python manifest or a `package.json`; with no
/// Windows prepare yet (R-110), the steps there would run without their dependencies.
fn declares_dependencies(remote: &RemoteRepo, folder: &str) -> bool {
    let names = "pyproject.toml uv.lock requirements*.txt package.json";
    let command = format!("cd /d \"{folder}\" && for %f in ({names}) do @if exist %f exit {DECLARED_EXIT}");
    let done = sshrun::run(&remote.device.target, &command, b"", Duration::from_secs(SHORT_SECS));
    done.is_ok_and(|done| done.code == DECLARED_EXIT)
}

/// Why a gate in `folder` on a Windows device has no result, when it has none (R-064, R-110).
fn windows_no_result(remote: &RemoteRepo, folder: &str) -> Option<&'static str> {
    if launcher_unfit(folder).is_some() {
        return Some("the folder name cannot be passed to the Windows launcher");
    }
    declares_dependencies(remote, folder).then_some("project dependencies are not installed on Windows")
}

/// The gate of `steps` (each with its mark for Windows) in `folder` on the device. It stops at
/// the first step that is not green. On Linux a cargo project is prepared first and the venv made
/// with the runners the steps run; on Windows a step without the mark has no result (R-064, R-133).
/// Once `cancel` is set nothing further starts, neither the prepare nor a step, and the rest has no
/// result (R-055). The second part is the sorted names of the tools that steps reported missing or
/// whose runner the venv lacks. With `judge`, the output of each step is judged: red judged green
/// counts as exit 0 and the gate goes on, exit 0 judged red is red; the notes go to standard error
/// (R-112). `notes` get the end of each step's output and why the device cannot make the environment.
pub(crate) fn remote_gate_noting(
    remote: &RemoteRepo,
    folder: &str,
    steps: &[(Step, bool)],
    (cancel, judge): (&AtomicBool, Option<&KnownJudge>),
    notes: &mut Notes,
) -> (Gate, Vec<String>) {
    let mut gate = Gate::planned(steps.iter().map(|(step, _)| step.name.as_str()));
    let windows = remote.os == Os::Windows;
    let mut tools = Vec::new();
    let runners = if windows {
        Vec::new()
    } else {
        envrunners::named_by(steps.iter().map(|(step, _)| step.run.as_str()))
    };
    if cancel.load(Ordering::Relaxed) {
        return (gate, tools);
    }
    if !windows {
        let declared = match read_declared(remote, folder) {
            Ok(declared) => declared,
            Err(Unread::Refused(why)) => {
                notes.unfit = Some(Unread::Refused(why).to_string());
                return (gate, tools);
            }
            Err(Unread::Device) => return (gate, tools),
        };
        let exit = prepare_exit(remote, folder, &runners, &declared);
        if exit != Some(0) {
            if exit == Some(PYTHON_FAILED_EXIT) {
                notes.unfit = unfit_reason(remote, folder, &runners, PYTHON);
            }
            return (gate, tools);
        }
        if !environment_ready(remote, folder, !declared.is_empty() || !runners.is_empty()) {
            notes.unfit = Some(ENVIRONMENT_MISSING.to_owned());
            return (gate, tools);
        }
        notes.made = !runners.is_empty();
    }
    // Not red: the project's dependencies are not installed on Windows (R-110).
    if let Some(reason) = windows.then(|| windows_no_result(remote, folder)).flatten() {
        eprintln!("kapel: no result of the gate in {folder:?}: {reason}");
        return (gate, tools);
    }
    let Some(held) = (if runners.is_empty() {
        Some(Vec::new())
    } else {
        held(remote, folder, &runners)
    }) else {
        return (gate, tools);
    };
    // Made outside the sandbox with the network, after the prepare, before any step.
    let lists = if windows || cancel.load(Ordering::Relaxed) {
        Vec::new()
    } else {
        make_lists(remote, folder, cancel)
    };
    for (result, (step, marked)) in gate.steps.iter_mut().zip(steps) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let (mut missing, mut text) = (None, Printed::default());
        let lacking = missing_runner(&step.run, &held).filter(|_| !windows);
        result.exit = match (windows, marked) {
            _ if lacking.is_some() => None,
            (false, _) => run_step_noting(remote, folder, step, &lists, (&mut missing, &mut text)),
            (true, true) => run_windows_step(remote, folder, step, &mut text),
            (true, false) => None,
        };
        if let Some((green, _, note)) = judge.and_then(|by| {
            let said = (text.text.as_str(), text.cut);
            by.judge_step((&step.name, &step.run), result.exit, said)
        }) {
            eprintln!("kapel: {note}");
            match (green, result.exit) {
                (true, Some(code)) if code != 0 => result.exit = Some(0),
                (false, Some(0)) => result.exit = Some(1),
                _ => {}
            }
        }
        if !text.busy && !text.text.is_empty() {
            notes.ended(&step.name, result.exit, &text.text);
        }
        if let Some(runner) = lacking {
            notes.lacked(&step.name, runner);
            tools.push(runner.to_owned());
        }
        let reported = missing.is_some() || lacking.is_some();
        let named = lacking.is_some() || missing.as_ref().is_some_and(|names| !names.is_empty());
        if named && result.exit.is_none() {
            notes.missed_tool(&step.name);
        }
        tools.extend(missing.unwrap_or_default());
        if outcome_of(result.exit) != RunOutcome::Green && !reported {
            break;
        }
    }
    drop_lists(remote, &lists);
    tools.sort();
    tools.dedup();
    (gate, tools)
}

/// [`remote_gate_noting`] that keeps no notes.
#[cfg(all(test, unix))]
pub(crate) fn remote_gate(
    remote: &RemoteRepo,
    folder: &str,
    steps: &[(Step, bool)],
    cancel: &AtomicBool,
    judge: Option<&KnownJudge>,
) -> (Gate, Vec<String>) {
    remote_gate_noting(remote, folder, steps, (cancel, judge), &mut Notes::default())
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod tests {
    use super::*;
    use crate::remotestepjournal;
    use kapel_core::core::Core;
    use kapel_device::sshconfig::SshDevice;
    use kapel_device::{DeviceId, Kind, Os, SshTarget};
    use kapel_wire::inbox::waiting_from_events;
    use std::path::Path;

    /// The remote of a stand-in ssh that answers by the content of the command: the home question
    /// gets `home`, any other command is logged and ends with `probe`.
    pub(crate) fn remote(dir: &Path, home: &str, probe: &str) -> RemoteRepo {
        let script = format!(
            "for last; do :; done; case \"$last\" in *'printf %s \"$HOME\"'*) printf %s '{home}';; *'for n in pyproject.toml'*) echo fetched >> '{0}/fetches'; cat '{0}/fetch' 2>/dev/null; true;; *) printf '%s\\n' \"$last\" >> '{0}/log'; {probe};; esac",
            dir.display()
        );
        let ssh = dir.join("ssh");
        // A child sh writes the script, so this process never holds it open for writing.
        let written = std::process::Command::new("sh")
            .args(["-c", r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod +x "$1""#, "sh"])
            .arg(&ssh)
            .arg(script)
            .status()
            .unwrap();
        assert!(written.success());
        let target = SshTarget::new("builder", "host.example", dir.join("key"), None).unwrap();
        let device = SshDevice {
            id: DeviceId::new("dev-a").unwrap(),
            target: target.with_program(ssh.to_str().unwrap()),
            root: "/srv/root".into(),
            projects: vec!["proj-a".into()],
            env_version: "0.1".into(),
            kind: Kind::Own,
            limiter: vec![],
            busy_code: 78,
        };
        RemoteRepo {
            device,
            os: Os::Linux,
            project: "proj-a".into(),
        }
    }

    pub(crate) fn temp(name: &str) -> kapel_model::testdir::TestDir {
        kapel_model::testdir::TestDir::new(&format!("remoterun-{name}")).unwrap()
    }

    #[test]
    fn a_good_sandbox_gives_the_quoted_words() {
        let dir = temp("good");
        let prefix = sandbox_prefix(&remote(&dir, "/home/u", "exit 0"), "/srv/root/proj-a/U-1", &[]).unwrap();
        assert!(prefix.starts_with("'env' '-i' "), "{prefix}");
        assert!(prefix.ends_with(" '--'"), "{prefix}");
    }

    #[test]
    fn a_failing_probe_gives_none() {
        let dir = temp("probe");
        assert_eq!(
            sandbox_prefix(&remote(&dir, "/home/u", "exit 1"), "/srv/root/proj-a/U-1", &[]),
            None
        );
    }

    #[test]
    fn a_lost_connection_gives_none() {
        let dir = temp("lost");
        assert_eq!(
            sandbox_prefix(&remote(&dir, "/home/u", "exit 255"), "/srv/root/proj-a/U-1", &[]),
            None
        );
        let lost = remote(&dir, "", "exit 0");
        assert_eq!(sandbox_prefix(&lost, "/srv/root/proj-a/U-1", &[]), None);
    }

    #[test]
    fn the_probe_is_the_only_command_sent_after_the_home_question() {
        let dir = temp("order");
        sandbox_prefix(&remote(&dir, "/home/u", "exit 0"), "/srv/root/proj-a/U-1", &[]);
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert_eq!(log.lines().count(), 1, "{log}");
        assert!(log.contains("timeout -k 5 30 ") && log.contains("mkdir -p"), "{log}");
    }

    fn step(heavy: bool, timeout_secs: u64) -> Step {
        Step {
            name: "s".into(),
            run: "echo it's".into(),
            heavy,
            timeout_secs,
        }
    }

    /// A remote whose probe passes and whose step ends with `code`.
    fn ending(dir: &Path, code: i32) -> RemoteRepo {
        remote(
            dir,
            "/home/u",
            &format!("case \"$last\" in *mkdir*) exit 0;; esac; exit {code}"),
        )
    }

    #[test]
    fn a_step_is_green_or_red_by_its_code() {
        let dir = temp("codes");
        let folder = "/srv/root/proj-a/U-1";
        assert_eq!(run_step(&ending(&dir, 0), folder, &step(false, 60)), Some(0));
        assert_eq!(run_step(&ending(&dir, 1), folder, &step(false, 60)), Some(1));
    }

    #[test]
    fn a_timeout_or_a_signal_is_no_result() {
        let dir = temp("signal");
        let folder = "/srv/root/proj-a/U-1";
        for code in [124, 137, 255] {
            assert_eq!(run_step(&ending(&dir, code), folder, &step(false, 60)), None, "{code}");
        }
    }

    #[test]
    fn the_missing_tool_code_is_no_result_and_the_later_step_runs() {
        let dir = temp("missing");
        let folder = "/srv/root/proj-a/U-1";
        let probe = format!("case \"$last\" in *pipefail*) exit {TOOL_MISSING_EXIT};; esac; exit 0");
        let remote = remote(&dir, "/home/u", &probe);
        assert_eq!(run_step(&remote, folder, &step(false, 60)), None);
        let steps = [(step(false, 60), false), (step(false, 60), false)];
        let (gate, _) = remote_gate(&remote, folder, &steps, &AtomicBool::default(), None);
        assert_eq!(gate.steps.iter().map(|s| s.exit).collect::<Vec<_>>(), [None, None]);
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert_eq!(log.lines().filter(|line| line.contains("echo it")).count(), 3, "{log}");
    }

    #[test]
    fn the_busy_code_is_no_result_only_with_the_limiter() {
        let dir = temp("busy");
        let folder = "/srv/root/proj-a/U-1";
        let mut busy = ending(&dir, 78);
        assert_eq!(run_step(&busy, folder, &step(true, 60)), Some(78));
        busy.device.limiter = vec!["limit".into(), "--".into()];
        assert_eq!(run_step(&busy, folder, &step(true, 60)), None);
        assert_eq!(run_step(&busy, folder, &step(false, 60)), Some(78));
    }

    #[test]
    fn the_limiter_words_come_first_only_for_a_heavy_step() {
        let dir = temp("words");
        let mut remote = ending(&dir, 0);
        remote.device.limiter = vec!["limit".into(), "--".into()];
        let folder = "/srv/root/proj-a/U-1";
        run_step(&remote, folder, &step(true, 60));
        run_step(&remote, folder, &step(false, 60));
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        let runs: Vec<&str> = log.lines().filter(|line| !line.contains("mkdir")).collect();
        assert_eq!(runs.len(), 2, "{log}");
        let (limit, timeout) = (runs[0].find("limit"), runs[0].find("timeout -k 5 60 "));
        assert!(limit.is_some() && limit < timeout, "{log}");
        assert!(
            !runs[1].contains("limit") && runs[1].contains("&& timeout -k 5 60 "),
            "{log}"
        );
    }

    #[test]
    fn a_step_on_a_device_runs_with_pipefail() {
        let dir = temp("pipefail");
        run_step(&ending(&dir, 0), "/srv/root/proj-a/U-1", &step(false, 60));
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(log.contains("set -o pipefail; echo it"), "{log}");
    }

    #[test]
    fn a_zero_timeout_sends_nothing() {
        let dir = temp("zero");
        assert_eq!(run_step(&ending(&dir, 0), "/srv/root/proj-a/U-1", &step(true, 0)), None);
        assert!(!dir.join("log").exists());
    }

    #[test]
    fn a_windows_step_not_marked_is_no_result_and_nothing_is_sent() {
        let dir = temp("unmarked");
        let mut remote = ending(&dir, 0);
        remote.os = Os::Windows;
        let (gate, _) = remote_gate(
            &remote,
            "C:/w/U-1",
            &[(step(false, 60), false), (step(false, 60), true)],
            &AtomicBool::default(),
            None,
        );
        assert_eq!(gate.steps.iter().map(|s| s.exit).collect::<Vec<_>>(), [None, None]);
        let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        assert!(!log.contains("cmd /d /s /c"), "{log}");
    }

    #[test]
    fn a_windows_gate_of_declared_dependencies_is_no_result() {
        let dir = temp("windeps");
        let probe = "case \"$last\" in *'exit 7'*) exit 7;; esac; exit 0";
        let mut remote = remote(&dir, "/home/u", probe);
        remote.os = Os::Windows;
        let steps = [(step(false, 60), true)];
        let (gate, _) = remote_gate(&remote, "C:/w/U-1", &steps, &AtomicBool::default(), None);
        assert_eq!(gate.outcome(), RunOutcome::NoResult);
        assert_eq!(
            windows_no_result(&remote, "C:/w/U-1"),
            Some("project dependencies are not installed on Windows")
        );
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(!log.contains("echo it's"), "{log}");
    }

    #[test]
    fn a_marked_windows_step_is_green_or_red_by_its_code() {
        let dir = temp("marked");
        let mut remote = ending(&dir, 0);
        remote.os = Os::Windows;
        let marked = [(step(false, 60), true)];
        assert_eq!(
            remote_gate(&remote, "C:/w/U-1", &marked, &AtomicBool::default(), None)
                .0
                .outcome(),
            RunOutcome::Green
        );
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(
            log.contains("cd /d \"C:/w/U-1\" && cmd /d /s /c \"echo it's\""),
            "{log}"
        );
        let mut red = ending(&dir, 1);
        red.os = Os::Windows;
        assert_eq!(
            remote_gate(&red, "C:/w/U-1", &marked, &AtomicBool::default(), None)
                .0
                .outcome(),
            RunOutcome::Red
        );
        let quoted = Step {
            run: "echo \"x\"".into(),
            ..step(false, 60)
        };
        assert_eq!(
            remote_gate(&remote, "C:/w/U-1", &[(quoted, true)], &AtomicBool::default(), None)
                .0
                .steps[0]
                .exit,
            None
        );
    }

    #[test]
    fn a_cancelled_gate_sends_neither_the_prepare_nor_a_step() {
        let dir = temp("cancelled");
        let steps = [(step(false, 60), false), (step(false, 60), false)];
        let (gate, _) = remote_gate(
            &ending(&dir, 0),
            "/srv/root/proj-a/U-1",
            &steps,
            &AtomicBool::new(true),
            None,
        );
        assert_eq!(gate.steps.iter().map(|s| s.exit).collect::<Vec<_>>(), [None, None]);
        assert!(!dir.join("log").exists());
    }

    #[test]
    fn a_failed_prepare_is_no_result_and_no_step_is_sent() {
        let dir = temp("prepare");
        let probe = "case \"$last\" in *'cargo fetch'*) exit 1;; esac; exit 0";
        let remote = remote(&dir, "/home/u", probe);
        let gate = remote_gate(
            &remote,
            "/srv/root/proj-a/U-1",
            &[(step(false, 60), false)],
            &AtomicBool::default(),
            None,
        );
        assert_eq!(gate.0.outcome(), RunOutcome::NoResult);
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(!log.contains("bash -c"), "{log}");
        assert!(
            log.contains("cargo fetch") && log.contains("/srv/root/proj-a.cargo"),
            "{log}"
        );
        assert!(
            log.contains("cd / &&") && log.contains("--manifest-path") && !log.contains("cd '/srv"),
            "{log}"
        );
    }

    #[test]
    fn a_missing_tool_report_is_read_back_and_a_step_without_one_gives_none() {
        let dir = temp("report");
        let folder = "/srv/root/proj-a/U-1";
        let report = format!(
            "printf 'missing-tool: bandit\\nmissing-tool: uv\\n' > '{}/rep'",
            dir.display()
        );
        let probe = |write: &str| {
            let read = format!("cat '{}/rep'", dir.display());
            format!(
                "case \"$last\" in *mkdir*) exit 0;; *'head -c'*) {read};; *pipefail*) {write}; exit {TOOL_MISSING_EXIT};; esac; exit 0"
            )
        };
        let steps = [(step(false, 60), false)];
        let (gate, tools) = remote_gate(
            &remote(&dir, "/home/u", &probe(&report)),
            folder,
            &steps,
            &AtomicBool::default(),
            None,
        );
        assert_eq!(
            (gate.outcome(), tools),
            (RunOutcome::NoResult, vec!["bandit".to_owned(), "uv".to_owned()])
        );
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(
            log.contains("export KAPEL_TOOL_REPORT=") && log.contains("/srv/root/proj-a.build/U-1.report"),
            "{log}"
        );
        std::fs::remove_file(dir.join("rep")).unwrap();
        let (_, none) = remote_gate(
            &remote(&dir, "/home/u", &probe("true")),
            folder,
            &steps,
            &AtomicBool::default(),
            None,
        );
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn a_report_that_is_a_link_or_not_a_plain_file_gives_no_names() {
        let dir = temp("link");
        let probe = format!(
            "case \"$last\" in *mkdir*) exit 0;; *'head -c'*) case \"$last\" in *'test -f'*'test ! -L'*) exit 1;; esac; cat '{}/rep';; *pipefail*) exit {TOOL_MISSING_EXIT};; esac; exit 0",
            dir.display()
        );
        std::fs::write(dir.join("rep"), "missing-tool: uv\n").unwrap();
        let steps = [(step(false, 60), false)];
        let (_, none) = remote_gate(
            &remote(&dir, "/home/u", &probe),
            "/srv/root/proj-a/U-1",
            &steps,
            &AtomicBool::default(),
            None,
        );
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn a_failed_python_install_is_no_result_and_a_venv_goes_to_the_sandbox() {
        let dir = temp("deps");
        let steps = [(step(false, 60), false)];
        let probe = "case \"$last\" in *'venv \"$V\"'*) exit 1;; esac; exit 0";
        let (gate, _) = remote_gate(
            &remote(&dir, "/home/u", probe),
            "/srv/root/proj-a/U-1",
            &steps,
            &AtomicBool::default(),
            None,
        );
        assert_eq!(gate.outcome(), RunOutcome::NoResult);
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(log.contains("V=") && log.contains("/srv/root/proj-a.deps/U-1"), "{log}");
        let prefix = sandbox_prefix(&remote(&dir, "/home/u\nvn", "exit 0"), "/srv/root/proj-a/U-1", &[]).unwrap();
        assert!(
            prefix.contains("'/srv/root/proj-a.deps/U-1' '/srv/root/proj-a.deps/U-1'"),
            "{prefix}"
        );
        let modules = "'/srv/root/proj-a.deps/U-1-cache/node/node_modules' '/srv/root/proj-a/U-1/node_modules'";
        assert!(prefix.contains(modules), "{prefix}");
    }

    #[test]
    fn prepare_installs_the_tools_and_marked_tools_reach_the_sandbox() {
        let dir = temp("tools");
        assert!(prepare(
            &remote(&dir, "/home/u", "exit 0"),
            "/srv/root/proj-a/U-1",
            &[],
            &Declared::default()
        ));
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(log.contains("--require-hashes") && log.contains("npm ci"), "{log}");
        let prefix = sandbox_prefix(&remote(&dir, "/home/u\nbe", "exit 0"), "/srv/root/proj-a/U-1", &[]).unwrap();
        for part in [
            "'/srv/root/proj-a.tools/bandit-1.9.4' '/srv/root/proj-a.tools/bandit-1.9.4'",
            "'/srv/root/proj-a.tools/eslint-10.15.0' '/srv/root/proj-a.tools/eslint-10.15.0'",
            "KAPEL_ESLINT_CONFIG",
        ] {
            assert!(prefix.contains(part), "{part} {prefix}");
        }
    }

    #[test]
    fn a_failed_cargo_fetch_ends_the_prepare() {
        let dir = temp("cargo");
        let (bin, folder) = (dir.join("bin"), dir.join("folder"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("Cargo.toml"), "").unwrap();
        std::fs::write(bin.join("cargo"), "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(bin.join("cargo"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let probe = format!("PATH='{}':$PATH; exec sh -c \"$last\"", bin.display());
        assert!(!prepare(
            &remote(&dir, "/home/u", &probe),
            folder.to_str().unwrap(),
            &[],
            &Declared::default()
        ));
    }

    /// The gate of two steps whose first one prints `out` on stdout, `err` on stderr and ends with
    /// `code`, judged with the known red `a`; the exits of the steps and the log.
    fn judged(dir: &Path, os: Os, (out, err, code): (&str, &str, i32)) -> (Vec<Option<i32>>, String) {
        let probe = format!("case \"$last\" in *mkdir*) exit 0;; esac; echo '{out}'; echo '{err}' >&2; exit {code}");
        let mut remote = remote(dir, "/home/u", &probe);
        remote.os = os;
        let judge = KnownJudge {
            known: Some(kapel_gate::knownred::KnownRed::from_names(&["a".to_owned()])),
            ..KnownJudge::default()
        };
        let steps = [(step(false, 60), true), (step(false, 60), true)];
        let (gate, _) = remote_gate(&remote, "/srv/x", &steps, &AtomicBool::default(), Some(&judge));
        let log = std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        (gate.steps.iter().map(|s| s.exit).collect(), log)
    }

    #[test]
    fn a_red_step_judged_green_goes_on_and_exit_0_judged_red_is_red() {
        for os in [Os::Linux, Os::Windows] {
            let dir = temp("judged");
            let (exits, log) = judged(&dir, os, ("test-outcome: a | fail", "", 1));
            assert_eq!(exits[0], Some(0), "{os:?}");
            assert!(
                log.lines().filter(|line| line.contains("echo it")).count() >= 2,
                "{log}"
            );
            // The new failure is told on stderr only, and the step exits 0.
            let dir = temp("judged-red");
            let (exits, _) = judged(&dir, os, ("", "test-outcome: b | fail", 0));
            assert_eq!(exits[0], Some(1), "{os:?}");
        }
    }

    #[test]
    fn the_output_is_the_last_megabyte_without_a_partial_first_line() {
        // `2 * filler + 13` bytes in all: the cut is 3 (on a line boundary) or 5 (inside a line).
        for (filler, first) in [
            (JUDGED_BYTES as usize / 2 - 5, "bbbbb\ny\n"),
            (JUDGED_BYTES as usize / 2 - 4, "y\n"),
        ] {
            let done = SshOutput {
                code: 0,
                stdout: format!("aa\nbbbbb\n{}end", "y\n".repeat(filler)).into_bytes(),
                stderr: String::new(),
            };
            let text = captured(&done);
            assert!(text.starts_with(first) && text.ends_with("end\n"), "{}", &text[..12]);
            assert!(text.len() <= JUDGED_BYTES as usize);
        }
    }

    #[test]
    fn a_text_longer_than_the_kept_output_is_a_miss_and_a_whole_one_is_the_text() {
        let dir = temp("textcut");
        let long = format!(
            "case \"$last\" in *mkdir*) exit 0;; esac; head -c {} /dev/zero | tr '\\0' x; echo",
            JUDGED_BYTES
        );
        let folder = "/srv/root/proj-a/U-1";
        let miss = step_text(&remote(&dir, "/home/u", &long), folder, &step(false, 60));
        assert!(matches!(miss, Err(Miss::Failed(_))), "{miss:?}");
        let short = "case \"$last\" in *mkdir*) exit 0;; esac; echo a; echo b";
        let text = step_text(&remote(&dir, "/home/u", short), folder, &step(false, 60));
        assert_eq!(text.as_deref(), Ok("a\nb\n\n"));
    }

    #[test]
    fn a_busy_limiter_is_told_apart_from_a_failed_step() {
        let dir = temp("textbusy");
        let folder = "/srv/root/proj-a/U-1";
        let probe = "case \"$last\" in *mkdir*) exit 0;; esac; exit 78";
        let mut busy = remote(&dir, "/home/u", probe);
        busy.device.limiter = vec!["limiter".to_owned()];
        assert_eq!(step_text(&busy, folder, &step(true, 60)), Err(Miss::Busy));
        let plain = remote(&dir, "/home/u", probe);
        assert!(matches!(
            step_text(&plain, folder, &step(true, 60)),
            Err(Miss::Failed(_))
        ));
    }

    #[test]
    fn a_windows_step_sends_stderr_into_stdout_so_a_long_one_is_kept() {
        let dir = temp("winerr");
        let long = "head -c 2500 /dev/zero | tr '\\0' x; echo";
        let probe = format!(
            "case \"$last\" in *mkdir*) exit 0;; *'2>&1'*) exec 2>&1;; esac; echo 'test-outcome: b | fail' >&2; {long} >&2; echo 'test-outcome: a | fail' >&2; exit 1"
        );
        let mut remote = remote(&dir, "/home/u", &probe);
        remote.os = Os::Windows;
        let judge = KnownJudge {
            known: Some(kapel_gate::knownred::KnownRed::from_names(&["a".to_owned()])),
            ..KnownJudge::default()
        };
        let steps = [(step(false, 60), true)];
        let (gate, _) = remote_gate(&remote, "/srv/x", &steps, &AtomicBool::default(), Some(&judge));
        assert_eq!(gate.steps[0].exit, Some(1));
    }

    fn lint(run: &str) -> (Step, bool) {
        let step = Step {
            name: "lint".into(),
            run: run.into(),
            ..step(false, 60)
        };
        (step, false)
    }

    /// The gate of `steps` on a stand-in device whose probe is `probe`, with its notes.
    fn noted(dir: &Path, probe: &str, steps: &[(Step, bool)]) -> (Gate, Vec<String>, Notes) {
        let mut notes = Notes::default();
        let remote = remote(dir, "/home/u", probe);
        let cancel = AtomicBool::default();
        let (gate, tools) = remote_gate_noting(&remote, "/srv/root/proj-a/U-1", steps, (&cancel, None), &mut notes);
        (gate, tools, notes)
    }

    #[test]
    fn a_project_whose_environment_is_missing_has_no_result_and_the_reason_and_a_whole_one_runs() {
        let dir = temp("env-missing");
        std::fs::write(dir.join("fetch"), "requirements.txt 5\ndemo\n").unwrap();
        let steps = [lint("echo plain")];
        let missing = "case \"$last\" in *'done && test -d'*) exit 1;; esac; exit 0";
        let (gate, _, notes) = noted(&dir, missing, &steps);
        assert_eq!(gate.steps[0].exit, None);
        assert_eq!(notes.unfit.as_deref(), Some(ENVIRONMENT_MISSING));
        let (gate, _, notes) = noted(&dir, "exit 0", &steps);
        assert_eq!((gate.steps[0].exit, notes.unfit), (Some(0), None));
    }

    #[test]
    fn a_manifest_the_install_refuses_has_no_result_and_says_so() {
        let dir = temp("manifest-refused");
        std::fs::write(dir.join("fetch"), "requirements.txt 8\n-e ../x\n").unwrap();
        let (gate, _, notes) = noted(&dir, "exit 0", &[lint("echo plain")]);
        assert_eq!(gate.steps[0].exit, None);
        assert!(
            notes
                .unfit
                .as_deref()
                .is_some_and(|why| why.contains("requirements.txt: line 1")),
            "{:?}",
            notes.unfit
        );
    }

    #[test]
    fn each_step_that_ran_keeps_its_exit_and_the_end_of_its_output() {
        let dir = temp("ends");
        let probe = "case \"$last\" in *mkdir*) exit 0;; *'echo green'*) echo all green; exit 0;; *pipefail*) echo E501 too long; exit 1;; esac; exit 0";
        let first = Step {
            name: "build".into(),
            run: "echo green".into(),
            ..step(false, 60)
        };
        let (gate, _, notes) = noted(&dir, probe, &[(first, false), lint("echo lint")]);
        assert_eq!(gate.outcome(), RunOutcome::Red);
        let ends: Vec<_> = notes.ends.iter().map(|end| (end.step.as_str(), end.exit)).collect();
        assert_eq!(ends, [("build", Some(0)), ("lint", Some(1))]);
        assert!(notes.ends[0].tail.contains("all green"), "{:?}", notes.ends[0].tail);
        assert!(notes.ends[1].tail.contains("E501 too long"), "{:?}", notes.ends[1].tail);
    }

    #[test]
    fn a_busy_limiter_keeps_no_end_and_a_step_not_run_none() {
        let dir = temp("busy-ends");
        let mut busy = ending(&dir, 78);
        busy.device.limiter = vec!["limit".into(), "--".into()];
        let heavy = Step {
            heavy: true,
            ..lint("echo lint").0
        };
        let mut notes = Notes::default();
        let steps = [(heavy, false), lint("echo later")];
        let cancel = AtomicBool::default();
        remote_gate_noting(&busy, "/srv/root/proj-a/U-1", &steps, (&cancel, None), &mut notes);
        assert!(notes.ends.is_empty());
    }

    #[test]
    fn a_step_whose_runner_the_venv_lacks_is_a_missing_tool_and_does_not_run() {
        let dir = temp("lacking");
        let held = |held: &str| {
            format!(
                "case \"$last\" in *mkdir*) exit 0;; *'for r in'*) echo '{held}'; exit 0;; *pipefail*) echo ran; exit 0;; esac; exit 0"
            )
        };
        let steps = [lint("ruff check .")];
        let (gate, tools, notes) = noted(&dir, &held("pytest"), &steps);
        assert_eq!((gate.steps[0].exit, tools), (None, vec!["ruff".to_owned()]));
        let texts: Vec<_> = notes
            .unstarted
            .iter()
            .map(|missed| (missed.step.as_str(), missed.text.as_str()))
            .collect();
        assert_eq!(texts, [("lint", "ruff is not in the gate environment")]);
        assert!(notes.ends.is_empty());
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(!log.contains("ruff check"), "{log}");
        let (gate, tools, notes) = noted(&temp("held"), &held("ruff"), &steps);
        assert_eq!(
            (gate.steps[0].exit, tools.len(), notes.unstarted.len()),
            (Some(0), 0, 0)
        );
    }

    #[test]
    fn a_missing_tool_exit_with_an_empty_report_still_tells_the_owner() {
        let dir = temp("unnamed");
        let probe = format!(
            "case \"$last\" in *mkdir*|*'head -c'*) exit 0;; *pipefail*) echo boom; exit {TOOL_MISSING_EXIT};; esac; exit 0"
        );
        let (_, tools, notes) = noted(&dir, &probe, &[lint("echo lint")]);
        assert!(tools.is_empty(), "{tools:?}");
        let mut core = Core::open(&dir.join("j.jsonl")).unwrap();
        remotestepjournal::journal(&mut core, "demo", ("U-1", "abc"), notes.ends);
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].title.starts_with("Gate has no result: U-1, step lint"));
    }

    #[test]
    fn a_gate_and_a_single_step_read_the_manifests_from_the_device_once() {
        let gate = temp("once-gate");
        std::fs::write(gate.join("fetch"), "requirements.txt 5\ndemo\n").unwrap();
        noted(&gate, "exit 0", &[lint("echo plain"), lint("echo again")]);
        let single = temp("once-step");
        std::fs::write(single.join("fetch"), "requirements.txt 5\ndemo\n").unwrap();
        let probe = "case \"$last\" in *mkdir*) exit 0;; esac; exit 0";
        let text = step_text(
            &remote(&single, "/home/u", probe),
            "/srv/root/proj-a/U-1",
            &step(false, 60),
        );
        assert!(text.is_ok(), "{text:?}");
        for dir in [gate, single] {
            assert_eq!(std::fs::read_to_string(dir.join("fetches")).unwrap(), "fetched\n");
        }
    }

    #[test]
    fn every_step_of_every_path_of_the_prepare_fits_inside_its_limit() {
        for (uv, locked, steps) in [(true, false, 8), (false, true, 9)] {
            let dir = temp(if uv { "budget-uv" } else { "budget-pip" });
            let mut remote = remote(&dir, "/home/u", "exit 0");
            remote.device.root = dir.to_str().unwrap().into();
            let folder = dir.join("unit");
            std::fs::create_dir_all(&folder).unwrap();
            for name in ["pyproject.toml", "package.json", "Cargo.toml"] {
                std::fs::write(folder.join(name), "").unwrap();
            }
            std::fs::write(folder.join("requirements.txt"), "demo==1\n").unwrap();
            let folder = folder.to_str().unwrap();
            let cache = format!("{}-cache", deps_folder(&remote, folder));
            std::fs::create_dir_all(&cache).unwrap();
            if locked {
                std::fs::write(format!("{cache}/locked"), "demo==1\n").unwrap();
            }
            crate::remotedeps::tests::stand_in_steps(&dir, uv);
            let declared = Declared {
                all: "demo==1\n".into(),
                beside: "demo==1\n".into(),
                ..Declared::default()
            };
            let script = prepare_script(&remote, folder, &["pytest"], &declared);
            let spent = crate::remotedeps::tests::spent(&dir, &script);
            assert_eq!(spent.len(), steps, "{uv} {spent:?}");
            assert!(spent.iter().sum::<u64>() <= PREPARE_SECS - SHORT_SECS, "{spent:?}");
        }
    }

    #[test]
    fn no_script_for_a_device_writes_the_kill_wait_itself() {
        for source in [
            include_str!("remotedeps.rs"),
            include_str!("remotetools.rs"),
            include_str!("remoterun.rs"),
        ] {
            let product = source.split("#[cfg(test)]").next().unwrap_or_default();
            let waits: Vec<_> = product.split("timeout -k ").skip(1).collect();
            assert!(!waits.is_empty());
            for wait in waits {
                assert!(!wait.starts_with(|first: char| first.is_ascii_digit()), "{wait:.40}");
            }
        }
    }

    #[test]
    fn the_prepare_gets_the_runners_the_steps_run() {
        let dir = temp("runners");
        let steps = [lint("pytest -q && ruff check ."), lint("echo plain")];
        noted(&dir, "exit 1", &steps);
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert!(log.contains("R=") && log.contains("pytest ruff"), "{log}");
    }

    fn prepare_ending(code: i32, reason: &str) -> String {
        format!(
            "case \"$last\" in *'import ensurepip'*) echo '{reason}'; exit 0;; *'cargo fetch'*) exit {code};; esac; exit 0"
        )
    }

    #[test]
    fn only_a_failure_of_the_python_part_of_the_prepare_says_the_device_is_unfit() {
        let steps = [lint("ruff check .")];
        for (name, code, reason) in [
            ("python", PYTHON_FAILED_EXIT, "the device has no python3"),
            (
                "venv",
                PYTHON_FAILED_EXIT,
                "the python3 of the device has no venv module",
            ),
            (
                "install",
                PYTHON_FAILED_EXIT,
                "the Python environment could not be installed on the device",
            ),
        ] {
            let (gate, _, notes) = noted(&temp(name), &prepare_ending(code, reason), &steps);
            assert_eq!(gate.outcome(), RunOutcome::NoResult);
            assert_eq!(notes.unfit.as_deref(), Some(reason));
        }
        for (name, code) in [("cargo", 1), ("npm", 1), ("ssh", 255)] {
            let (gate, _, notes) = noted(&temp(name), &prepare_ending(code, "the device has no python3"), &steps);
            assert_eq!(gate.outcome(), RunOutcome::NoResult);
            assert_eq!(notes.unfit, None, "{name}");
        }
    }
}
