//! Local runner: the run limiter of the local machine config and gate steps run under it (R-053).

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

use kapel_gate::steps::Gate;
use serde::Deserialize;

use crate::envcommands::give_commands;
use crate::envrunners;
use crate::failures;
use crate::host::Host;
#[cfg(test)]
use crate::listfetch::Request;
#[cfg(not(test))]
use crate::listfetch::curl_fetch;
use crate::listfetch::{Lists, fetch_lists, has_deps, put};
use crate::listkeep::{keep, kept};
use crate::prepare::{Prepare, finish};
use crate::pydeps::fingerprint;
use crate::pylist;
use crate::sandbox::{BuildDir, Sandbox};
use crate::stacktools::absent_tool;
use crate::store::ProjectStore;
use crate::storeuse::StoreLock;
use crate::toolinstall::add_clippy;
#[cfg(not(test))]
use crate::toolinstall::{install_bandit, install_c8, install_coverage, install_eslint};
use crate::toolmiss::{REPORT_VAR, TOOL_MISSING_EXIT, read_report};
use crate::winstep;

/// File that a step through a limiter creates first; without it the step never started.
const STARTED_MARKER: &str = ".kapel-step-started";

/// File that gets the stderr of a step through a limiter, to keep the limiter's own error text.
const LIMITER_STDERR: &str = ".kapel-limiter-stderr";

/// How many bytes of the end of [`LIMITER_STDERR`] are kept.
const UNSTARTED_TEXT_BYTES: u64 = 2000;

/// How the text of a step that did not start begins when the limiter was busy.
pub const LIMITER_BUSY: &str = "the run limiter is busy";

/// How the journaled output of a step that did not start begins.
pub const NOT_STARTED: &str = "step did not start: ";

/// Stands for an empty reason of a step that did not start.
const NOTHING_PRINTED: &str = "nothing was printed";

/// What is told of a gate with no result when no prepare said anything.
const UNPREPARED_TEXT: &str = "the sandbox or a prepare of the gate could not run";

/// Exit code by which the limiter says it is busy, unless the config names another.
const DEFAULT_BUSY_CODE: i32 = 78;

/// How often a running step looks at the cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// Time limit of each prepare of a gate.
const PREPARE_TIMEOUT_SECS: u64 = 600;

/// How much of the end of a failed prepare's output is handed back.
const PREPARE_OUTPUT_BYTES: u64 = 64 * 1024;

/// What cargo 1.98 says when `--locked` forbids a change that the lock file needs.
const LOCK_REFUSAL: &str = "because --locked was passed";

/// The run limiter of this machine.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Limiter {
    /// Command prefix; empty means that runs start directly. What it sets stays with it: the
    /// sandbox of a step starts from a clean environment.
    #[serde(rename = "limiter")]
    pub prefix: Vec<String>,
    /// Environment variables for the limiter; a step does not see them.
    #[serde(rename = "limiter_env")]
    pub env: BTreeMap<String, String>,
    /// Exit code that means the limiter is busy.
    #[serde(rename = "limiter_busy_code")]
    pub busy_code: i32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            prefix: Vec::new(),
            env: BTreeMap::new(),
            busy_code: DEFAULT_BUSY_CODE,
        }
    }
}

/// Parses the limiter from the config text; other keys are ignored.
pub fn parse_limiter(config_text: &str) -> Result<Limiter, toml::de::Error> {
    toml::from_str(config_text)
}

/// One declared step of a gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    /// Script text for `bash -c`; on Windows for `cmd.exe`.
    pub run: String,
    /// A heavy step goes through the run limiter.
    pub heavy: bool,
    /// Time limit; 0 means that the step is not run.
    pub timeout_secs: u64,
}

/// [`run_gate_in`] with the default sandbox.
pub fn run_gate(folder: &Path, steps: &[Step], limiter: &Limiter) -> Gate {
    run_gate_in(folder, steps, limiter, &Sandbox::default())
}

/// Runs the steps in `folder` in order, each inside `sandbox` (R-077), and stops after the
/// first one that is not green. The result is read from exit codes only (R-058). A step never
/// runs outside the sandbox: if the sandbox cannot be used, there is no result. On Windows the
/// sandbox is the gate user of `sandbox.windows`; on other systems but Linux there is none.
///
/// Before the first step, and only if the sandbox can be used, every prepare of the sandbox
/// runs once, outside the sandbox and not through the limiter. If one does not succeed, no
/// step is started and there is no result, except as [`run_gate_report`] says.
///
/// With a prepare, a cargo project gets from the store of its project the cargo home for
/// the prepares and the steps, and as `CARGO_TARGET_DIR` the build folder that all gates of
/// the project reuse; what the sandbox names is kept. If the store cannot be had, there is
/// no result.
///
/// Until the gate returns it holds the store's lock against removal; no lock, no result. A
/// build folder of the store that the gate uses is marked as used at the start and after the
/// last step. A caller that names both the cargo home and the build folder gets no store, so
/// no lock.
///
/// With [`Prepare::Dependencies`], the dependencies a Python project declares are installed
/// into the project store before the steps, which get the venv, and so are those of a
/// `package.json`, whose `node_modules` the steps get; Linux only. If that fails, or there is no
/// store, no step runs and the gate has no result.
///
/// With [`Prepare::Lists`], the advisory and registry lists of the folder's dependencies are
/// then fetched outside the sandbox, and `KAPEL_ADVISORY_LIST` and `KAPEL_REGISTRY_LIST` name
/// those that could be made. Each fetched list is kept in the project store, made for it if need
/// be; one that could not be fetched is taken from there if at most 7 days old, and a kept
/// registry list sets `KAPEL_REGISTRY_LIST_KEPT` (R-158). A list that cannot be had changes no
/// result by itself.
///
/// With [`Prepare::Lists`], a Python project without `bandit` on the host path gets one
/// installed into the project store (R-158), made for it if need be; not on Windows. Likewise a
/// folder with `package.json` and no eslint of its own, if the host path has `node` and `npm`:
/// `KAPEL_ESLINT` names the program and `KAPEL_ESLINT_CONFIG` the default config.
///
/// With a build folder, `KAPEL_TOOL_REPORT` names the report file of each step. A
/// step that exits with [`TOOL_MISSING_EXIT`] has no result, and the later steps still run.
pub fn run_gate_in(folder: &Path, steps: &[Step], limiter: &Limiter, sandbox: &Sandbox) -> Gate {
    run_gate_report(folder, steps, limiter, sandbox).gate
}

/// A gate and what its failed prepare said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateRun {
    pub gate: Gate,
    /// The end of the output of a prepare that failed with an exit code, or why a list could
    /// not be had or an analyser could not be installed.
    pub prepare_output: Option<String>,
    /// Steps that were killed by a signal or could not be executed or found.
    pub crashed: Vec<Crashed>,
    /// The limiter said it was busy, so the step that went through it did not run (R-072).
    pub limiter_busy: bool,
    /// Steps that did not start, with the end of the stderr of the limiter, or why the sandbox or
    /// a prepare left the gate without a result (R-058).
    pub unstarted: Vec<Unstarted>,
    /// The tools that the steps reported as missing: sorted and unique.
    pub missing_tools: Vec<String>,
    /// The steps that have no result because a tool they need is missing.
    pub missing_steps: Vec<String>,
}

/// A step that did not start, with what the limiter or a prepare said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unstarted {
    pub step: String,
    pub text: String,
}

/// A step whose process crashed (R-117); the gate result does not change because of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crashed {
    pub step: String,
    pub exit: i32,
}

/// [`run_gate_in`], with the output of a failed prepare. With a project store, failures in a
/// row on the same manifest and lock are counted; from [`failures::RED_AFTER`] on, the first
/// step gets the prepare's exit code, although it did not start (R-077). It gets it at once
/// when that output shows that the lock file needs a change that cargo was told not to make.
pub fn run_gate_report(folder: &Path, steps: &[Step], limiter: &Limiter, sandbox: &Sandbox) -> GateRun {
    run_gate_cancellable(folder, steps, limiter, sandbox, None)
}

/// [`run_gate_report`] that can be stopped (R-055). Once `cancel` is set, the process group
/// of the running step is killed and no further step starts. Such a step has no result and
/// is not a crash.
pub fn run_gate_cancellable(
    folder: &Path,
    steps: &[Step],
    limiter: &Limiter,
    sandbox: &Sandbox,
    cancel: Option<&AtomicBool>,
) -> GateRun {
    run_gate_telling(folder, steps, limiter, sandbox, cancel, None)
}

/// [`run_gate_cancellable`] that sends the name of each step to `started` just before the step
/// starts (R-104). A step with no time limit, or one after a cancel, is not told. A receiver
/// that is gone changes nothing.
pub fn run_gate_telling(
    folder: &Path,
    steps: &[Step],
    limiter: &Limiter,
    sandbox: &Sandbox,
    cancel: Option<&AtomicBool>,
    started: Option<&Sender<String>>,
) -> GateRun {
    let mut run = GateRun {
        gate: Gate::planned(steps.iter().map(|step| step.name.as_str())),
        prepare_output: None,
        crashed: Vec::new(),
        limiter_busy: false,
        unstarted: Vec::new(),
        missing_tools: Vec::new(),
        missing_steps: Vec::new(),
    };
    if steps.is_empty() {
        return run;
    }
    // The lock in `in_use` is held until this function returns.
    let named = envrunners::named_by(steps.iter().map(|step| step.run.as_str()));
    let Some((sandbox, in_use)) = &of_project(folder, sandbox, !named.is_empty()) else {
        return run;
    };
    let store = in_use.as_ref().map(|(store, _lock)| store);
    mark_build(sandbox, store);
    let ready = prepared(folder, sandbox, store).and_then(|()| {
        with_dependencies(folder, sandbox, store, &named, cancel, cfg!(windows)).map_err(|reason| Unprepared {
            red: None,
            output: Some(reason),
        })
    });
    let sandbox = match ready {
        Ok(ready) => ready,
        Err(failed) => {
            if let Some(first) = run.gate.steps.first_mut() {
                first.exit = failed.red;
                // Without a red code the gate has no result, so it has to say why.
                if failed.red.is_none() {
                    let text = failed.output.clone();
                    run.unstarted.push(Unstarted {
                        step: first.name.clone(),
                        text: text
                            .filter(|text| !text.trim().is_empty())
                            .unwrap_or_else(|| UNPREPARED_TEXT.to_owned()),
                    });
                }
            }
            run.prepare_output = failed.output;
            return run;
        }
    };
    let sandbox = &sandbox;
    let (mut listed, lists, mut reasons) = with_lists(folder, sandbox, store, cancel);
    reasons.extend(with_analysers(folder, &mut listed, store, cancel));
    reasons.extend(with_clippy(folder, sandbox, cancel));
    if let Some(venv) = &sandbox.venv {
        reasons.extend(give_commands(venv).err());
    }
    run.prepare_output = (!reasons.is_empty()).then(|| reasons.join("\n"));
    for (step, result) in steps.iter().zip(&mut run.gate.steps) {
        let (crashed, busy, unstarted) = (&mut run.crashed, &mut run.limiter_busy, &mut run.unstarted);
        if let Some(started) = started.filter(|_| step.timeout_secs != 0 && !is_set(cancel)) {
            drop(started.send(step.name.clone()));
        }
        let (told, report) = with_report(&listed);
        let named_before = run.missing_tools.len();
        let mut tool_missing = false;
        let told_back = (crashed, busy, unstarted, &mut tool_missing, &mut run.missing_tools);
        result.exit = exit_of(folder, step, limiter, &told, cancel, told_back);
        if let Some(report) = report {
            run.missing_tools.extend(taken_report(&report));
        }
        if tool_missing && run.missing_tools.len() > named_before {
            run.missing_steps.push(step.name.clone());
        }
        // A missing tool says nothing about the commit, so a later step can still be red.
        if result.exit != Some(0) && !tool_missing {
            break;
        }
    }
    if let Some(lists) = lists {
        remove_lists(&lists);
    }
    run.missing_tools.sort();
    run.missing_tools.dedup();
    mark_build(sandbox, store);
    run
}

/// `sandbox` with the venv and the `node_modules` of the dependencies that `folder` declares,
/// installed into the project store outside the sandbox; the error is why they cannot be had.
/// Those of the caller are kept.
fn with_dependencies(
    folder: &Path,
    sandbox: &Sandbox,
    store: Option<&ProjectStore>,
    named: &[&str],
    cancel: Option<&AtomicBool>,
    windows: bool,
) -> Result<Sandbox, String> {
    let mut own = sandbox.clone();
    // There is no Windows prepare yet: a step there would run without its dependencies (R-110).
    let declared = !matches!(fingerprint(folder), Ok(None)) || declares_npm(folder);
    if windows && sandbox.prepare.contains(&Prepare::Dependencies) && declared {
        return Err("project dependencies are not installed on Windows".to_owned());
    }
    let wanted = cfg!(target_os = "linux") && sandbox.prepare.contains(&Prepare::Dependencies) && !is_set(cancel);
    let store = store.filter(|store| out_of_reach(store.root(), folder, sandbox));
    let deps = store.map(|store| store.root().join("deps"));
    if let Some(deps) = deps.as_deref().filter(|_| wanted && own.venv.is_none()) {
        named.iter().for_each(|runner| drop(envrunners::want(deps, runner)));
    }
    let runners = deps.as_deref().is_some_and(|deps| !envrunners::wanted(deps).is_empty());
    let declares = !matches!(fingerprint(folder), Ok(None)) || runners;
    let python = wanted && own.venv.is_none() && may_install() && declares;
    let node = wanted && own.node_modules.is_none() && declares_npm(folder);
    if !python && !node {
        return Ok(own);
    }
    let failed = |kind: &str, reason: &str| format!("the {kind} dependencies could not be installed: {reason}");
    let kind = if python { "Python" } else { "npm" };
    let deps = deps.ok_or_else(|| failed(kind, "no project store out of reach of the steps"))?;
    let deadline = Instant::now() + Duration::from_secs(PREPARE_TIMEOUT_SECS);
    let run = |command: &mut Command, deadline: Instant| (!is_set(cancel)).then(|| finish(command, deadline)).flatten();
    if python {
        crate::pylock::judge_committed(folder, &deps, &sandbox.host, deadline);
        let synced = pylist::sync(folder, &deps, &sandbox.host, deadline, run);
        own.venv = synced.map_err(|reason| failed("Python", &reason))?;
    }
    if node {
        let installed = npm_install(folder, &deps, &sandbox.host, deadline, run);
        own.node_modules = installed.map_err(|reason| failed("npm", &reason))?;
    }
    Ok(own)
}

/// Whether the `package.json` of `folder` declares dependencies, or is one that the install has
/// to refuse.
fn declares_npm(folder: &Path) -> bool {
    let path = folder.join("package.json");
    let Ok(found) = fs::symlink_metadata(&path) else {
        return false;
    };
    let read = found.is_file().then(|| crate::boundedread::read(&path).ok()).flatten();
    let json = read.and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    json.is_none_or(|json| {
        let declares = |key: &str| json[key].as_object().is_some_and(|names| !names.is_empty());
        declares("dependencies") || declares("devDependencies")
    })
}

#[cfg(not(test))]
use crate::npmdeps::install_deps as npm_install;

/// The injected installer of a test, in the place of npm.
#[cfg(test)]
fn npm_install(
    _: &Path,
    deps: &Path,
    _: &Host,
    _: Instant,
    _: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<Option<PathBuf>, String> {
    INSTALL.get()("npm", deps).map(Some)
}

#[cfg(not(test))]
fn may_install() -> bool {
    true
}

#[cfg(test)]
thread_local! {
    /// Set by a test whose dependencies need no network; no other test installs any.
    static MAY_INSTALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn may_install() -> bool {
    MAY_INSTALL.get()
}

/// `sandbox` with the variables of the lists had for `folder`, the folder made for them, and why
/// a list is lacking. The folder is made in the build folder only: a step is not shown the store.
fn with_lists(
    folder: &Path,
    sandbox: &Sandbox,
    store: Option<&ProjectStore>,
    cancel: Option<&AtomicBool>,
) -> (Sandbox, Option<PathBuf>, Vec<String>) {
    let mut listed = sandbox.clone();
    let root = sandbox.build.as_ref().map(|build| &build.path);
    let wanted = sandbox.prepare.contains(&Prepare::Lists) && !is_set(cancel);
    let Some(dest) = root.filter(|_| wanted).and_then(|root| lists_folder(root)) else {
        return (listed, None, Vec::new());
    };
    let mut lists = lists_of(folder, &dest, &sandbox.host, cancel);
    let mut reasons = Vec::new();
    if has_deps(folder) {
        let store = store.filter(|store| out_of_reach(store.root(), folder, sandbox));
        let each = [("advisory", &mut lists.advisory), ("registry", &mut lists.registry)];
        for (kind, list) in each {
            let name = format!("{kind}.txt");
            if let Some(path) = list {
                // A list that cannot be kept still serves this gate.
                drop(store.map(|store| keep(path, store.root(), &name)));
                continue;
            }
            let old = store.and_then(|store| kept(store.root(), &name, SystemTime::now()));
            let bytes = old.and_then(|old| fs::read(old).ok());
            *list = bytes.and_then(|bytes| put(dest.join(&name), &bytes));
            if list.is_none() {
                let reason = format!("the {kind} list could not be fetched and none of at most 7 days is kept");
                reasons.push(reason);
            } else if kind == "registry" {
                listed
                    .vars
                    .insert("KAPEL_REGISTRY_LIST_KEPT".to_owned(), "1".to_owned());
            }
        }
    }
    // No list, no folder: the build folder stays as it was.
    if lists.advisory.is_none() && lists.registry.is_none() {
        remove_lists(&dest);
    }
    let named = [
        ("KAPEL_ADVISORY_LIST", lists.advisory),
        ("KAPEL_REGISTRY_LIST", lists.registry),
    ];
    for (name, path) in named {
        if let Some(path) = path.as_ref().and_then(|path| path.to_str()) {
            listed.vars.insert(name.to_owned(), path.to_owned());
        }
    }
    (listed, Some(dest), reasons)
}

/// Whether the store at `root` lies outside every folder that a step can write.
fn out_of_reach(root: &Path, folder: &Path, sandbox: &Sandbox) -> bool {
    let Ok(root) = fs::canonicalize(root) else {
        return false;
    };
    let build = sandbox.build.as_ref().map(|build| build.path.as_path());
    let written = [Some(folder), build, sandbox.cargo_home.as_deref()];
    let mut written = written
        .into_iter()
        .flatten()
        .filter_map(|path| fs::canonicalize(path).ok());
    !written.any(|path| root.starts_with(path))
}

/// Whether `folder` is a Python project, as the static analysis check sees it.
fn is_python(folder: &Path) -> bool {
    let manifest = |name: &str| {
        matches!(name, "pyproject.toml" | "setup.py" | "setup.cfg")
            || (name.starts_with("requirements") && name.ends_with(".txt"))
    };
    fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.file_name().to_str().is_some_and(manifest) && entry.file_type().is_ok_and(|found| found.is_file())
        })
    })
}

/// Whether `folder` holds a `package.json`.
fn is_node(folder: &Path) -> bool {
    fs::symlink_metadata(folder.join("package.json")).is_ok_and(|found| found.is_file())
}

/// Gives `sandbox` the `bandit` and the eslint that the project lacks; why one cannot be had.
fn with_analysers(
    folder: &Path,
    sandbox: &mut Sandbox,
    store: Option<&ProjectStore>,
    cancel: Option<&AtomicBool>,
) -> Vec<String> {
    // A Windows step is not given the tools folder.
    let wanted = !cfg!(windows) && sandbox.prepare.contains(&Prepare::Lists) && !is_set(cancel);
    let Some(tools) = store.filter(|_| wanted).map(|store| store.root().join("tools")) else {
        return Vec::new();
    };
    // What lies in a writable folder could be changed by a step.
    let build = sandbox.build.as_ref();
    if tools.starts_with(folder) || build.is_some_and(|build| tools.starts_with(&build.path)) {
        return Vec::new();
    }
    let host = sandbox.host.clone();
    let on_path = |name| std::env::split_paths(&host.path).any(|path| path.join(name).is_file());
    let mut reasons = Vec::new();
    if is_python(folder) && !on_path("bandit") {
        match install("bandit", &tools, &host, cancel) {
            Ok(bin) => sandbox.tools = Some(bin),
            Err(reason) => reasons.push(format!("bandit could not be installed: {reason}")),
        }
    }
    // The project's own synced environment holds it: one interpreter for coverage and the tests.
    let env = sandbox.venv.clone().filter(|_| is_python(folder));
    if let Err(reason) = env.map_or(Ok(PathBuf::new()), |venv| install("coverage", &venv, &host, cancel)) {
        reasons.push(format!("coverage could not be installed: {reason}"));
    }
    // The installed `node_modules` take the place of a missing or empty folder only.
    let place = folder.join("node_modules");
    let empty = fs::read_dir(&place).map_or(true, |mut entries| entries.next().is_none());
    let modules = sandbox.node_modules.as_ref().filter(|_| empty).unwrap_or(&place);
    let own = modules.join(".bin/eslint").is_file();
    if is_node(folder) && !own && on_path("node") && on_path("npm") {
        match install("eslint", &tools, &host, cancel) {
            Ok(copy) => {
                let named = [
                    ("KAPEL_ESLINT", "node_modules/.bin/eslint"),
                    ("KAPEL_ESLINT_CONFIG", "eslint.config.mjs"),
                ];
                for (name, file) in named {
                    if let Some(path) = copy.join(file).to_str() {
                        sandbox.vars.insert(name.to_owned(), path.to_owned());
                    }
                }
                sandbox.shown = Some(copy);
            }
            Err(reason) => reasons.push(format!("eslint could not be installed: {reason}")),
        }
    }
    // The coverage script of a TypeScript project runs the c8 it finds on `PATH` (npx does not look there).
    if is_node(folder) && !modules.join(".bin/c8").is_file() && on_path("node") && on_path("npm") {
        match install("c8", &tools, &host, cancel) {
            Ok(copy) => {
                let path = std::env::join_paths(
                    std::iter::once(copy.join("node_modules/.bin")).chain(std::env::split_paths(&host.path)),
                );
                if let Ok(path) = path {
                    sandbox
                        .vars
                        .insert("PATH".to_owned(), path.to_string_lossy().into_owned());
                    sandbox.shown = Some(tools.clone());
                }
            }
            Err(reason) => reasons.push(format!("c8 could not be installed: {reason}")),
        }
    }
    reasons
}

/// Adds clippy to the toolchain of a Rust project that lacks it; why it cannot be added.
fn with_clippy(folder: &Path, sandbox: &Sandbox, cancel: Option<&AtomicBool>) -> Option<String> {
    let wanted = sandbox.prepare.contains(&Prepare::Lists) && !is_set(cancel);
    let mut host = sandbox.host.clone();
    let rustup = if cfg!(windows) { "rustup.exe" } else { "rustup" };
    let found = std::env::split_paths(&host.path).any(|path| path.join(rustup).is_file());
    if !wanted || !found || !folder.join("Cargo.toml").is_file() {
        return None;
    }
    // The cargo home that the steps see.
    if let Some(cargo_home) = &sandbox.cargo_home {
        host.cargo_home.clone_from(cargo_home);
    }
    let deadline = Instant::now() + Duration::from_secs(PREPARE_TIMEOUT_SECS);
    let added = add_clippy(folder, &host, deadline, |command, deadline| {
        (!is_set(cancel)).then(|| run_clippy(command, deadline)).flatten()
    });
    added.err().map(|reason| format!("clippy could not be added: {reason}"))
}

#[cfg(not(test))]
fn run_clippy(command: &mut Command, deadline: Instant) -> Option<Output> {
    finish(command, deadline)
}

#[cfg(test)]
thread_local! {
    /// The commands for clippy in a test: no test changes a toolchain of the device.
    static CLIPPY: std::cell::Cell<fn(&Command) -> Option<Output>> = const {
        std::cell::Cell::new(|_| {
            Some(Output {
                status: ExitStatus::default(),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        })
    };
}

#[cfg(test)]
fn run_clippy(command: &mut Command, _: Instant) -> Option<Output> {
    CLIPPY.get()(command)
}

/// [`install_bandit`], [`install_coverage`] (`tools` is then the environment) or [`install_eslint`], as `tool` names, over the network, until the time
/// limit of a prepare or a cancel.
#[cfg(not(test))]
fn install(tool: &str, tools: &Path, host: &Host, cancel: Option<&AtomicBool>) -> Result<PathBuf, String> {
    let deadline = Instant::now() + Duration::from_secs(PREPARE_TIMEOUT_SECS);
    let run = |command: &mut Command, deadline: Instant| (!is_set(cancel)).then(|| finish(command, deadline)).flatten();
    if tool == "eslint" {
        install_eslint(tools, host, deadline, run)
    } else if tool == "c8" {
        install_c8(tools, host, deadline, run)
    } else if tool == "coverage" {
        install_coverage(tools, host, deadline, run)
    } else {
        install_bandit(tools, host, deadline, run)
    }
}

#[cfg(test)]
type Installer = fn(&str, &Path) -> Result<PathBuf, String>;

#[cfg(test)]
thread_local! {
    /// The installer of a test: no test reaches the network.
    static INSTALL: std::cell::Cell<Installer> = const { std::cell::Cell::new(|_, _| Err(String::new())) };
}

#[cfg(test)]
fn install(tool: &str, tools: &Path, _: &Host, _: Option<&AtomicBool>) -> Result<PathBuf, String> {
    INSTALL.get()(tool, tools)
}

/// `sandbox` for one step, with the path of its report file in the build folder, and that path.
/// Only the step makes the file, so the build folder stays as it was.
fn with_report(sandbox: &Sandbox) -> (Sandbox, Option<PathBuf>) {
    // One name per call: gates of one project can run at the same time.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let name = format!("kapel-report.{}.{call}", std::process::id());
    let mut told = sandbox.clone();
    let report = sandbox.build.as_ref().map(|build| build.path.join(name));
    if let Some(path) = report.as_ref().and_then(|path| path.to_str()) {
        // An earlier step could have made it.
        drop(fs::remove_file(path));
        told.vars.insert(REPORT_VAR.to_owned(), path.to_owned());
    }
    (told, report)
}

/// The names in `report`, which is then removed.
fn taken_report(report: &Path) -> Vec<String> {
    // The step could have put a link or a pipe there.
    let plain = fs::symlink_metadata(report).is_ok_and(|found| found.is_file());
    let names = if plain { read_report(report) } else { Vec::new() };
    // No later step reads a report that is left over.
    drop(fs::remove_file(report));
    names
}

/// Removes the folder of this gate and `kapel-lists`, if no other gate has one in it.
fn remove_lists(dest: &Path) {
    // Lists that are left over do no harm: no later gate reads them.
    drop(fs::remove_dir_all(dest));
    if let Some(parent) = dest.parent() {
        drop(fs::remove_dir(parent));
    }
}

/// A folder of this gate's own under `kapel-lists` in `root`. Earlier steps could write to
/// `root`, so a link or a file there is removed and never followed.
fn lists_folder(root: &Path) -> Option<PathBuf> {
    // One name per call: gates of one project can run at the same time.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let mut path = root.to_path_buf();
    for name in ["kapel-lists".to_owned(), format!("{}.{call}", std::process::id())] {
        path.push(name);
        // Fails for a folder, which is kept.
        drop(fs::remove_file(&path));
        drop(fs::create_dir(&path));
        if !fs::symlink_metadata(&path).ok()?.is_dir() {
            return None;
        }
    }
    Some(path)
}

/// [`fetch_lists`] over the network, until the time limit of a prepare or a cancel.
#[cfg(not(test))]
fn lists_of(folder: &Path, dest: &Path, host: &Host, cancel: Option<&AtomicBool>) -> Lists {
    let deadline = Instant::now() + Duration::from_secs(PREPARE_TIMEOUT_SECS);
    let fetch = curl_fetch(host, deadline);
    fetch_lists(folder, dest, &|request| {
        (!is_set(cancel)).then(|| fetch(request)).flatten()
    })
}

#[cfg(test)]
thread_local! {
    /// The pages of the list fetch in a test: no test reaches the network.
    static PAGES: std::cell::Cell<fn(Request) -> Option<String>> = const { std::cell::Cell::new(|_| None) };
}

#[cfg(test)]
fn lists_of(folder: &Path, dest: &Path, _: &Host, _: Option<&AtomicBool>) -> Lists {
    fetch_lists(folder, dest, &PAGES.get())
}

/// Marks the build folder of the sandbox as used now, if it is one of the store's.
fn mark_build(sandbox: &Sandbox, store: Option<&ProjectStore>) {
    if let (Some(store), Some(build)) = (store, &sandbox.build) {
        // The mark is not part of the result of the gate.
        drop(store.mark_used(&build.path));
    }
}

/// A project store with its lock against removal, held until the guard is dropped.
type InUse = (ProjectStore, StoreLock);

/// The sandbox of this gate and the project store made for it, if one was needed; `None` means
/// that the project's store cannot be had.
fn of_project(folder: &Path, sandbox: &Sandbox, runner_named: bool) -> Option<(Sandbox, Option<InUse>)> {
    let mut own = sandbox.clone();
    let mut made = None;
    let lacks = own.cargo_home.is_none() || own.build.is_none();
    if lacks && !own.prepare.is_empty() && folder.join("Cargo.toml").exists() {
        let (store, lock) = made_store(folder, sandbox)?;
        own.cargo_home.get_or_insert_with(|| store.cargo_home());
        own.build.get_or_insert_with(|| BuildDir {
            var: "CARGO_TARGET_DIR".to_owned(),
            path: store.build(),
        });
        made = Some((store, lock));
    } else if own.prepare.contains(&Prepare::Lists) && (is_python(folder) || is_node(folder) || has_deps(folder)) {
        // Only the analyser and the kept lists need this store, so without it the gate still runs.
        made = made_store(folder, sandbox);
    } else if own.prepare.contains(&Prepare::Dependencies)
        && (matches!(fingerprint(folder), Ok(Some(_))) || declares_npm(folder) || runner_named)
    {
        // Without it the install says that there is no store.
        made = made_store(folder, sandbox);
    }
    Some((own, made))
}

/// Makes the store of the project of `folder`, locked before any of its folders is made.
fn made_store(folder: &Path, sandbox: &Sandbox) -> Option<InUse> {
    let real = fs::canonicalize(folder).ok()?;
    // Without a name: the gate and unit folders of one project lie in one folder.
    let key = match &sandbox.project {
        Some(name) => OsStr::new(name),
        None => real.parent()?.as_os_str(),
    };
    let store = ProjectStore::new(&sandbox.host.data_home, key)?;
    // Before anything is made: the nearest folder that exists tells where the store would lie.
    let mut ancestors = store.root().ancestors();
    let nearest = ancestors.find_map(|path| fs::canonicalize(path).ok())?;
    if nearest.starts_with(&real) {
        return None;
    }
    let lock = store.lock_in_use().ok()?;
    store.create().ok()?;
    Some((store, lock))
}

/// Exit code of one step; `None` is no result.
fn exit_of(
    folder: &Path,
    step: &Step,
    limiter: &Limiter,
    sandbox: &Sandbox,
    cancel: Option<&AtomicBool>,
    (crashed, limiter_busy, unstarted, tool_missing, missing_tools): (
        &mut Vec<Crashed>,
        &mut bool,
        &mut Vec<Unstarted>,
        &mut bool,
        &mut Vec<String>,
    ),
) -> Option<i32> {
    if step.timeout_secs == 0 || is_set(cancel) {
        return None;
    }
    if cfg!(windows) {
        return winstep::exit_of(folder, step, limiter, sandbox, cancel, unstarted);
    }
    if let Some(venv) = &sandbox.venv
        && let Some(name) = envrunners::missing_runner(&step.run, venv)
    {
        missing_tools.push(name.to_owned());
        unstarted.push(Unstarted {
            step: step.name.clone(),
            text: format!("{name} is not in the gate environment"),
        });
        *tool_missing = true;
        return None;
    }
    let wrap = usable_wrap(folder, sandbox)?;
    let prefix: &[String] = if step.heavy { &limiter.prefix } else { &[] };
    let mut command = match prefix.split_first() {
        Some((program, args)) => {
            let mut command = Command::new(program);
            command.args(args).arg("timeout");
            command
        }
        None => Command::new("timeout"),
    };
    if step.heavy {
        command.envs(&limiter.env);
    }
    // `timeout` would otherwise leave the group that a cancel kills.
    if cancel.is_some() {
        command.arg("--foreground");
    }
    let marker = folder.join(STARTED_MARKER);
    let errors = folder.join(LIMITER_STDERR);
    // Without pipefail `runner | filter` would be green although the runner failed (R-058).
    let run = format!("set -o pipefail; {}", step.run);
    let script = if prefix.is_empty() {
        run
    } else {
        // A leftover marker would say that a step that did not start did start.
        drop(fs::remove_file(&marker));
        drop(fs::remove_file(&errors));
        format!(": > {STARTED_MARKER}\n{run}")
    };
    command
        .args(["-k", "5", &step.timeout_secs.to_string()])
        .args(&wrap)
        .args(["bash", "-c", &script]);
    let stderr = if prefix.is_empty() {
        None
    } else {
        fs::OpenOptions::new().write(true).create_new(true).open(&errors).ok()
    };
    let status = status_in(folder, &mut command, cancel, stderr);
    // What a cancelled step ended with says nothing about it.
    if is_set(cancel) {
        return None;
    }
    let code = status?.code()?;
    let busy = !prefix.is_empty() && code == limiter.busy_code;
    *limiter_busy |= busy;
    // The limiter or the sandbox failed before the step: whatever the code, no result.
    if !prefix.is_empty() && !marker.exists() {
        // A step that did start could have put a link in place of the file.
        let plain = fs::symlink_metadata(&errors).is_ok_and(|found| found.is_file());
        let text = if plain {
            tail(&errors, UNSTARTED_TEXT_BYTES).unwrap_or_default()
        } else {
            String::new()
        };
        let said = !text.trim().is_empty();
        let text = match (busy, said) {
            (true, _) => format!("{LIMITER_BUSY} (exit {code})"),
            (false, true) => text,
            (false, false) => format!("{NOTHING_PRINTED} (exit {code})"),
        };
        unstarted.push(Unstarted {
            step: step.name.clone(),
            text,
        });
        return None;
    }
    // A stack tool that the device does not have says nothing about the commit (R-058).
    if !busy
        && code == 127
        && let Some(tool) = absent_tool(&step.run, &sandbox.host.path)
    {
        missing_tools.push(tool.to_owned());
        unstarted.push(Unstarted {
            step: step.name.clone(),
            text: format!("{tool} is not on this device"),
        });
        *tool_missing = true;
        return None;
    }
    // 126 and 127 are a script that cannot be executed or found; they stay red.
    if !busy && matches!(code, 126 | 127 | 129..=192) {
        crashed.push(Crashed {
            step: step.name.clone(),
            exit: code,
        });
    }
    *tool_missing = !busy && code == TOOL_MISSING_EXIT;
    // 124 is the code of a timeout; 128+N means killed by signal N, also reported by bwrap.
    // A check without its tool says nothing about the commit.
    (!matches!(code, 124 | TOOL_MISSING_EXIT | 129..=192) && !busy).then_some(code)
}

/// Why no step may start; the default is no result.
#[derive(Default)]
struct Unprepared {
    /// The exit code that makes the gate red.
    red: Option<i32>,
    output: Option<String>,
}

/// Runs the prepares of the sandbox, but nothing if the sandbox cannot be used for `folder`.
fn prepared(folder: &Path, sandbox: &Sandbox, store: Option<&ProjectStore>) -> Result<(), Unprepared> {
    let usable = if cfg!(windows) {
        winstep::usable(folder, sandbox)
    } else {
        usable_wrap(folder, sandbox).is_some()
    };
    if !usable {
        return Err(Unprepared::default());
    }
    // A prepare fills the cargo home that the steps see.
    let mut host = sandbox.host.clone();
    if let Some(cargo_home) = &sandbox.cargo_home {
        host.cargo_home.clone_from(cargo_home);
    }
    // Without a store nothing is counted, so nothing of the project is read.
    let mut counter = None;
    if let Some(store) = store {
        // The fingerprint follows links, and one to an endless file or a pipe would take the
        // whole process with it; like the fetch, only a regular file or none is taken.
        let odd = |name| fs::symlink_metadata(folder.join(name)).is_ok_and(|found| !found.is_file());
        if ["Cargo.toml", "Cargo.lock"].into_iter().any(odd) {
            return Err(Unprepared::default());
        }
        // Taken before any prepare: cargo can create the lock.
        let fingerprint = failures::fingerprint(folder);
        // One file per fingerprint: gates of other manifests do not touch its row.
        let file = store.root().join(format!("prepare.failures.{fingerprint}"));
        counter = Some((file, fingerprint));
    }
    // The lists are fetched after this, and a failed fetch of them is no failed prepare.
    for prepare in sandbox
        .prepare
        .iter()
        .filter(|prepare| !matches!(prepare, Prepare::Lists | Prepare::Dependencies))
    {
        let (code, output) = prepare_once(*prepare, folder, &host, store);
        match code {
            Some(0) => {}
            None => return Err(Unprepared::default()),
            Some(code) => {
                // No later try can pass with such a lock, so there is nothing to count.
                let refused = output.as_ref().is_some_and(|text| text.contains(LOCK_REFUSAL));
                let repeated = || {
                    let (file, fingerprint) = counter.as_ref()?;
                    let count = failures::record_failure(file, fingerprint).ok()?;
                    Some(count >= failures::RED_AFTER)
                };
                let red = (refused || repeated() == Some(true)).then_some(code);
                return Err(Unprepared { red, output });
            }
        }
    }
    // A counter that cannot be removed does not take the result from a good prepare.
    if let Some((file, _)) = &counter {
        drop(failures::clear(file));
    }
    Ok(())
}

/// The exit code of one prepare and, with a store, the end of its output if it is not 0.
fn prepare_once(
    prepare: Prepare,
    folder: &Path,
    host: &Host,
    store: Option<&ProjectStore>,
) -> (Option<i32>, Option<String>) {
    let Some(store) = store else {
        return (prepare.run(folder, host, PREPARE_TIMEOUT_SECS), None);
    };
    // One name per call: gates of one project can run at the same time.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let log = store.root().join(format!("prepare.log.{}.{call}", std::process::id()));
    let code = prepare.run_logged(folder, host, PREPARE_TIMEOUT_SECS, &log);
    let failed = code.is_some_and(|code| code != 0);
    let output = failed.then(|| tail(&log, PREPARE_OUTPUT_BYTES).ok()).flatten();
    // A log that is left over does no harm: no later call reads it.
    drop(fs::remove_file(&log));
    (code, output)
}

/// The last `bytes` of `log` as text.
fn tail(log: &Path, bytes: u64) -> io::Result<String> {
    let mut file = File::open(log)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(bytes)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The sandbox words for `folder`, if the sandbox can run a command that cannot fail by itself.
fn usable_wrap(folder: &Path, sandbox: &Sandbox) -> Option<Vec<OsString>> {
    // The sandbox is bubblewrap, which only Linux has.
    if !cfg!(target_os = "linux") {
        return None;
    }
    let wrap = sandbox.command_line(folder)?;
    // A missing or unusable sandbox would otherwise read as a red step.
    let mut probe = Command::new("timeout");
    probe.args(["-k", "5", "30"]).args(&wrap).arg("true");
    status_in(folder, &mut probe, None, None)
        .is_some_and(|status| status.success())
        .then_some(wrap)
}

/// Runs `command` in `folder`; `None` means that it did not start. With `cancel` it gets a
/// process group of its own, which is killed once the flag is set; `None` then too. The stderr
/// goes to `stderr` if given, else nowhere.
fn status_in(
    folder: &Path,
    command: &mut Command,
    cancel: Option<&AtomicBool>,
    stderr: Option<File>,
) -> Option<ExitStatus> {
    // No pipes: a left-over child could hold one open.
    command
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr.map_or_else(Stdio::null, Stdio::from));
    let Some(cancel) = cancel else {
        return command.status().ok();
    };
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    let mut child = command.spawn().ok()?;
    while !cancel.load(Ordering::Relaxed) {
        match child.try_wait() {
            Ok(None) => thread::sleep(CANCEL_POLL),
            ended => return ended.ok().flatten(),
        }
    }
    // Not yet reaped, so the number still names this group and no other.
    let group = format!("-{}", child.id());
    drop(Command::new("kill").args(["-KILL", "--", &group]).status());
    // In case there is no `kill` program; both fail harmlessly on an ended child.
    drop(child.kill());
    drop(child.wait());
    None
}

fn is_set(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_gives_defaults() {
        let expected = Limiter {
            prefix: Vec::new(),
            env: BTreeMap::new(),
            busy_code: 78,
        };
        assert_eq!(parse_limiter(""), Ok(expected));
    }

    #[test]
    fn reads_all_keys_and_ignores_others() {
        let text = r#"
            limiter = ["sample-limit", "--"]
            limiter_busy_code = 42
            unrelated = true

            [limiter_env]
            SAMPLE_SLOTS = "3"
        "#;
        let expected = Limiter {
            prefix: vec!["sample-limit".to_owned(), "--".to_owned()],
            env: BTreeMap::from([("SAMPLE_SLOTS".to_owned(), "3".to_owned())]),
            busy_code: 42,
        };
        assert_eq!(parse_limiter(text), Ok(expected));
    }

    #[test]
    fn wrong_type_is_an_error() {
        for text in [
            r#"limiter = "sample-limit""#,
            "limiter_env = { SAMPLE_SLOTS = 3 }",
            r#"limiter_env = "SAMPLE_SLOTS=3""#,
            r#"limiter_busy_code = "42""#,
        ] {
            assert!(parse_limiter(text).is_err(), "accepted: {text}");
        }
    }

    /// A temp folder that is removed on drop.
    #[cfg(target_os = "linux")]
    struct Folder(std::path::PathBuf);

    #[cfg(target_os = "linux")]
    impl Folder {
        fn new(label: &str) -> std::io::Result<Self> {
            Self::new_in(&std::env::temp_dir(), label)
        }

        fn new_in(base: &Path, label: &str) -> std::io::Result<Self> {
            let name = format!("kapel-local-{label}-{}", std::process::id());
            let path = base.join(name);
            // An earlier process with the same id may have left the folder behind.
            match std::fs::remove_dir_all(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            std::fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(target_os = "linux")]
    fn step(run: &str, heavy: bool) -> Step {
        Step {
            name: run.to_owned(),
            run: run.to_owned(),
            heavy,
            timeout_secs: 30,
        }
    }

    #[cfg(target_os = "linux")]
    fn exits(folder: &Folder, steps: &[Step], limiter: &Limiter) -> Vec<Option<i32>> {
        let gate = run_gate(&folder.0, steps, limiter);
        gate.steps.iter().map(|s| s.exit).collect()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_left_over_folder_is_emptied_before_use() -> std::io::Result<()> {
        let earlier = Folder::new("stale")?;
        std::fs::write(earlier.0.join("left"), "")?;
        let folder = Folder::new("stale")?;
        assert!(folder.0.is_dir());
        assert!(!folder.0.join("left").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn green_steps_run_in_the_folder() -> std::io::Result<()> {
        let folder = Folder::new("green")?;
        let steps = [step("touch made", false), step("test -f made", false)];
        let got = exits(&folder, &steps, &Limiter::default());
        assert_eq!(got, [Some(0), Some(0)]);
        assert!(folder.0.join("made").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn red_stops_the_gate() -> std::io::Result<()> {
        let folder = Folder::new("red")?;
        let steps = [step("exit 3", false), step("touch late", false)];
        let got = exits(&folder, &steps, &Limiter::default());
        assert_eq!(got, [Some(3), None]);
        assert!(!folder.0.join("late").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failure_inside_a_pipeline_is_red_with_and_without_the_limiter() -> std::io::Result<()> {
        let folder = Folder::new("pipefail")?;
        let limiter = Limiter {
            prefix: vec!["env".to_owned()],
            ..Limiter::default()
        };
        for heavy in [false, true] {
            let got = exits(&folder, &[step("false | true", heavy)], &limiter);
            assert_eq!(got, [Some(1)], "heavy: {heavy}");
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn step_names_arrive_in_order_and_stop_after_a_red_step() -> std::io::Result<()> {
        let folder = Folder::new("told")?;
        let steps = ["true", "exit 3", "touch late"].map(|run| step(run, false));
        let (started, names) = std::sync::mpsc::channel();
        let (limiter, sandbox) = (Limiter::default(), Sandbox::default());
        run_gate_telling(&folder.0, &steps, &limiter, &sandbox, None, Some(&started));
        assert_eq!(names.try_iter().collect::<Vec<_>>(), ["true", "exit 3"]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn timeout_and_zero_limit_are_no_result() -> std::io::Result<()> {
        let folder = Folder::new("timeout")?;
        let mut slow = step("sleep 20", false);
        slow.timeout_secs = 1;
        assert_eq!(exits(&folder, &[slow], &Limiter::default()), [None]);
        let mut unlimited = step("touch ran", false);
        unlimited.timeout_secs = 0;
        assert_eq!(exits(&folder, &[unlimited], &Limiter::default()), [None]);
        assert!(!folder.0.join("ran").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_cancel_kills_the_running_step_and_starts_no_other() -> std::io::Result<()> {
        let folder = Folder::new("cancel")?;
        // A limiter that stays as the parent of the step.
        let limiter = Limiter {
            prefix: ["bash", "-c", r#""$@"; exit $?"#, "limiter"]
                .map(str::to_owned)
                .to_vec(),
            ..Limiter::default()
        };
        let beats = step("while true; do echo >>beat; sleep 0.1; done", true);
        let steps = [beats, step("touch late", false)];
        let (cancel, beat) = (AtomicBool::new(false), folder.0.join("beat"));
        let started = std::time::Instant::now();
        let run = thread::scope(|scope| {
            scope.spawn(|| {
                while !beat.exists() && started.elapsed() < Duration::from_secs(10) {
                    thread::sleep(CANCEL_POLL);
                }
                cancel.store(true, Ordering::Relaxed);
            });
            run_gate_cancellable(&folder.0, &steps, &limiter, &Sandbox::default(), Some(&cancel))
        });
        assert!(started.elapsed() < Duration::from_secs(20));
        let exits: Vec<_> = run.gate.steps.iter().map(|s| s.exit).collect();
        assert_eq!((exits, run.crashed), (vec![None, None], Vec::new()));
        assert!(!folder.0.join("late").exists());
        thread::sleep(Duration::from_millis(500));
        let length = fs::metadata(&beat)?.len();
        thread::sleep(Duration::from_millis(500));
        assert_eq!(fs::metadata(&beat)?.len(), length);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_step_killed_by_a_signal_is_reported_as_crashed() -> std::io::Result<()> {
        let folder = Folder::new("crashed")?;
        let killed = step("kill -9 $$", false);
        let run = run_gate_report(
            &folder.0,
            std::slice::from_ref(&killed),
            &Limiter::default(),
            &Sandbox::default(),
        );
        assert_eq!(run.gate.steps[0].exit, None);
        assert_eq!(
            run.crashed,
            [Crashed {
                step: killed.name,
                exit: 137
            }]
        );
        let mut slow = step("sleep 20", false);
        slow.timeout_secs = 1;
        for plain in [step("exit 1", false), slow] {
            let run = run_gate_report(&folder.0, &[plain], &Limiter::default(), &Sandbox::default());
            assert!(run.crashed.is_empty());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_heavy_step_goes_through_the_limiter() -> std::io::Result<()> {
        let folder = Folder::new("prefix")?;
        let limiter = Limiter {
            // The limiter leaves a trace of what it saw: a step cannot see its variables.
            prefix: [
                "env",
                "SAMPLE_PREFIX=1",
                "bash",
                "-c",
                r#"echo "$SAMPLE_PREFIX$SAMPLE_SLOTS" >>trace; exec "$@""#,
                "limiter",
            ]
            .map(str::to_owned)
            .to_vec(),
            env: BTreeMap::from([("SAMPLE_SLOTS".to_owned(), "3".to_owned())]),
            ..Limiter::default()
        };
        let steps = [
            step(r#"test -z "$SAMPLE_PREFIX$SAMPLE_SLOTS""#, true),
            // Still one line: the light step did not go through the limiter.
            step(r#"test "$(cat trace)" = 13"#, false),
        ];
        assert_eq!(exits(&folder, &steps, &limiter), [Some(0), Some(0)]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn busy_code_is_no_result_only_from_the_limiter() -> std::io::Result<()> {
        let folder = Folder::new("busy")?;
        std::fs::write(folder.0.join("busy.sh"), "exit 42\n")?;
        let limiter = Limiter {
            prefix: vec!["bash".to_owned(), "busy.sh".to_owned()],
            busy_code: 42,
            ..Limiter::default()
        };
        assert_eq!(exits(&folder, &[step("true", true)], &limiter), [None]);
        let report = |step| run_gate_report(&folder.0, &[step], &limiter, &Sandbox::default());
        let busy = report(step("true", true));
        assert!(busy.limiter_busy);
        assert_eq!(busy.unstarted[0].text, format!("{LIMITER_BUSY} (exit 42)"));
        assert!(!report(step("exit 42", false)).limiter_busy);
        let light = [step("exit 42", false)];
        assert_eq!(exits(&folder, &light, &limiter), [Some(42)]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_answer_keeps_no_text_the_limiter_printed() -> std::io::Result<()> {
        let folder = Folder::new("busy-text")?;
        std::fs::write(
            folder.0.join("busy.sh"),
            "echo free memory is below the need on dev-x >&2\nexit 42\n",
        )?;
        let limiter = Limiter {
            prefix: vec!["bash".to_owned(), "busy.sh".to_owned()],
            busy_code: 42,
            ..Limiter::default()
        };
        let run = run_gate_report(&folder.0, &[step("true", true)], &limiter, &Sandbox::default());
        assert_eq!(run.unstarted[0].text, format!("{LIMITER_BUSY} (exit 42)"));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_step_that_did_not_start_gives_no_result() -> std::io::Result<()> {
        let folder = Folder::new("unstarted")?;
        std::fs::write(folder.0.join("fail.sh"), "exit 1\n")?;
        let failing = Limiter {
            prefix: vec!["bash".to_owned(), "fail.sh".to_owned()],
            ..Limiter::default()
        };
        let run = run_gate_report(&folder.0, &[step("true", true)], &failing, &Sandbox::default());
        assert_eq!((run.gate.steps[0].exit, run.crashed), (None, Vec::new()));
        assert_eq!(run.unstarted.len(), 1);
        let working = Limiter {
            prefix: ["bash", "-c", r#""$@"; exit $?"#, "limiter"]
                .map(str::to_owned)
                .to_vec(),
            ..Limiter::default()
        };
        assert_eq!(exits(&folder, &[step("exit 1", true)], &working), [Some(1)]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_limiter_text_of_a_step_that_did_not_start_is_kept() -> std::io::Result<()> {
        let folder = Folder::new("limiter-text")?;
        std::fs::write(folder.0.join("fail.sh"), "echo 'limiter: no scope' >&2\nexit 1\n")?;
        let failing = Limiter {
            prefix: vec!["bash".to_owned(), "fail.sh".to_owned()],
            ..Limiter::default()
        };
        let run = run_gate_report(&folder.0, &[step("true", true)], &failing, &Sandbox::default());
        let text = "limiter: no scope\n".to_owned();
        let unstarted = Unstarted {
            step: run.gate.steps[0].name.clone(),
            text,
        };
        assert_eq!((run.gate.steps[0].exit, run.unstarted), (None, vec![unstarted]));
        let working = Limiter {
            prefix: ["bash", "-c", r#""$@"; exit $?"#, "limiter"]
                .map(str::to_owned)
                .to_vec(),
            ..Limiter::default()
        };
        let run = run_gate_report(&folder.0, &[step("exit 1", true)], &working, &Sandbox::default());
        assert_eq!((run.gate.steps[0].exit, run.unstarted), (Some(1), Vec::new()));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_linked_limiter_text_is_not_read() -> std::io::Result<()> {
        let folder = Folder::new("limiter-link")?;
        let outside = Folder::new("limiter-link-outside")?;
        std::fs::write(outside.0.join("secret"), "secret text\n")?;
        let working = Limiter {
            prefix: ["bash", "-c", r#""$@"; exit $?"#, "limiter"]
                .map(str::to_owned)
                .to_vec(),
            ..Limiter::default()
        };
        let secret = outside.0.join("secret");
        let run = format!(
            "rm {STARTED_MARKER} {LIMITER_STDERR}; ln -s {} {LIMITER_STDERR}",
            secret.display()
        );
        let run = run_gate_report(&folder.0, &[step(&run, true)], &working, &Sandbox::default());
        assert_eq!(run.unstarted.len(), 1);
        assert!(!run.unstarted[0].text.contains("secret"));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn busy_code_with_an_empty_prefix_is_red() -> std::io::Result<()> {
        let folder = Folder::new("unlimited")?;
        let limiter = Limiter {
            busy_code: 42,
            ..Limiter::default()
        };
        let heavy = [step("exit 42", true)];
        assert_eq!(exits(&folder, &heavy, &limiter), [Some(42)]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_home_is_hidden_and_the_root_is_read_only() -> std::io::Result<()> {
        // Next to the test executable: not under /tmp or a system folder.
        let exe = std::env::current_exe()?;
        let base = exe.parent().ok_or(std::io::ErrorKind::NotFound)?;
        let outer = Folder::new_in(base, "hidden")?;
        let (home, unit) = (outer.0.join("home"), outer.0.join("unit"));
        std::fs::create_dir(&home)?;
        std::fs::create_dir(&unit)?;
        std::fs::write(home.join("key"), "sample")?;
        let mut sandbox = Sandbox::default();
        sandbox.host.home = home.clone();
        // The parent of the home exists inside as the way to the step folder.
        let writes = format!(
            r#"test -d '{0}' && ! touch '{0}/leak' && ! touch /leak && touch "$HOME/a" "$TMPDIR/b""#,
            outer.0.display()
        );
        let read = format!("cat '{}'", home.join("key").display());
        let steps = [step(&writes, false), step(&read, false)];
        let gate = run_gate_in(&unit, &steps, &Limiter::default(), &sandbox);
        let got: Vec<_> = gate.steps.iter().map(|s| s.exit).collect();
        assert_eq!(got, [Some(0), Some(1)]);
        assert!(!outer.0.join("leak").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn python_unittest_is_green_in_a_gate_clone() -> std::io::Result<()> {
        let units = Folder::new("units")?;
        let clone = units.0.join("U-9999");
        std::fs::create_dir(&clone)?;
        let tiny = "import sys\n\ndef main(argv=None, out=None, err=None):\n    \
            out = out or sys.stdout\n    err = err or sys.stderr\n    \
            if argv:\n        print('hi', argv[0], file=out)\n        return 0\n    \
            print('usage', file=err)\n    return 2\n\n\
            if __name__ == '__main__':\n    sys.exit(main(sys.argv[1:]))\n";
        let tests = "import contextlib, io, subprocess, sys, unittest\nimport tiny\n\n\
            class Tiny(unittest.TestCase):\n    def test_in_process(self):\n        \
            out, err = io.StringIO(), io.StringIO()\n        \
            self.assertEqual(tiny.main(['x'], out, err), 0)\n        \
            self.assertEqual(out.getvalue(), 'hi x\\n')\n        \
            self.assertEqual(tiny.main([], out, err), 2)\n\n    \
            def test_redirected(self):\n        buffer = io.StringIO()\n        \
            with contextlib.redirect_stdout(buffer):\n            tiny.main(['y'])\n        \
            self.assertEqual(buffer.getvalue(), 'hi y\\n')\n\n    \
            def test_subprocess(self):\n        \
            run = subprocess.run([sys.executable, 'tiny.py', 'z'], capture_output=True, text=True)\n        \
            self.assertEqual((run.returncode, run.stdout), (0, 'hi z\\n'))\n";
        std::fs::write(clone.join("tiny.py"), tiny)?;
        std::fs::write(clone.join("test_tiny.py"), tests)?;
        let sandbox = Sandbox::default();
        if usable_wrap(&clone, &sandbox).is_none() {
            return Ok(());
        }
        let gate = run_gate_in(
            &clone,
            &[step("python3 -m unittest -q", false)],
            &Limiter::default(),
            &sandbox,
        );
        assert_eq!(gate.steps.iter().map(|s| s.exit).collect::<Vec<_>>(), [Some(0)]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_step_has_no_network() -> std::io::Result<()> {
        let folder = Folder::new("network")?;
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let connect = format!("exec 3<>/dev/tcp/{}/{}", address.ip(), address.port());
        let got = exits(&folder, &[step(&connect, false)], &Limiter::default());
        assert_eq!(got, [Some(1)]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_step_sees_declared_variables_and_none_of_the_limiter() -> std::io::Result<()> {
        let folder = Folder::new("environment")?;
        let limiter = Limiter {
            prefix: vec!["env".to_owned()],
            env: BTreeMap::from([("SAMPLE_SECRET".to_owned(), "sample".to_owned())]),
            ..Limiter::default()
        };
        let mut sandbox = Sandbox::default();
        sandbox.vars.insert("SAMPLE_DECLARED".to_owned(), "yes".to_owned());
        // The search for PATH shows that the environments in /proc are readable.
        let script = r#"test "$SAMPLE_DECLARED" = yes && test -z "${SAMPLE_SECRET+set}" &&
            cat /proc/[0-9]*/environ 2>/dev/null | grep -qa PATH= &&
            ! cat /proc/[0-9]*/environ 2>/dev/null | grep -qa SAMPLE_SECRET"#;
        let gate = run_gate_in(&folder.0, &[step(script, true)], &limiter, &sandbox);
        assert_eq!(gate.steps[0].exit, Some(0));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_folder_temp_and_build_folder_are_writable() -> std::io::Result<()> {
        let folder = Folder::new("writable")?;
        let own = [step(r#"touch made "$TMPDIR/scratch""#, false)];
        assert_eq!(exits(&folder, &own, &Limiter::default()), [Some(0)]);
        assert!(folder.0.join("made").exists());
        let out = Folder::new("build-out")?;
        let sandbox = Sandbox {
            build: Some(BuildDir {
                var: "SAMPLE_BUILD".to_owned(),
                path: out.0.clone(),
            }),
            ..Sandbox::default()
        };
        let build = [step(r#"touch "$SAMPLE_BUILD/built""#, false)];
        let gate = run_gate_in(&folder.0, &build, &Limiter::default(), &sandbox);
        assert_eq!(gate.steps[0].exit, Some(0));
        assert!(out.0.join("built").exists());
        Ok(())
    }

    /// The default sandbox with its cargo and data homes in `temp` and the real toolchain first.
    #[cfg(target_os = "linux")]
    fn with_homes(temp: &Folder) -> std::io::Result<Sandbox> {
        let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output()?;
        let sysroot = String::from_utf8_lossy(&sysroot.stdout);
        let mut path = Path::new(sysroot.trim()).join("bin").into_os_string();
        let mut sandbox = Sandbox::default();
        path.push(":");
        path.push(&sandbox.host.path);
        sandbox.host.path = path;
        sandbox.host.cargo_home = temp.0.join("cargo");
        sandbox.host.data_home = temp.0.join("data");
        Ok(sandbox)
    }

    /// Writes a library crate; `rest` follows the package table of its manifest.
    #[cfg(target_os = "linux")]
    fn library(folder: &Path, name: &str, rest: &str) -> std::io::Result<()> {
        let manifest = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{rest}");
        std::fs::create_dir(folder.join("src"))?;
        std::fs::write(folder.join("src/lib.rs"), "")?;
        std::fs::write(folder.join("Cargo.toml"), manifest)
    }

    /// Makes `unit` a crate depending by a file URL on the git repository it makes of `dependency`.
    #[cfg(target_os = "linux")]
    fn with_local_git_dependency(unit: &Path, dependency: &Path) -> std::io::Result<()> {
        library(dependency, "dependency", "")?;
        for args in [&["init", "-q"][..], &["add", "."], &["commit", "-q", "-m", "sample"]] {
            let mut git = Command::new("git");
            git.args(["-c", "user.name=sample", "-c", "user.email=user@host"]);
            git.args(["-c", "commit.gpgsign=false"]).args(args);
            assert!(git.current_dir(dependency).status()?.success(), "{args:?}");
        }
        let url = format!("file://{}", dependency.display());
        library(
            unit,
            "sample",
            &format!("[dependencies]\ndependency = {{ git = \"{url}\" }}\n"),
        )
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_local_git_dependency_is_not_fetched() -> std::io::Result<()> {
        let dependency = Folder::new("refused-dependency")?;
        let unit = Folder::new("refused-dependent")?;
        with_local_git_dependency(&unit.0, &dependency.0)?;
        let cargo_home = Folder::new("cargo-home-refused")?;
        let host = with_homes(&cargo_home)?.host;
        let code = Prepare::CargoFetch.run(&unit.0, &host, 60);
        assert!(code.is_some_and(|code| code != 0), "{code:?}");
        let checkouts = host.cargo_home.join("git/checkouts");
        assert!(!checkouts.exists() || std::fs::read_dir(&checkouts)?.next().is_none());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dependencies_are_fetched_before_the_sandboxed_steps() -> std::io::Result<()> {
        let dependency = Folder::new("dependency")?;
        let unit = Folder::new("dependent")?;
        with_local_git_dependency(&unit.0, &dependency.0)?;
        let hidden = format!("test ! -e '{}'", dependency.0.display());
        let steps = [step("cargo build", false), step(&hidden, false)];
        // TEST ONLY: the dependency of this test is a local repository.
        let with_local_git = |homes: &Folder| {
            let mut sandbox = with_homes(homes)?;
            sandbox.host.file_git = true;
            Ok::<_, std::io::Error>(sandbox)
        };
        let run = |sandbox: &Sandbox| {
            let gate = run_gate_in(&unit.0, &steps, &Limiter::default(), sandbox);
            gate.steps.iter().map(|s| s.exit).collect::<Vec<_>>()
        };
        let first = Folder::new("cargo-home-first")?;
        let mut sandbox = with_local_git(&first)?;
        sandbox.program = "/nonexistent/bwrap".into();
        assert_eq!(run(&sandbox), [None, None]);
        // Nothing was downloaded for an unusable sandbox: a fetch writes the lock file.
        assert!(!unit.0.join("Cargo.lock").exists());
        assert_eq!(run(&with_local_git(&first)?), [Some(0), Some(0)]);
        let second = Folder::new("cargo-home-second")?;
        let mut sandbox = with_local_git(&second)?;
        sandbox.prepare = Vec::new();
        assert_eq!(run(&sandbox), [Some(101), None]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_project_does_not_see_the_cache_of_another() -> std::io::Result<()> {
        let dependency = Folder::new("shared-dependency")?;
        let first = Folder::new("project-first")?;
        let second = Folder::new("project-second")?;
        with_local_git_dependency(&first.0, &dependency.0)?;
        std::fs::create_dir(second.0.join("src"))?;
        for file in ["Cargo.toml", "src/lib.rs"] {
            std::fs::copy(first.0.join(file), second.0.join(file))?;
        }
        let homes = Folder::new("homes-two-projects")?;
        let mut sandbox = with_homes(&homes)?;
        sandbox.host.file_git = true;
        let key = OsStr::new("first");
        let store = ProjectStore::new(&sandbox.host.data_home, key).ok_or(std::io::ErrorKind::InvalidInput)?;
        let run = |unit: &Folder, project: &str, script: &str| {
            let mut sandbox = sandbox.clone();
            sandbox.project = Some(project.to_owned());
            run_gate_in(&unit.0, &[step(script, false)], &Limiter::default(), &sandbox).steps[0].exit
        };
        assert_eq!(run(&first, "first", "cargo build"), Some(0));
        std::fs::write(store.cargo_home().join("git/checkouts/mark"), "")?;
        let marked = r#"test -e "$CARGO_HOME/git/checkouts/mark""#;
        assert_eq!(run(&first, "first", marked), Some(0));
        let unseen = format!("cargo build && ! {marked} && test ! -e '{}'", store.root().display());
        assert_eq!(run(&second, "second", &unseen), Some(0));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_parent_or_the_name_picks_the_store() -> std::io::Result<()> {
        let parent = Folder::new("one-parent")?;
        let homes = Folder::new("homes-one-parent")?;
        let mut sandbox = with_homes(&homes)?;
        let real = std::fs::canonicalize(&parent.0)?;
        for (unit, name) in [("gate", None), ("unit", None), ("named", Some("sample-name"))] {
            let folder = parent.0.join(unit);
            std::fs::create_dir(&folder)?;
            library(&folder, "sample", "")?;
            sandbox.project = name.map(str::to_owned);
            let key = name.map_or(real.as_os_str(), OsStr::new);
            let store = ProjectStore::new(&sandbox.host.data_home, key).ok_or(std::io::ErrorKind::InvalidInput)?;
            let same = format!(r#"test "$CARGO_HOME" = '{}'"#, store.cargo_home().display());
            let gate = run_gate_in(&folder, &[step(&same, false)], &Limiter::default(), &sandbox);
            assert_eq!(gate.steps[0].exit, Some(0), "{unit}");
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gates_of_one_parent_share_the_build_folder() -> std::io::Result<()> {
        let parent = Folder::new("shared-build")?;
        let other = Folder::new("other-build")?;
        let homes = Folder::new("homes-shared-build")?;
        let sandbox = with_homes(&homes)?;
        for (base, unit, script) in [
            (&parent, "first", r#"touch "$CARGO_TARGET_DIR/mark""#),
            (&parent, "second", r#"test -e "$CARGO_TARGET_DIR/mark""#),
            (
                &other,
                "third",
                r#"test -d "$CARGO_TARGET_DIR" && test ! -e "$CARGO_TARGET_DIR/mark""#,
            ),
        ] {
            let folder = base.0.join(unit);
            std::fs::create_dir(&folder)?;
            library(&folder, "sample", "")?;
            let gate = run_gate_in(&folder, &[step(script, false)], &Limiter::default(), &sandbox);
            assert_eq!(gate.steps[0].exit, Some(0), "{unit}");
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cargo_builds_into_the_store_and_not_into_the_folder() -> std::io::Result<()> {
        let unit = Folder::new("built")?;
        library(&unit.0, "sample", "")?;
        let homes = Folder::new("homes-built")?;
        let sandbox = with_homes(&homes)?;
        let real = std::fs::canonicalize(&unit.0)?;
        let key = real.parent().ok_or(std::io::ErrorKind::NotFound)?.as_os_str();
        let store = ProjectStore::new(&sandbox.host.data_home, key).ok_or(std::io::ErrorKind::InvalidInput)?;
        let gate = run_gate_in(&unit.0, &[step("cargo build", false)], &Limiter::default(), &sandbox);
        assert_eq!(gate.steps[0].exit, Some(0));
        assert!(store.build().join("debug/libsample.rlib").is_file());
        assert!(!unit.0.join("target").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_build_folder_of_the_caller_is_kept() -> std::io::Result<()> {
        let unit = Folder::new("own-build")?;
        library(&unit.0, "sample", "")?;
        let out = Folder::new("own-build-out")?;
        let homes = Folder::new("homes-own-build")?;
        let mut sandbox = with_homes(&homes)?;
        sandbox.build = Some(BuildDir {
            var: "SAMPLE_BUILD".to_owned(),
            path: out.0.clone(),
        });
        let script = r#"test -z "${CARGO_TARGET_DIR+set}" && touch "$SAMPLE_BUILD/built""#;
        let gate = run_gate_in(&unit.0, &[step(script, false)], &Limiter::default(), &sandbox);
        assert_eq!(gate.steps[0].exit, Some(0));
        assert!(out.0.join("built").is_file());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_gate_locks_its_store_and_marks_its_build() -> std::io::Result<()> {
        let unit = Folder::new("in-use")?;
        library(&unit.0, "sample", "")?;
        let homes = Folder::new("homes-in-use")?;
        let mut sandbox = with_homes(&homes)?;
        sandbox.project = Some("in-use".to_owned());
        let store =
            ProjectStore::new(&sandbox.host.data_home, OsStr::new("in-use")).ok_or(std::io::ErrorKind::InvalidInput)?;
        let (lock, trace) = (store.root().with_added_extension("lock"), homes.0.join("trace"));
        for (build, other) in [
            (store.build(), store.merge_build()),
            (store.merge_build(), store.build()),
        ] {
            let mark = build.with_added_extension("used");
            // The first gate gets the build folder of the store without naming it.
            sandbox.build = (build == store.merge_build()).then(|| BuildDir {
                var: "CARGO_TARGET_DIR".to_owned(),
                path: build.clone(),
            });
            // Outside the sandbox: the removal lock is refused, and the first mark is there
            // to be removed, so the one found after the gate is a later one.
            let script = format!(
                r#"! flock -n -x '{}' true && rm '{}' && echo held >>'{}'; exec "$@""#,
                lock.display(),
                mark.display(),
                trace.display()
            );
            let limiter = Limiter {
                prefix: ["bash", "-c", &script, "limiter"].map(str::to_owned).to_vec(),
                ..Limiter::default()
            };
            let gate = run_gate_in(&unit.0, &[step("true", true)], &limiter, &sandbox);
            assert_eq!(gate.steps[0].exit, Some(0));
            assert_eq!(std::fs::read_to_string(&trace)?, "held\n");
            assert!(store.try_lock_for_removal()?.is_some());
            assert!(store.last_used(&build)?.is_some());
            assert_eq!(store.last_used(&other)?, None);
            std::fs::remove_file(&trace)?;
            std::fs::remove_file(&mark)?;
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn prepare_and_a_light_step_leave_no_limiter_trace() -> std::io::Result<()> {
        let unit = Folder::new("untraced")?;
        library(&unit.0, "sample", "")?;
        let traces = Folder::new("untraced-trace")?;
        let trace = traces.0.join("trace");
        // An absolute path: a prepare does not run in the step folder.
        let append = format!(r#"echo ran >>'{}'; exec "$@""#, trace.display());
        let limiter = Limiter {
            prefix: ["bash", "-c", &append, "limiter"].map(str::to_owned).to_vec(),
            ..Limiter::default()
        };
        let cargo_home = Folder::new("cargo-home-untraced")?;
        let sandbox = with_homes(&cargo_home)?;
        let gate = run_gate_in(&unit.0, &[step("true", false)], &limiter, &sandbox);
        assert_eq!(gate.steps[0].exit, Some(0));
        // Only the prepare can have written the lock file, so it did run.
        assert!(unit.0.join("Cargo.lock").is_file());
        assert!(!trace.exists());
        // The same limiter does leave a trace when a step goes through it.
        let gate = run_gate_in(&unit.0, &[step("true", true)], &limiter, &sandbox);
        assert_eq!(gate.steps[0].exit, Some(0));
        assert_eq!(std::fs::read_to_string(&trace)?, "ran\n");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_light_step_sees_no_variable_of_the_caller() -> std::io::Result<()> {
        // Cargo sets it for the test process.
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let folder = Folder::new("caller-variable")?;
        // The search for PATH shows that the environments in /proc are readable.
        let script = r#"test -z "${CARGO_MANIFEST_DIR+set}" &&
            cat /proc/[0-9]*/environ 2>/dev/null | grep -qa PATH= &&
            ! cat /proc/[0-9]*/environ 2>/dev/null | grep -qa CARGO_MANIFEST_DIR"#;
        let got = exits(&folder, &[step(script, false)], &Limiter::default());
        assert_eq!(got, [Some(0)]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failing_prepare_starts_no_step() -> std::io::Result<()> {
        let folder = Folder::new("broken")?;
        std::fs::write(folder.0.join("Cargo.toml"), "[package")?;
        let cargo_home = Folder::new("cargo-home-broken")?;
        let sandbox = with_homes(&cargo_home)?;
        let steps = [step("touch ran", false), step("true", false)];
        let gate = run_gate_in(&folder.0, &steps, &Limiter::default(), &sandbox);
        let got: Vec<_> = gate.steps.iter().map(|s| s.exit).collect();
        assert_eq!(got, [None, None]);
        assert!(!folder.0.join("ran").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_third_prepare_failure_in_a_row_is_red() -> std::io::Result<()> {
        let folder = Folder::new("third")?;
        let homes = Folder::new("homes-third")?;
        let sandbox = with_homes(&homes)?;
        library(&folder.0, "sample", "")?;
        let manifest = folder.0.join("Cargo.toml");
        let good = std::fs::read_to_string(&manifest)?;
        let steps = [step("touch ran", false), step("true", false)];
        let fails = |text: &str, expected: &[bool]| -> std::io::Result<()> {
            std::fs::write(&manifest, text)?;
            for red in expected {
                let run = run_gate_report(&folder.0, &steps, &Limiter::default(), &sandbox);
                let got: Vec<_> = run.gate.steps.iter().map(|s| s.exit).collect();
                assert_eq!(got, [red.then_some(101), None], "{text}");
                let output = run.prepare_output.unwrap_or_default();
                assert!(output.contains("error") && output.contains("Cargo.toml"), "{output}");
            }
            assert!(!folder.0.join("ran").exists());
            Ok(())
        };
        fails("[package", &[false, false, true, true])?;
        fails("[package\n", &[false, false])?;
        // A prepare that fails without its path dependency and is good with it, on one fingerprint.
        let needing = format!("{good}[dependencies]\ndependency = {{ path = \"dependency\" }}\n");
        fails(&needing, &[false, false])?;
        let dependency = folder.0.join("dependency");
        std::fs::create_dir(&dependency)?;
        library(&dependency, "dependency", "")?;
        let run = run_gate_report(&folder.0, &[step("true", false)], &Limiter::default(), &sandbox);
        assert_eq!(run.gate.steps[0].exit, Some(0));
        assert_eq!(run.prepare_output, None);
        // Without the lock of the good prepare the fingerprint is the earlier one again.
        std::fs::remove_file(folder.0.join("Cargo.lock"))?;
        std::fs::remove_dir_all(&dependency)?;
        fails(&needing, &[false, false, true])?;
        // The logs are removed and the counter is all that the failures leave.
        let real = std::fs::canonicalize(&folder.0)?;
        let key = real.parent().ok_or(std::io::ErrorKind::NotFound)?.as_os_str();
        let store = ProjectStore::new(&sandbox.host.data_home, key).ok_or(std::io::ErrorKind::InvalidInput)?;
        for entry in std::fs::read_dir(store.root())? {
            let name = entry?.file_name();
            assert!(!name.to_string_lossy().starts_with("prepare.log"), "{name:?}");
        }
        let counter = format!("prepare.failures.{}", failures::fingerprint(&folder.0));
        assert!(store.root().join(counter).is_file());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn another_manifest_of_the_store_keeps_the_row() -> std::io::Result<()> {
        let parent = Folder::new("two-rows")?;
        let homes = Folder::new("homes-two-rows")?;
        let sandbox = with_homes(&homes)?;
        let (first, second) = (parent.0.join("first"), parent.0.join("second"));
        for folder in [&first, &second] {
            std::fs::create_dir(folder)?;
        }
        std::fs::write(first.join("Cargo.toml"), "[package")?;
        let exit = |folder: &Path| {
            let gate = run_gate_in(folder, &[step("true", false)], &Limiter::default(), &sandbox);
            gate.steps[0].exit
        };
        assert_eq!([exit(&first), exit(&first)], [None, None]);
        std::fs::write(second.join("Cargo.toml"), "[package\n")?;
        assert_eq!(exit(&second), None);
        library(&second, "sample", "")?;
        assert_eq!(exit(&second), Some(0));
        assert_eq!(exit(&first), Some(101));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_lock_that_needs_a_change_is_red_at_once() -> std::io::Result<()> {
        let unit = Folder::new("locked")?;
        let homes = Folder::new("homes-locked")?;
        let sandbox = with_homes(&homes)?;
        library(&unit.0, "sample", "")?;
        std::fs::create_dir(unit.0.join("dependency"))?;
        library(&unit.0.join("dependency"), "dependency", "")?;
        let gate = || run_gate_report(&unit.0, &[step("true", false)], &Limiter::default(), &sandbox);
        let lock = unit.0.join("Cargo.lock");
        // Without a lock one is made in the folder.
        assert_eq!(gate().gate.steps[0].exit, Some(0));
        let committed = std::fs::read(&lock)?;
        // A lock that fits stays as it is.
        assert_eq!(gate().gate.steps[0].exit, Some(0));
        assert_eq!(std::fs::read(&lock)?, committed);
        let manifest = unit.0.join("Cargo.toml");
        let mut text = std::fs::read_to_string(&manifest)?;
        text.push_str("[dependencies]\ndependency = { path = \"dependency\" }\n");
        std::fs::write(&manifest, text)?;
        let run = gate();
        assert_eq!(run.gate.steps[0].exit, Some(101));
        let output = run.prepare_output.unwrap_or_default();
        assert!(output.contains(LOCK_REFUSAL), "{output}");
        assert_eq!(std::fs::read(&lock)?, committed);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_linked_lock_is_no_result_and_is_not_counted() -> std::io::Result<()> {
        let unit = Folder::new("linked-lock")?;
        let homes = Folder::new("homes-linked-lock")?;
        let sandbox = with_homes(&homes)?;
        library(&unit.0, "sample", "")?;
        std::fs::write(unit.0.join("real.lock"), "")?;
        std::os::unix::fs::symlink("real.lock", unit.0.join("Cargo.lock"))?;
        let steps = [step("touch ran", false)];
        let run = run_gate_report(&unit.0, &steps, &Limiter::default(), &sandbox);
        assert_eq!(run.gate.steps[0].exit, None);
        assert!(!unit.0.join("ran").exists());
        let real = std::fs::canonicalize(&unit.0)?;
        let key = real.parent().ok_or(std::io::ErrorKind::NotFound)?.as_os_str();
        let store = ProjectStore::new(&sandbox.host.data_home, key).ok_or(std::io::ErrorKind::InvalidInput)?;
        for entry in std::fs::read_dir(store.root())? {
            let name = entry?.file_name();
            assert!(!name.to_string_lossy().starts_with("prepare.failures"), "{name:?}");
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_gate_with_an_unusable_sandbox_says_so() -> std::io::Result<()> {
        let folder = Folder::new("unusable")?;
        let sandbox = Sandbox {
            program: "/nonexistent/bwrap".into(),
            ..Sandbox::default()
        };
        let steps = [step("true", false), step("exit 0", false)];
        let run = run_gate_report(&folder.0, &steps, &Limiter::default(), &sandbox);
        let unstarted = Unstarted {
            step: "true".to_owned(),
            text: UNPREPARED_TEXT.to_owned(),
        };
        assert_eq!((run.gate.steps[0].exit, run.unstarted), (None, vec![unstarted]));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_steps_use_the_installed_python_dependencies() -> std::io::Result<()> {
        let (units, data) = (Folder::new("deps")?, Folder::new("deps-data")?);
        let unit = units.0.join("U-1");
        std::fs::create_dir_all(unit.join("wheels"))?;
        let mut sandbox = Sandbox::default();
        sandbox.host.data_home.clone_from(&data.0);
        let mut folders: Vec<_> = std::env::split_paths(&sandbox.host.path).collect();
        folders.push(sandbox.host.home.join(".local/bin"));
        let uv = folders.iter().any(|folder| folder.join("uv").is_file());
        sandbox.host.path = std::env::join_paths(folders).map_err(io::Error::other)?;
        let modules = ["-I", "-c", "import venv, ensurepip"];
        let pip = Command::new("/usr/bin/python3").args(modules).status()?.success();
        if usable_wrap(&unit, &sandbox).is_none() || !(uv || pip) {
            eprintln!("skipped: bwrap is unusable, or there is neither uv nor pip");
            return Ok(());
        }
        let wheel = r#"
import sys, zipfile
info = "pytest-1.0.dist-info/"
files = {
    "pytest/__init__.py": "def main():\n    print('stand-in')\n",
    "pytest/__main__.py": "import pytest\npytest.main()\n",
    info + "METADATA": "Metadata-Version: 2.1\nName: pytest\nVersion: 1.0\n",
    info + "WHEEL": "Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
    info + "entry_points.txt": "[console_scripts]\npytest = pytest:main\n",
}
files[info + "RECORD"] = "".join(name + ",,\n" for name in [*files, info + "RECORD"])
with zipfile.ZipFile(sys.argv[1], "w") as wheel:
    for name, text in files.items():
        wheel.writestr(name, text)
"#;
        let name = "wheels/pytest-1.0-py3-none-any.whl";
        let made = Command::new("python3")
            .args(["-I", "-c", wheel])
            .arg(unit.join(name))
            .status()?;
        assert!(made.success());
        let mut steps = vec![step("python3 -m pytest", false)];
        if uv {
            let project = format!(
                "[project]\nname = \"app\"\nversion = \"1\"\nrequires-python = \">=3.8\"\n\
                 dependencies = [\"pytest\"]\n[tool.uv.sources]\npytest = {{ path = \"{name}\" }}\n"
            );
            std::fs::write(unit.join("pyproject.toml"), project)?;
            steps.push(step("uv run pytest", false));
        } else {
            std::fs::write(unit.join("requirements.txt"), format!("{name}\n"))?;
        }
        MAY_INSTALL.set(true);
        let got = run_gate_report(&unit, &steps, &Limiter::default(), &sandbox);
        let exits: Vec<_> = got.gate.steps.iter().map(|step| step.exit).collect();
        assert_eq!(exits, vec![Some(0); steps.len()], "{:?}", got.prepare_output);
        // A new store has neither the venv nor a cache, and the wheel is gone.
        sandbox.project = Some("other".to_owned());
        std::fs::remove_file(unit.join(name))?;
        let got = run_gate_report(&unit, &steps, &Limiter::default(), &sandbox);
        assert!(got.gate.steps.iter().all(|step| step.exit.is_none()));
        assert!(
            got.unstarted[0].text.contains("could not be installed"),
            "{:?}",
            got.unstarted
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn declared_dependencies_on_windows_are_no_installed_sandbox() -> std::io::Result<()> {
        let unit = Folder::new("win-deps")?;
        let sandbox = Sandbox::default();
        let ask = |windows| with_dependencies(&unit.0, &sandbox, None, &[], None, windows);
        assert!(ask(true).is_ok());
        for (name, text) in [
            ("package.json", r#"{"dependencies":{"a":"1"}}"#),
            ("requirements.txt", "a\n"),
        ] {
            std::fs::write(unit.0.join(name), text)?;
            assert_eq!(
                ask(true).err().as_deref(),
                Some("project dependencies are not installed on Windows")
            );
            std::fs::remove_file(unit.0.join(name))?;
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn store_with_env(unit: &Path, sandbox: &Sandbox) -> std::io::Result<(ProjectStore, PathBuf)> {
        let real = std::fs::canonicalize(unit)?;
        let key = real.parent().ok_or(std::io::ErrorKind::NotFound)?.as_os_str();
        let store = ProjectStore::new(&sandbox.host.data_home, key).ok_or(std::io::ErrorKind::InvalidInput)?;
        let venv = store.root().join("deps/py-bare-pytest");
        crate::pyuv::done(&venv).map_err(io::Error::other)?;
        Ok((store, venv))
    }

    #[cfg(target_os = "linux")]
    fn new_project(name: &str) -> std::io::Result<(Folder, Folder, PathBuf, Sandbox)> {
        let (units, data) = (Folder::new(name)?, Folder::new(&format!("{name}-data"))?);
        let unit = units.0.join("U-1");
        std::fs::create_dir(&unit)?;
        std::fs::write(unit.join("test_a.py"), "")?;
        let mut sandbox = Sandbox::default();
        sandbox.host.data_home.clone_from(&data.0);
        Ok((units, data, unit, sandbox))
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_runner_a_step_names_is_wanted_and_gives_the_environment() -> std::io::Result<()> {
        let (_units, _data, unit, sandbox) = new_project("named")?;
        let (store, venv) = store_with_env(&unit, &sandbox)?;
        MAY_INSTALL.set(true);
        let ready = with_dependencies(&unit, &sandbox, Some(&store), &["pytest"], None, false);
        assert_eq!(ready.map(|sandbox| sandbox.venv), Ok(Some(venv)));
        assert_eq!(envrunners::wanted(&store.root().join("deps")), ["pytest"]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_runner_named_and_nothing_declared_gives_no_environment() -> std::io::Result<()> {
        let (_units, _data, unit, sandbox) = new_project("unnamed")?;
        let (store, _venv) = store_with_env(&unit, &sandbox)?;
        MAY_INSTALL.set(true);
        let ready = with_dependencies(&unit, &sandbox, Some(&store), &[], None, false);
        assert_eq!(ready.map(|sandbox| sandbox.venv), Ok(None));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_new_project_with_only_a_pytest_check_wants_the_runner_and_is_not_red() -> std::io::Result<()> {
        let (_units, _data, unit, sandbox) = new_project("new-project")?;
        let (store, _venv) = store_with_env(&unit, &sandbox)?;
        MAY_INSTALL.set(true);
        let got = run_gate_report(
            &unit,
            &[step("python3 -m pytest", false)],
            &Limiter::default(),
            &sandbox,
        );
        assert_eq!(envrunners::wanted(&store.root().join("deps")), ["pytest"]);
        assert_eq!(
            (got.gate.steps[0].exit, got.missing_tools),
            (None, vec!["pytest".to_owned()])
        );
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_steps_use_the_installed_node_modules() -> std::io::Result<()> {
        let (units, data) = (Folder::new("npm")?, Folder::new("npm-data")?);
        let unit = units.0.join("U-1");
        std::fs::create_dir(&unit)?;
        std::fs::write(unit.join("package.json"), r#"{"devDependencies":{"eslint":"9"}}"#)?;
        for name in ["node", "npm"] {
            std::fs::write(data.0.join(name), "")?;
        }
        let mut sandbox = Sandbox::default();
        sandbox.host.path = format!("{}:/usr/bin:/bin", data.0.display()).into();
        sandbox.host.data_home.clone_from(&data.0);
        let steps = [step("eslint && node_modules/.bin/eslint", false)];
        INSTALL.set(|_, _| Err("no registry".to_owned()));
        let got = run_gate_report(&unit, &steps, &Limiter::default(), &sandbox);
        let reason = "the npm dependencies could not be installed: no registry";
        assert_eq!((got.gate.steps[0].exit, got.unstarted[0].text.as_str()), (None, reason));
        // Any other install, such as that of an eslint of Kapel's own, would give a reason.
        INSTALL.set(|tool, deps| {
            if tool != "npm" {
                return Err(tool.to_owned());
            }
            let modules = deps.join("fake/node_modules");
            let bin = modules.join(".bin");
            std::fs::create_dir_all(&bin).map_err(|error| error.to_string())?;
            for name in ["eslint", "c8"] {
                std::os::unix::fs::symlink("/bin/true", bin.join(name)).map_err(|error| error.to_string())?;
            }
            Ok(modules)
        });
        let got = run_gate_report(&unit, &steps, &Limiter::default(), &sandbox);
        assert_eq!((got.gate.steps[0].exit, got.prepare_output), (Some(0), None));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn without_bwrap_nothing_runs() -> std::io::Result<()> {
        let folder = Folder::new("no-bwrap")?;
        let sandbox = Sandbox {
            program: "/nonexistent/bwrap".into(),
            ..Sandbox::default()
        };
        let limiter = Limiter {
            prefix: vec!["env".to_owned()],
            ..Limiter::default()
        };
        for heavy in [false, true] {
            let steps = [step("touch ran", heavy)];
            let gate = run_gate_in(&folder.0, &steps, &limiter, &sandbox);
            assert_eq!(gate.steps[0].exit, None);
        }
        assert!(!folder.0.join("ran").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_step_reads_the_fetched_lists_only_with_their_prepare() -> std::io::Result<()> {
        let (folder, out) = (Folder::new("lists")?, Folder::new("lists-out")?);
        let lock = "[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n\
            source = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
        std::fs::write(folder.0.join("Cargo.lock"), lock)?;
        // The advisory query fails; the registry page answers.
        PAGES.set(|request| match request {
            Request::Get(_) => Some(r#"{"versions":[{"num":"1.0.0","created_at":"1970-01-01T00:01:00Z"}]}"#.to_owned()),
            Request::Post(..) => None,
        });
        let mut sandbox = Sandbox {
            build: Some(BuildDir {
                var: "SAMPLE_BUILD".to_owned(),
                path: out.0.clone(),
            }),
            prepare: vec![Prepare::Lists],
            ..Sandbox::default()
        };
        let exit = |sandbox: &Sandbox, run: &str| {
            let gate = run_gate_in(&folder.0, &[step(run, false)], &Limiter::default(), sandbox);
            gate.steps[0].exit
        };
        let listed =
            r#"test "$(cat "$KAPEL_REGISTRY_LIST")" = 'serde|1.0.0|60' && test -z "${KAPEL_ADVISORY_LIST+set}""#;
        assert_eq!(exit(&sandbox, listed), Some(0));
        sandbox.prepare.clear();
        let none = r#"test -z "${KAPEL_REGISTRY_LIST+set}${KAPEL_ADVISORY_LIST+set}""#;
        assert_eq!(exit(&sandbox, none), Some(0));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_fetch_uses_the_kept_list_for_7_days() -> std::io::Result<()> {
        let (folder, out) = (Folder::new("kept")?, Folder::new("kept-out")?);
        let data = Folder::new("kept-data")?;
        let lock = "[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\n\
            source = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
        std::fs::write(folder.0.join("Cargo.lock"), lock)?;
        let mut sandbox = Sandbox {
            build: Some(BuildDir {
                var: "SAMPLE_BUILD".to_owned(),
                path: out.0.clone(),
            }),
            prepare: vec![Prepare::Lists],
            project: Some("sample".to_owned()),
            ..Sandbox::default()
        };
        sandbox.host.data_home.clone_from(&data.0);
        let report = |run: &str| run_gate_report(&folder.0, &[step(run, false)], &Limiter::default(), &sandbox);
        let pages: fn(Request) -> Option<String> = |request| match request {
            Request::Post(..) => Some(r#"{"results":[{}]}"#.to_owned()),
            Request::Get(_) => Some("{}".to_owned()),
        };
        let both = r#"test -f "$KAPEL_ADVISORY_LIST" && test -f "$KAPEL_REGISTRY_LIST""#;
        PAGES.set(pages);
        let fresh = format!(r#"{both} && test -z "${{KAPEL_REGISTRY_LIST_KEPT+set}}""#);
        let got = report(&fresh);
        assert_eq!((got.gate.steps[0].exit, got.prepare_output), (Some(0), None));
        PAGES.set(|_| None);
        let old = format!(r#"{both} && test "$KAPEL_REGISTRY_LIST_KEPT" = 1"#);
        let got = report(&old);
        assert_eq!((got.gate.steps[0].exit, got.prepare_output), (Some(0), None));
        let store = ProjectStore::new(&data.0, OsStr::new("sample")).ok_or_else(|| io::Error::other("no store"))?;
        let past = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
        for name in ["advisory.txt", "registry.txt"] {
            let file = File::options()
                .write(true)
                .open(store.root().join("lists").join(name))?;
            file.set_modified(past)?;
        }
        let none = r#"test -z "${KAPEL_ADVISORY_LIST+set}${KAPEL_REGISTRY_LIST+set}${KAPEL_REGISTRY_LIST_KEPT+set}""#;
        let got = report(none);
        let told = got.prepare_output.unwrap_or_default();
        assert_eq!(got.gate.steps[0].exit, Some(0));
        assert!(
            told.contains("advisory list") && told.contains("registry list"),
            "{told}"
        );
        // A store that a step can write keeps no list.
        sandbox.host.data_home.clone_from(&out.0);
        PAGES.set(pages);
        run_gate_in(&folder.0, &[step("true", false)], &Limiter::default(), &sandbox);
        let store = ProjectStore::new(&out.0, OsStr::new("sample")).ok_or_else(|| io::Error::other("no store"))?;
        assert!(store.root().is_dir() && !store.root().join("lists").exists());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_tool_is_no_result_and_is_named() -> std::io::Result<()> {
        let (folder, out) = (Folder::new("tool")?, Folder::new("tool-out")?);
        let sandbox = Sandbox {
            build: Some(BuildDir {
                var: "SAMPLE_BUILD".to_owned(),
                path: out.0.clone(),
            }),
            prepare: Vec::new(),
            ..Sandbox::default()
        };
        let run = format!(r#"echo 'missing-tool: sample' > "$KAPEL_TOOL_REPORT"; exit {TOOL_MISSING_EXIT}"#);
        let got = run_gate_report(&folder.0, &[step(&run, false)], &Limiter::default(), &sandbox);
        assert_eq!(got.gate.steps[0].exit, None);
        assert_eq!(got.missing_tools, ["sample"]);
        assert!(got.crashed.is_empty());
        assert_eq!(std::fs::read_dir(&out.0)?.count(), 0);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_stack_tool_not_on_the_device_is_no_result() -> std::io::Result<()> {
        let folder = Folder::new("stack-tool")?;
        let mut sandbox = Sandbox::default();
        sandbox.host.path = "/usr/bin:/bin".into();
        let report = |run: &str| run_gate_report(&folder.0, &[step(run, false)], &Limiter::default(), &sandbox);
        let got = report("uv sync");
        let unstarted = Unstarted {
            step: "uv sync".to_owned(),
            text: "uv is not on this device".to_owned(),
        };
        assert_eq!((got.gate.steps[0].exit, got.unstarted), (None, vec![unstarted]));
        assert_eq!((got.missing_tools, got.crashed), (vec!["uv".to_owned()], Vec::new()));
        assert_eq!(report("nosuchprogram").gate.steps[0].exit, Some(127));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_steps_after_a_missing_tool_still_run() -> std::io::Result<()> {
        let folder = Folder::new("tool-later")?;
        let missing = format!("exit {TOOL_MISSING_EXIT}");
        for (later, outcome) in [
            (1, kapel_model::RunOutcome::Red),
            (0, kapel_model::RunOutcome::NoResult),
        ] {
            let steps = [step(&missing, false), step(&format!("exit {later}"), false)];
            let gate = run_gate(&folder.0, &steps, &Limiter::default());
            assert_eq!(gate.steps[1].exit, Some(later));
            assert_eq!(gate.outcome(), outcome);
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_runner_absent_from_the_venv_is_a_missing_tool_not_red() -> std::io::Result<()> {
        let folder = Folder::new("runner-missing")?;
        let venv = Folder::new("runner-venv")?;
        std::fs::create_dir_all(venv.0.join("bin"))?;
        let sandbox = Sandbox {
            venv: Some(venv.0.clone()),
            prepare: Vec::new(),
            ..Sandbox::default()
        };
        let steps = [step("python3 -m pytest -q", false), step("true", false)];
        let got = run_gate_report(&folder.0, &steps, &Limiter::default(), &sandbox);
        assert_eq!(got.gate.steps[0].exit, None);
        assert_eq!(got.missing_tools, ["pytest"]);
        let text = "pytest is not in the gate environment";
        assert!(got.unstarted.iter().any(|one| one.text == text) && got.crashed.is_empty());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_coverage_module_without_its_command_is_not_missing_and_runs() -> std::io::Result<()> {
        let folder = Folder::new("module-only")?;
        let venv = Folder::new("module-only-venv")?;
        let module = venv.0.join("lib/python3.12/site-packages/coverage");
        std::fs::create_dir_all(&module)?;
        std::fs::write(module.join("__main__.py"), "")?;
        std::fs::create_dir_all(venv.0.join("bin"))?;
        let python = venv.0.join("bin/python");
        std::fs::write(&python, "#!/bin/sh\necho \"$@\"\n")?;
        std::fs::set_permissions(&python, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        let sandbox = Sandbox {
            venv: Some(venv.0.clone()),
            prepare: Vec::new(),
            ..Sandbox::default()
        };
        let steps = [step(r#"test "$(coverage run)" = "-m coverage run""#, false)];
        let got = run_gate_report(&folder.0, &steps, &Limiter::default(), &sandbox);
        assert_eq!((got.gate.steps[0].exit, got.missing_tools), (Some(0), Vec::new()));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_setup_py_step_without_setuptools_is_a_missing_tool_and_runs_with_it() -> std::io::Result<()> {
        let (folder, venv) = (Folder::new("setup-py")?, Folder::new("setup-py-venv")?);
        std::fs::write(folder.0.join("setup.py"), "")?;
        let sandbox = Sandbox {
            venv: Some(venv.0.clone()),
            prepare: Vec::new(),
            ..Sandbox::default()
        };
        let steps = [step("python3 setup.py -q sdist", false)];
        let without = run_gate_report(&folder.0, &steps, &Limiter::default(), &sandbox);
        assert_eq!(
            (without.gate.steps[0].exit, without.missing_tools),
            (None, vec!["setuptools".to_owned()])
        );
        assert_eq!(without.missing_steps, [steps[0].name.as_str()]);
        let package = venv.0.join("lib/python3.12/site-packages/setuptools");
        std::fs::create_dir_all(&package)?;
        std::fs::write(package.join("__init__.py"), "")?;
        let with = run_gate_report(&folder.0, &steps, &Limiter::default(), &sandbox);
        assert_eq!((with.gate.steps[0].exit, with.missing_tools), (Some(0), Vec::new()));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_wanted_coverage_gives_an_environment_to_a_project_that_declares_nothing() -> std::io::Result<()> {
        let (_units, _data, unit, sandbox) = new_project("wanted-coverage")?;
        let (store, _venv) = store_with_env(&unit, &sandbox)?;
        let venv = store.root().join("deps/py-bare-coverage");
        crate::pyuv::done(&venv).map_err(io::Error::other)?;
        envrunners::want(&store.root().join("deps"), "coverage").map_err(std::io::Error::other)?;
        MAY_INSTALL.set(true);
        let ready = with_dependencies(&unit, &sandbox, Some(&store), &[], None, false);
        assert_eq!(ready.map(|sandbox| sandbox.venv), Ok(Some(venv)));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_steps_after_an_absent_stack_tool_still_run() -> std::io::Result<()> {
        let folder = Folder::new("stack-tool-later")?;
        // A search path of its own: the device may have a system uv.
        let bin = folder.0.join("bin");
        std::fs::create_dir(&bin)?;
        for name in ["bash", "bwrap", "true"] {
            std::os::unix::fs::symlink(Path::new("/usr/bin").join(name), bin.join(name))?;
        }
        let mut sandbox = Sandbox::default();
        sandbox.host.path = bin.into();
        let steps = [step("uv sync", false), step("true", false)];
        let got = run_gate_report(&folder.0, &steps, &Limiter::default(), &sandbox);
        let exits: Vec<_> = got.gate.steps.iter().map(|step| step.exit).collect();
        assert_eq!(exits, [None, Some(0)]);
        assert_eq!(got.missing_tools, ["uv"]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_python_project_gets_the_analyser_or_the_reason() -> std::io::Result<()> {
        let (folder, data) = (Folder::new("analyser")?, Folder::new("analyser-data")?);
        std::fs::write(folder.0.join("requirements.txt"), "")?;
        let mut sandbox = Sandbox::default();
        sandbox.host.path = "/usr/bin:/bin".into();
        sandbox.host.data_home.clone_from(&data.0);
        let run = format!("command -v bandit || exit {TOOL_MISSING_EXIT}");
        let report = || run_gate_report(&folder.0, &[step(&run, false)], &Limiter::default(), &sandbox);
        INSTALL.set(|_, _| Err("no index".to_owned()));
        let got = report();
        let reason = "bandit could not be installed: no index".to_owned();
        assert_eq!((got.gate.steps[0].exit, got.prepare_output), (None, Some(reason)));
        INSTALL.set(|_, tools| {
            let bin = tools.join("fake").join("bin");
            std::fs::create_dir_all(&bin).map_err(|error| error.to_string())?;
            std::os::unix::fs::symlink("/bin/true", bin.join("bandit")).map_err(|error| error.to_string())?;
            Ok(bin)
        });
        let got = report();
        assert_eq!((got.gate.steps[0].exit, got.prepare_output), (Some(0), None));
        // The step is not shown the store, so with no build folder it is told of no list.
        std::fs::write(folder.0.join("requirements.txt"), "requests==2.31.0\n")?;
        PAGES.set(|_| Some(r#"{"results":[{}]}"#.to_owned()));
        let none = r#"test -z "${KAPEL_REGISTRY_LIST+set}${KAPEL_ADVISORY_LIST+set}""#;
        let got = run_gate_in(&folder.0, &[step(none, false)], &Limiter::default(), &sandbox);
        assert_eq!(got.steps[0].exit, Some(0));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_setup_py_project_gets_the_analyser() -> std::io::Result<()> {
        let (folder, data) = (Folder::new("setup-py")?, Folder::new("setup-py-data")?);
        std::fs::write(folder.0.join("setup.py"), "")?;
        let mut sandbox = Sandbox::default();
        sandbox.host.path = "/usr/bin:/bin".into();
        sandbox.host.data_home.clone_from(&data.0);
        INSTALL.set(|tool, _| Err(format!("no {tool}")));
        let got = run_gate_report(&folder.0, &[step("true", false)], &Limiter::default(), &sandbox);
        let reason = "bandit could not be installed: no bandit";
        assert_eq!(got.prepare_output.as_deref(), Some(reason));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_coverage_install_into_the_project_environment_is_reported() -> std::io::Result<()> {
        let (folder, data) = (Folder::new("coverage")?, Folder::new("coverage-data")?);
        std::fs::write(folder.0.join("requirements.txt"), "")?;
        let mut sandbox = Sandbox::default();
        sandbox.host.path = "/usr/bin:/bin".into();
        sandbox.host.data_home.clone_from(&data.0);
        std::fs::create_dir(data.0.join("venv"))?;
        sandbox.venv = Some(data.0.join("venv"));
        INSTALL.set(|tool, env| Err(format!("no {tool} in {}", env.display())));
        let got = run_gate_report(&folder.0, &[step("true", false)], &Limiter::default(), &sandbox);
        let reason = format!(
            "coverage could not be installed: no coverage in {}",
            data.0.join("venv").display()
        );
        assert!(got.prepare_output.is_some_and(|text| text.ends_with(&reason)));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_typescript_project_gets_eslint_beside_bandit_or_the_reason() -> std::io::Result<()> {
        let (folder, data) = (Folder::new("eslint")?, Folder::new("eslint-data")?);
        std::fs::write(folder.0.join("requirements.txt"), "")?;
        std::fs::write(folder.0.join("package.json"), "{}")?;
        let node = data.0.join("node-bin");
        std::fs::create_dir(&node)?;
        for name in ["node", "npm"] {
            std::fs::write(node.join(name), "")?;
        }
        let mut sandbox = Sandbox::default();
        sandbox.host.path = format!("{}:/usr/bin:/bin", node.display()).into();
        sandbox.host.data_home.clone_from(&data.0);
        INSTALL.set(|tool, _| Err(format!("no {tool}")));
        let got = run_gate_report(&folder.0, &[step("true", false)], &Limiter::default(), &sandbox);
        let reasons = "bandit could not be installed: no bandit\neslint could not be installed: no eslint\nc8 could not be installed: no c8";
        assert_eq!(got.prepare_output.as_deref(), Some(reasons));
        INSTALL.set(|tool, tools| {
            let copy = tools.join(tool);
            let bin = copy.join(if tool == "bandit" { "bin" } else { "node_modules/.bin" });
            std::fs::create_dir_all(&bin).map_err(|error| error.to_string())?;
            std::os::unix::fs::symlink("/bin/true", bin.join(tool)).map_err(|error| error.to_string())?;
            std::fs::write(copy.join("eslint.config.mjs"), "").map_err(|error| error.to_string())?;
            Ok(if tool == "bandit" { bin } else { copy })
        });
        let run = r#"command -v bandit && command -v c8 && "$KAPEL_ESLINT" && test -f "$KAPEL_ESLINT_CONFIG" && ! touch "$KAPEL_ESLINT_CONFIG""#;
        let got = run_gate_report(&folder.0, &[step(run, false)], &Limiter::default(), &sandbox);
        assert_eq!((got.gate.steps[0].exit, got.prepare_output), (Some(0), None));
        std::fs::create_dir_all(folder.0.join("node_modules/.bin"))?;
        std::fs::write(folder.0.join("node_modules/.bin/eslint"), "")?;
        let unset = r#"test -z "${KAPEL_ESLINT+set}${KAPEL_ESLINT_CONFIG+set}""#;
        let got = run_gate_in(&folder.0, &[step(unset, false)], &Limiter::default(), &sandbox);
        assert_eq!(got.steps[0].exit, Some(0));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_step_killed_by_a_signal_is_no_result() -> std::io::Result<()> {
        let folder = Folder::new("signal")?;
        let killed = [step("kill -KILL $$", false)];
        assert_eq!(exits(&folder, &killed, &Limiter::default()), [None]);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_clippy_add_is_told_and_the_steps_still_run() -> std::io::Result<()> {
        let (folder, data) = (Folder::new("clippy")?, Folder::new("clippy-data")?);
        std::fs::write(folder.0.join("Cargo.toml"), "")?;
        std::fs::write(data.0.join("rustup"), "")?;
        let mut sandbox = Sandbox {
            prepare: vec![Prepare::Lists],
            ..Sandbox::default()
        };
        sandbox.host.path = format!("{}:/usr/bin:/bin", data.0.display()).into();
        sandbox.host.data_home.clone_from(&data.0);
        CLIPPY.set(|_| None);
        let got = run_gate_report(&folder.0, &[step("true", false)], &Limiter::default(), &sandbox);
        let reason = "clippy could not be added: cargo gave no result".to_owned();
        assert_eq!((got.gate.steps[0].exit, got.prepare_output), (Some(0), Some(reason)));
        // The runner fails every command, so `None` says that nothing was run.
        assert_eq!(with_clippy(&data.0, &sandbox, None), None);
        let unlisted = Sandbox {
            prepare: Vec::new(),
            ..sandbox.clone()
        };
        assert_eq!(with_clippy(&folder.0, &unlisted, None), None);
        // Without rustup on the host path nothing is asked.
        std::fs::remove_file(data.0.join("rustup"))?;
        sandbox.host.path = data.0.clone().into();
        assert_eq!(with_clippy(&folder.0, &sandbox, None), None);
        Ok(())
    }
}
