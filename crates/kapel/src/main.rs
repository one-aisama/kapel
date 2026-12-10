//! Entry point of the `kapel` program: parses the command line and resolves the default paths.

#[macro_use]
mod logline;

use kapel::detach::{RELAY, relay};
use kapel::drive::{Driver, TURN, serve_loop_serving};
use kapel::localconfig::local_config_text;
use kapel::localdevices::list_devices;
use kapel::serve::{journaled_drivers, local_driver, local_drivers, serving_pages};
use kapel::serving::Serving;
use kapel::stop::stop;
use kapel::tuicore::{TuiCore, installed_program, launch};
use kapel::wingate::RUNNER;
use kapel::wire_projectcli::{on_stopped_core, rebaseline, register, run, run_step};
use kapel::wire_register::{ask_core, connect_in};
use kapel_core::channel::{UnixStream, connect};
use kapel_core::core::Core;
use kapel_core::failures::agent_check_unavailable;
use kapel_core::peer::CHECKS_CLIENTS;
#[cfg(unix)]
use kapel_core::peer::MARKER;
use kapel_core::protocol::Response;
use kapel_core::server::request;
use kapel_project::card::ProjectKind;
use kapel_tui::nocore::CoreAccess;
use kapel_tui::source::Offline;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const USAGE: &str = "usage: kapel [--version] | serve [--journal <path>] [--socket <path>] [--project <dir>]... [--device <id> (with exactly one --project)] | start [--journal <path>] [--socket <path>] [--project <dir>]... | status [--socket <path>] | stop [--socket <path>] | register --project <dir> --kind new|existing [--journal <path>] [--socket <path>] | step <step> --project <dir> [--journal <path>] [--socket <path>] | baseline --project <dir> --what <text> --why <text> [--journal <path>] [--socket <path>] | device list | device connect <id> --project <folder> [--journal <path>] | tui [--sample] [--lang ru|en] [--shot <id> [WxH]]";

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Command {
    Version,
    Serve {
        journal: Option<PathBuf>,
        socket: Option<PathBuf>,
        /// The folders of the projects whose build loops the core runs.
        projects: Vec<PathBuf>,
        /// The ssh device the project is built on.
        device: Option<String>,
    },
    Start {
        journal: Option<PathBuf>,
        socket: Option<PathBuf>,
        /// The folders handed to the core when `start` launches it.
        projects: Vec<PathBuf>,
    },
    Status {
        socket: Option<PathBuf>,
    },
    Stop {
        socket: Option<PathBuf>,
    },
    Register {
        project: PathBuf,
        kind: ProjectKind,
        journal: Option<PathBuf>,
        socket: Option<PathBuf>,
    },
    Step {
        step: String,
        project: PathBuf,
        journal: Option<PathBuf>,
        socket: Option<PathBuf>,
    },
    Baseline {
        project: PathBuf,
        what: String,
        why: String,
        journal: Option<PathBuf>,
        socket: Option<PathBuf>,
    },
    DeviceList,
    DeviceConnect {
        id: String,
        project: PathBuf,
        journal: Option<PathBuf>,
    },
    /// The terminal interface, with the arguments after `tui` for it to parse.
    Tui(Vec<String>),
    /// Hidden: how `start` launches the core on Windows.
    Relay,
    /// Hidden: runs the gate step of a request file inside the Windows gate user.
    GateRunner(PathBuf),
}

/// Parses the arguments after the program name; the error is the usage text.
fn parse(args: &[String]) -> Result<Command, &'static str> {
    let mut rest = args.iter().skip(1).map(String::as_str);
    let name = rest.next();
    if name == Some("device") {
        return parse_device(rest);
    }
    if name == Some("tui") {
        return Ok(Command::Tui(rest.map(String::from).collect()));
    }
    if name == Some(RUNNER) {
        return match (rest.next(), rest.next()) {
            (Some(request), None) => Ok(Command::GateRunner(request.into())),
            _ => Err(USAGE),
        };
    }
    let step = if name == Some("step") {
        rest.next().map(String::from)
    } else {
        None
    };
    let (mut journal, mut socket, mut kind, mut device) = (None, None, None, None);
    let (mut what, mut why) = (None, None);
    let mut projects = Vec::new();
    while let Some(flag) = rest.next().filter(|_| !matches!(name, None | Some("--version"))) {
        let value = rest.next().map(PathBuf::from).ok_or(USAGE)?;
        match flag {
            "--journal" if !matches!(name, Some("status" | "stop")) => journal = Some(value),
            "--socket" => socket = Some(value),
            "--project" if matches!(name, Some("serve" | "start" | "register" | "step" | "baseline")) => {
                projects.push(value)
            }
            "--device" if name == Some("serve") => device = Some(value.to_str().ok_or(USAGE)?.to_string()),
            "--what" if name == Some("baseline") => what = Some(value.to_string_lossy().into_owned()),
            "--why" if name == Some("baseline") => why = Some(value.to_string_lossy().into_owned()),
            "--kind" if name == Some("register") => {
                kind = Some(match value.to_str() {
                    Some("new") => ProjectKind::New,
                    Some("existing") => ProjectKind::Existing,
                    _ => return Err(USAGE),
                })
            }
            _ => return Err(USAGE),
        }
    }
    if device.is_some() && projects.len() != 1 {
        return Err(USAGE);
    }
    match name {
        None | Some("--version") if rest.next().is_none() => Ok(Command::Version),
        Some("serve") => Ok(Command::Serve {
            journal,
            socket,
            projects,
            device,
        }),
        Some("start") => Ok(Command::Start {
            journal,
            socket,
            projects,
        }),
        Some("status") => Ok(Command::Status { socket }),
        Some("stop") => Ok(Command::Stop { socket }),
        Some("register") => Ok(Command::Register {
            project: projects.pop().ok_or(USAGE)?,
            kind: kind.ok_or(USAGE)?,
            journal,
            socket,
        }),
        Some("step") => Ok(Command::Step {
            step: step.ok_or(USAGE)?,
            project: projects.pop().ok_or(USAGE)?,
            journal,
            socket,
        }),
        Some("baseline") => Ok(Command::Baseline {
            project: projects.pop().ok_or(USAGE)?,
            what: what.ok_or(USAGE)?,
            why: why.ok_or(USAGE)?,
            journal,
            socket,
        }),
        Some(RELAY) => Ok(Command::Relay),
        _ => Err(USAGE),
    }
}

/// Parses the arguments after `device`.
fn parse_device<'a>(mut rest: impl Iterator<Item = &'a str>) -> Result<Command, &'static str> {
    match rest.next() {
        Some("list") if rest.next().is_none() => Ok(Command::DeviceList),
        Some("connect") => {
            let id = rest.next().filter(|id| !id.starts_with('-')).ok_or(USAGE)?;
            let (mut project, mut journal) = (None, None);
            while let Some(flag) = rest.next() {
                let value = rest.next().map(PathBuf::from).ok_or(USAGE)?;
                match flag {
                    "--project" => project = Some(value),
                    "--journal" => journal = Some(value),
                    _ => return Err(USAGE),
                }
            }
            Ok(Command::DeviceConnect {
                id: id.to_string(),
                project: project.ok_or(USAGE)?,
                journal,
            })
        }
        _ => Err(USAGE),
    }
}

/// Writes the ssh devices of the local config, one per line; exit code 1 when the config cannot be read.
fn device_list(env: &dyn Fn(&str) -> Option<String>, out: &mut impl Write) -> i32 {
    match local_config_text(env).and_then(|config| list_devices(&config)) {
        Ok(lines) => {
            for line in lines {
                let _ = writeln!(out, "{line}");
            }
            0
        }
        Err(e) => {
            eprintln!("kapel device list: {e}");
            1
        }
    }
}

/// Connects the device for the project of `project` on the journal of a stopped core, or asks the running one to.
fn device_connect(journal: &Path, socket: &Path, id: &str, project: &Path) -> Result<String, String> {
    let config = local_config_text(&|k| std::env::var(k).ok())?;
    let folder = std::fs::canonicalize(project).map_err(|e| format!("{}: {e}", project.display()))?;
    let args = serde_json::json!({"id": id, "folder": folder});
    ask_core(socket, "connect_device", &args)
        .unwrap_or_else(|| on_stopped_core(journal, socket, |core| connect_in(core, &config, id, project)))
}

/// Journal and socket paths by the rules of this system; `None` without a home directory.
fn default_paths(env: &dyn Fn(&str) -> Option<String>) -> Option<(PathBuf, PathBuf)> {
    if cfg!(windows) {
        windows_paths(env)
    } else {
        unix_paths(env)
    }
}

/// Windows rules: both files in the per-user local data directory.
fn windows_paths(env: &dyn Fn(&str) -> Option<String>) -> Option<(PathBuf, PathBuf)> {
    let dir = PathBuf::from(env("LOCALAPPDATA")?).join("kapel");
    Some((dir.join("journal.jsonl"), dir.join("core.sock")))
}

/// Unix rules: the user data and runtime directories.
fn unix_paths(env: &dyn Fn(&str) -> Option<String>) -> Option<(PathBuf, PathBuf)> {
    let data = env("XDG_DATA_HOME").map_or_else(
        || env("HOME").map(|h| PathBuf::from(h).join(".local/share")),
        |d| Some(d.into()),
    )?;
    let runtime = env("XDG_RUNTIME_DIR").map_or_else(|| data.clone(), PathBuf::from);
    Some((data.join("kapel/journal.jsonl"), runtime.join("kapel/core.sock")))
}

/// Makes the drivers on the opened core, so what it journals is in the served journal.
type DriverBuilder = Box<dyn FnOnce(&mut Core) -> Result<Vec<Driver>, String>>;

/// Opens the core on `journal` and serves it on `socket` until `stop` is set, turning the drivers that are built.
fn serve_core(
    journal: &Path,
    socket: &Path,
    stop: Arc<AtomicBool>,
    build: Option<DriverBuilder>,
) -> Result<(), String> {
    for dir in [journal.parent(), socket.parent()].into_iter().flatten() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if UnixStream::connect(socket).is_ok() {
        return Err(format!("a core is already running on {}", socket.display()));
    }
    let env = std::env::vars_os().filter_map(|(n, v)| Some((n.into_string().ok()?, v.into_string().ok()?)));
    let config = local_config_text(&|name| std::env::var(name).ok())?;
    let pairs = kapel::wire_secrets::secrets(env, &config)?;
    kapel_journal::corelog::set_secrets(pairs.clone());
    let mut core = Core::open_with_secrets(journal, pairs).map_err(|e| e.to_string())?;
    if let Some(mut event) = agent_check_unavailable(CHECKS_CLIENTS) {
        event.seq = core.next_seq().map_err(|e| e.to_string())?;
        core.append(event).map_err(|e| e.to_string())?;
    }
    kapel::firststart::prepare(&mut core)?;
    if build.is_none()
        && let Err(error) = kapel::localready::check(&mut core, "claude", &config)
    {
        eprintln!("kapel serve: the local device is not checked: {error}");
    }
    let unpinned = build.is_none();
    let local = unpinned.then(|| kapel::localready::LocalWatch::new("claude".to_string(), config.clone()));
    let drivers = build.map(|build| build(&mut core)).transpose()?.unwrap_or_default();
    let restored = journaled_drivers(&mut core, &drivers, local_driver);
    let serving = Serving::default();
    // The pages know the restored projects from the start; the loop takes their drivers from the handle.
    let pages = serving_pages(
        drivers.iter().chain(&restored),
        &serving,
        &config,
        unpinned.then(|| "claude".to_string()),
    )?;
    restored.into_iter().for_each(|driver| serving.add(driver));
    serve_loop_serving(core, socket, stop, TURN, drivers, pages, serving, local).map_err(|e| e.to_string())
}

/// Gives this process `KAPEL_CORE=<own process id>`, so every process it starts later carries the mark (R-021).
/// Setting the own environment is unsafe in this edition: the program replaces itself instead and keeps its id.
/// Must run before any thread starts; an error means the mark could not be set.
#[cfg(unix)]
fn mark_core() -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let own = std::process::id().to_string();
    if std::env::var_os(MARKER).is_some_and(|value| *value == *own) {
        return Ok(());
    }
    let mut args = std::env::args_os();
    let mut marked = std::process::Command::new(std::env::current_exe()?);
    if let Some(name) = args.next() {
        marked.arg0(name);
    }
    // `exec` returns only when it failed.
    Err(marked.args(args).env(MARKER, own).exec())
}

/// Only Linux checks who is at the other end of the socket: other systems need no mark.
#[cfg(not(unix))]
fn mark_core() -> std::io::Result<()> {
    Ok(())
}

/// Makes sure a core answers on `socket`, starting a detached one if none does; exit code 1 when it cannot.
fn start(journal: &Path, socket: &Path, projects: &[PathBuf]) -> i32 {
    if UnixStream::connect(socket).is_ok() {
        println!("kapel core is already running");
        if !projects.is_empty() {
            println!("the given project folders were not applied: the running core keeps its own");
        }
        return 0;
    }
    let log = journal.with_file_name("core.log");
    match std::env::current_exe().and_then(|exe| launch(&exe, journal, socket, projects, &log)) {
        Ok(pid) => {
            println!("kapel core started, pid {pid}");
            0
        }
        Err(e) => {
            eprintln!("kapel start: {e}; see {}", log.display());
            1
        }
    }
}

/// Longest `status` waits for the state of a core it has connected to.
const STATUS_WAIT: Duration = Duration::from_secs(5);

/// Asks the core on `socket` for its units and writes `<id> <status or ->` per line; exit code 3 when nothing can be
/// connected to, 1 with the core's message when it answers with an error, 4 when it gives no state and no error within
/// `wait` or before it closes.
fn status(socket: &Path, out: &mut impl Write, wait: Duration) -> i32 {
    // `request` does not tell a failed connect from a failed reply, so the connect is tried on its own first.
    if connect(socket).is_err() {
        drop(writeln!(out, "kapel core is not running"));
        return 3;
    }
    // The first error is the cause: after a refused hello the core refuses the state request too.
    let answer = request(socket, "{\"type\":\"state\"}", wait).ok().and_then(|lines| {
        lines.iter().find_map(|l| match serde_json::from_str(l) {
            Ok(Response::State { units, journal_fault }) => Some(Ok((units, journal_fault))),
            Ok(Response::Error { message, .. }) => Some(Err(message)),
            _ => None,
        })
    });
    let (units, fault) = match answer {
        Some(Ok(state)) => state,
        Some(Err(message)) => {
            drop(writeln!(out, "kapel core error: {message}"));
            return 1;
        }
        None => {
            drop(writeln!(out, "kapel core is busy"));
            return 4;
        }
    };
    if let Some(line) = kapel::wire_health::fault_line(fault.as_deref()) {
        let _ = writeln!(out, "{line}");
    }
    for unit in units {
        let status = serde_json::to_value(unit.status).ok();
        let _ = writeln!(
            out,
            "{} {}",
            unit.id,
            status.as_ref().and_then(|v| v.as_str()).unwrap_or("-")
        );
    }
    0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let command = parse(&args).unwrap_or_else(|usage| {
        eprintln!("{usage}");
        std::process::exit(2);
    });
    let defaults = default_paths(&|k| std::env::var(k).ok());
    let (default_journal, default_socket) = defaults.clone().unzip();
    let paths = |journal: Option<PathBuf>, socket: Option<PathBuf>| {
        journal
            .or(defaults.clone().map(|d| d.0))
            .zip(socket.or(defaults.clone().map(|d| d.1)))
    };
    let code = match command {
        Command::Version => {
            println!("kapel {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Command::Serve {
            journal,
            socket,
            projects,
            device,
        } => match (journal.or(default_journal), socket.or(default_socket)) {
            (Some(journal), Some(socket)) => {
                let build = (!projects.is_empty())
                    .then(|| -> DriverBuilder { Box::new(move |core| local_drivers(core, projects, device)) });
                let marked = mark_core().map_err(|e| format!("cannot mark the process: {e}"));
                let stamped = kapel::logstamp::install();
                if let Err(e) = &stamped {
                    eprintln!("kapel serve: the log lines get no time: {e}");
                }
                eprintln!(
                    "kapel core {} started, pid {}",
                    env!("CARGO_PKG_VERSION"),
                    std::process::id()
                );
                let served =
                    marked.and_then(|()| serve_core(&journal, &socket, Arc::new(AtomicBool::new(false)), build));
                let code = served.map_or_else(
                    |e| {
                        eprintln!("kapel serve: {e}");
                        1
                    },
                    |()| 0,
                );
                stamped.into_iter().for_each(kapel::logstamp::Stamped::finish);
                code
            }
            _ => {
                eprintln!("kapel serve: no home directory; pass --journal and --socket");
                2
            }
        },
        Command::Start {
            journal,
            socket,
            projects,
        } => match (journal.or(default_journal), socket.or(default_socket)) {
            (Some(journal), Some(socket)) => start(&journal, &socket, &projects),
            _ => {
                eprintln!("kapel start: no home directory; pass --journal and --socket");
                2
            }
        },
        Command::Status { socket } => match socket.or(default_socket) {
            Some(socket) => status(&socket, &mut std::io::stdout(), STATUS_WAIT),
            None => {
                eprintln!("kapel status: no home directory; pass --socket");
                2
            }
        },
        Command::Register {
            project,
            kind,
            journal,
            socket,
        } => run("register", paths(journal, socket), |j, s| {
            register(j, s, &project, kind)
        }),
        Command::Step {
            step,
            project,
            journal,
            socket,
        } => run("step", paths(journal, socket), |j, s| run_step(j, s, &project, &step)),
        Command::Baseline {
            project,
            what,
            why,
            journal,
            socket,
        } => run("baseline", paths(journal, socket), |j, s| {
            rebaseline(j, s, &project, &what, &why)
        }),
        Command::DeviceList => device_list(&|k| std::env::var(k).ok(), &mut std::io::stdout()),
        Command::DeviceConnect { id, project, journal } => run("device connect", paths(journal, None), |j, s| {
            device_connect(j, s, &id, &project)
        }),
        Command::Relay => relay().map_or(1, |()| 0),
        // Exit 0 only when the result file was written.
        Command::GateRunner(request) => kapel_runs::winrunner::run_request(&request).map_or_else(
            |e| {
                eprintln!("kapel gate-runner: {e}");
                1
            },
            |()| 0,
        ),
        Command::Tui(list) => {
            // Without a home directory there are no default paths, so no core to reach or to start.
            let access = defaults.clone().map(|(journal, socket)| {
                let program = installed_program;
                Box::new(TuiCore {
                    program,
                    journal,
                    socket,
                    busy: false,
                    pending: None,
                }) as Box<dyn CoreAccess>
            });
            kapel_tui::cli::main_with(&list, Box::new(Offline), access).map_or_else(
                |e| {
                    eprintln!("kapel tui: {e}");
                    1
                },
                |()| 0,
            )
        }
        Command::Stop { socket } => match socket.or(default_socket) {
            Some(socket) => stop(&socket, &mut std::io::stdout()),
            None => {
                eprintln!("kapel stop: no home directory; pass --socket");
                2
            }
        },
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::channel::{UnixListener, admit, owner_only};
    use kapel_core::server::serve_ticking;
    use std::io::{BufRead, BufReader, ErrorKind};
    use std::time::Instant;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_hidden_gate_runner_takes_one_request_path() {
        let runner = parse(&args(&["kapel", "gate-runner", "request.json"]));
        assert_eq!(runner, Ok(Command::GateRunner("request.json".into())));
        assert_eq!(parse(&args(&["kapel", "gate-runner"])), Err(USAGE));
        assert_eq!(parse(&args(&["kapel", "gate-runner", "a", "b"])), Err(USAGE));
        assert!(!USAGE.contains(RUNNER));
    }

    #[test]
    fn parses_every_command_and_rejects_the_rest() {
        assert_eq!(parse(&args(&["kapel"])), Ok(Command::Version));
        assert_eq!(parse(&args(&["kapel", "--version"])), Ok(Command::Version));
        assert_eq!(
            parse(&args(&["kapel", "serve"])),
            Ok(Command::Serve {
                journal: None,
                socket: None,
                projects: Vec::new(),
                device: None
            })
        );
        let flags = parse(&args(&["kapel", "serve", "--journal", "j", "--socket", "s"]));
        assert_eq!(
            flags,
            Ok(Command::Serve {
                journal: Some("j".into()),
                socket: Some("s".into()),
                projects: Vec::new(),
                device: None
            })
        );
        let project = parse(&args(&["kapel", "serve", "--project", "d"]));
        assert_eq!(
            project,
            Ok(Command::Serve {
                journal: None,
                socket: None,
                projects: vec!["d".into()],
                device: None
            })
        );
        let device = parse(&args(&["kapel", "serve", "--project", "d", "--device", "x"]));
        assert!(matches!(device, Ok(Command::Serve { device: Some(_), .. })));
        let two = parse(&args(&["kapel", "serve", "--project", "d", "--project", "e"]));
        assert!(matches!(two, Ok(Command::Serve { projects, .. }) if projects == ["d", "e"].map(PathBuf::from)));
        let start = parse(&args(&["kapel", "start", "--project", "d", "--project", "e"]));
        assert!(matches!(start, Ok(Command::Start { projects, .. }) if projects == ["d", "e"].map(PathBuf::from)));
        let status = parse(&args(&["kapel", "status", "--socket", "s"]));
        assert_eq!(
            status,
            Ok(Command::Status {
                socket: Some("s".into())
            })
        );
        let stop = parse(&args(&["kapel", "stop", "--socket", "s"]));
        assert_eq!(
            stop,
            Ok(Command::Stop {
                socket: Some("s".into())
            })
        );
        let (reg, step) = (
            parse(&args(&[
                "kapel",
                "register",
                "--project",
                "d",
                "--kind",
                "existing",
                "--socket",
                "s",
            ])),
            parse(&args(&["kapel", "step", "stack", "--project", "d", "--journal", "j"])),
        );
        assert_eq!(
            reg,
            Ok(Command::Register {
                project: "d".into(),
                kind: ProjectKind::Existing,
                journal: None,
                socket: Some("s".into())
            })
        );
        assert_eq!(
            step,
            Ok(Command::Step {
                step: "stack".into(),
                project: "d".into(),
                journal: Some("j".into()),
                socket: None
            })
        );
        let base = parse(&args(&[
            "kapel",
            "baseline",
            "--project",
            "d",
            "--what",
            "w",
            "--why",
            "y",
        ]));
        assert_eq!(
            base,
            Ok(Command::Baseline {
                project: "d".into(),
                what: "w".into(),
                why: "y".into(),
                journal: None,
                socket: None
            })
        );
        for bad in [
            &["kapel", "nope"][..],
            &["kapel", "baseline", "--project", "d", "--what", "w"],
            &["kapel", "baseline", "--what", "w", "--why", "y"],
            &["kapel", "step", "stack", "--what", "w"],
            &["kapel", "register", "--project", "d"],
            &["kapel", "register", "--kind", "new"],
            &["kapel", "register", "--project", "d", "--kind", "old"],
            &["kapel", "step", "--project", "d"],
            &["kapel", "step", "stack"],
            &["kapel", "step", "stack", "--project", "d", "--kind", "new"],
            &["kapel", "status", "--journal", "j"],
            &["kapel", "stop", "--journal", "j"],
            &["kapel", "serve", "--socket"],
            &["kapel", "status", "--project", "d"],
            &["kapel", "start", "--device", "x"],
            &["kapel", "start", "--kind", "new"],
            &["kapel", "serve", "--device", "x"],
            &["kapel", "serve", "--project", "d", "--project", "e", "--device", "x"],
            &["kapel", "register", "--project", "d", "--kind", "new", "--device", "x"],
        ] {
            assert_eq!(parse(&args(bad)), Err(USAGE));
        }
    }

    #[test]
    fn parses_the_device_commands_and_rejects_the_rest() {
        assert_eq!(parse(&args(&["kapel", "device", "list"])), Ok(Command::DeviceList));
        for (flags, journal) in [(&[][..], None), (&["--journal", "j"][..], Some("j".into()))] {
            let mut line = args(&["kapel", "device", "connect", "dev-a", "--project", "d"]);
            line.extend(args(flags));
            let expected = Command::DeviceConnect {
                id: "dev-a".into(),
                project: "d".into(),
                journal,
            };
            assert_eq!(parse(&line), Ok(expected));
        }
        for bad in [
            &["kapel", "device"][..],
            &["kapel", "device", "nope"],
            &["kapel", "device", "list", "--journal", "j"],
            &["kapel", "device", "connect"],
            &["kapel", "device", "connect", "--project", "d"],
            &["kapel", "device", "connect", "dev-a"],
            &["kapel", "device", "connect", "dev-a", "--project"],
            &["kapel", "device", "connect", "dev-a", "--project", "d", "--kind", "new"],
        ] {
            assert_eq!(parse(&args(bad)), Err(USAGE));
        }
    }

    #[test]
    fn tui_takes_the_remaining_arguments_as_they_are() {
        let parsed = parse(&args(&["kapel", "tui", "--shot", "main", "80x24"]));
        assert_eq!(parsed, Ok(Command::Tui(args(&["--shot", "main", "80x24"]))));
        assert_eq!(parse(&args(&["kapel", "tui"])), Ok(Command::Tui(Vec::new())));
    }

    #[test]
    fn unix_paths_follow_the_xdg_variables_then_home() {
        let xdg = |k: &str| {
            (k == "XDG_DATA_HOME")
                .then(|| "/d".to_string())
                .or((k == "XDG_RUNTIME_DIR").then(|| "/r".to_string()))
        };
        assert_eq!(
            unix_paths(&xdg),
            Some(("/d/kapel/journal.jsonl".into(), "/r/kapel/core.sock".into()))
        );
        let home = |k: &str| (k == "HOME").then(|| "/h".to_string());
        assert_eq!(
            unix_paths(&home),
            Some((
                "/h/.local/share/kapel/journal.jsonl".into(),
                "/h/.local/share/kapel/core.sock".into()
            ))
        );
        assert_eq!(unix_paths(&|_| None), None);
    }

    #[test]
    fn windows_paths_are_in_the_local_app_data() {
        let local = |k: &str| (k == "LOCALAPPDATA").then(|| "local".to_string());
        let dir = PathBuf::from("local").join("kapel");
        assert_eq!(
            windows_paths(&local),
            Some((dir.join("journal.jsonl"), dir.join("core.sock")))
        );
        let home = |k: &str| (k == "HOME").then(|| "/h".to_string());
        assert_eq!(windows_paths(&home), None);
    }

    #[test]
    fn default_paths_pick_the_rules_of_this_system() {
        let all = |k: &str| Some(format!("/{k}"));
        let expected = if cfg!(windows) {
            windows_paths(&all)
        } else {
            unix_paths(&all)
        };
        assert_eq!(default_paths(&all), expected);
    }

    /// A test folder that is removed when it goes out of scope, also after a failed assert.
    struct TmpDir(PathBuf);

    impl std::ops::Deref for TmpDir {
        type Target = std::path::Path;

        fn deref(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TmpDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn temp(name: &str) -> Result<TmpDir, std::io::Error> {
        let dir = std::env::temp_dir().join(format!("kapel-main-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(TmpDir(dir))
    }

    #[test]
    fn status_lists_the_units_of_a_running_core() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp("live")?;
        let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
        let mut core = Core::open(&journal)?;
        let unit = serde_json::json!({"seq": 1, "kind": "status", "project": "kapel", "who": {"role": "program"},
            "unit": "U-1", "data": {"status": "running"}});
        core.append(serde_json::from_value(unit)?)?;
        drop(core);
        let stop = Arc::new(AtomicBool::new(false));
        let (j, s, flag) = (journal.clone(), socket.clone(), stop.clone());
        let server = std::thread::spawn(move || serve_core(&j, &s, flag, None));
        while UnixStream::connect(&socket).is_err() && !server.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut out = Vec::new();
        let code = status(&socket, &mut out, STATUS_WAIT);
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let served = server.join().map_err(|_| "server thread panicked")?;
        served?;
        assert_eq!((code, String::from_utf8(out)?), (0, "U-1 running\n".to_string()));
        Ok(())
    }

    #[test]
    fn status_tells_a_busy_core_from_one_that_is_not_running() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp("busy")?;
        let socket = dir.join("s.sock");
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let unit = serde_json::json!({"seq": 1, "kind": "status", "project": "kapel", "who": {"role": "program"},
            "unit": "U-1", "data": {"status": "running"}});
        core.append(serde_json::from_value(unit)?)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (s, flag) = (socket.clone(), stop.clone());
        let (entered, in_tick) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            serve_ticking(core, &s, flag, Duration::MAX, move |_| {
                let _ = entered.send(());
                let _ = held.recv();
            })
        });
        // A guard against a hang, not a speed limit.
        let patience = Duration::from_secs(60);
        in_tick.recv_timeout(patience)?;
        let mut busy = Vec::new();
        let busy_code = status(&socket, &mut busy, Duration::from_millis(200));
        drop(release);
        let mut free = Vec::new();
        let free_code = status(&socket, &mut free, patience);
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        server.join().map_err(|_| "server thread panicked")??;
        let mut gone = Vec::new();
        let gone_code = status(&socket, &mut gone, patience);
        assert_eq!(
            (busy_code, String::from_utf8(busy)?),
            (4, "kapel core is busy\n".to_string())
        );
        assert_eq!((free_code, String::from_utf8(free)?), (0, "U-1 running\n".to_string()));
        assert_eq!(
            (gone_code, String::from_utf8(gone)?),
            (3, "kapel core is not running\n".to_string())
        );
        Ok(())
    }

    /// The next connection of a non-blocking `listener`; an error when none comes in time, so a stand-in cannot hang.
    fn accept(listener: &UnixListener) -> std::io::Result<UnixStream> {
        // A guard against a hang, not a speed limit.
        let patience = Duration::from_secs(30);
        let deadline = Instant::now() + patience;
        loop {
            match listener.accept() {
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                accepted => {
                    let (stream, _) = accepted?;
                    // On Windows the accepted socket inherits the listener's non-blocking mode.
                    stream.set_nonblocking(false)?;
                    stream.set_read_timeout(Some(patience))?;
                    return Ok(stream);
                }
            }
        }
    }

    #[test]
    fn status_tells_an_error_reply_from_a_close_without_an_answer() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp("reply")?;
        let refused = concat!(
            r#"{"type":"error","code":"unsupported_version","message":"this core speaks protocol version 2"}"#,
            "\n",
            r#"{"type":"error","code":"not_ready","message":"send hello first"}"#,
            "\n",
        );
        let hello = "{\"type\":\"hello\",\"version\":1,\"core\":\"0.1.0\"}\n";
        let cases = [
            (refused, 1, "kapel core error: this core speaks protocol version 2\n"),
            (hello, 4, "kapel core is busy\n"),
            ("", 4, "kapel core is busy\n"),
        ];
        for (n, (reply, code, text)) in cases.into_iter().enumerate() {
            let socket = dir.join(format!("{n}.sock"));
            let listener = UnixListener::bind(&socket)?;
            owner_only(&socket)?;
            listener.set_nonblocking(true)?;
            // `status` connects twice: the probe, then the request.
            let path = socket.clone();
            let server = std::thread::spawn(move || -> std::io::Result<()> {
                for connection in 0..2 {
                    let mut stream = accept(&listener)?;
                    // Admit as the real server does; the probe sends no request line, so nothing more is read from it.
                    let admitted = admit(&mut stream, &path);
                    if connection == 1 {
                        admitted?;
                        let mut lines = BufReader::new(stream.try_clone()?);
                        for _ in 0..2 {
                            if lines.read_line(&mut String::new())? == 0 {
                                break;
                            }
                        }
                    }
                    // The probe is already gone, so its write may fail.
                    drop(stream.write_all(reply.as_bytes()));
                    drop(stream.shutdown(std::net::Shutdown::Write));
                }
                Ok(())
            });
            let mut out = Vec::new();
            let got = status(&socket, &mut out, STATUS_WAIT);
            server.join().map_err(|_| "server thread panicked")??;
            assert_eq!((got, String::from_utf8(out)?), (code, text.to_string()));
        }
        Ok(())
    }

    #[test]
    fn a_served_core_answers_the_projects_page() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp("pages")?;
        let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
        let stop = Arc::new(AtomicBool::new(false));
        let (j, s, flag) = (journal.clone(), socket.clone(), stop.clone());
        let server = std::thread::spawn(move || serve_core(&j, &s, flag, None));
        while UnixStream::connect(&socket).is_err() && !server.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let query = r#"{"type":"page","query":{"query":"projects"}}"#;
        let answer = request(&socket, query, Duration::from_secs(5));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let served = server.join().map_err(|_| "server thread panicked")?;
        served?;
        let lines = answer?;
        let page = lines.get(1).ok_or("no answer")?;
        assert!(matches!(serde_json::from_str(page)?, Response::Page { .. }), "{page}");
        Ok(())
    }

    #[test]
    fn a_second_serve_is_refused_and_leaves_the_journal_intact() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp("twice")?;
        let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
        let stop = Arc::new(AtomicBool::new(false));
        let (j, s, flag) = (journal.clone(), socket.clone(), stop.clone());
        let server = std::thread::spawn(move || serve_core(&j, &s, flag, None));
        while UnixStream::connect(&socket).is_err() && !server.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let second = serve_core(&journal, &socket, Arc::new(AtomicBool::new(false)), None);
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let served = server.join().map_err(|_| "server thread panicked")?;
        served?;
        assert!(second.is_err_and(|e| e.contains("already running")));
        let core = Core::open(&journal)?;
        let seqs: Vec<u64> = core.events_after(0).iter().map(|r| r.event().seq).collect();
        assert_eq!(seqs, (1..=seqs.len() as u64).collect::<Vec<_>>());
        assert!(seqs.len() >= 3);
        Ok(())
    }

    #[test]
    fn device_list_writes_the_devices_of_the_local_config() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp("devices")?;
        std::fs::create_dir_all(dir.join("kapel"))?;
        let config = format!(
            "[[ssh_device]]\nid = 'dev-a'\nuser = 'user'\naddress = 'host'\nkey = '{}'\n\
             root = '/work'\nprojects = ['proj-a']\nenv_version = '0.1'\n",
            dir.join("test-key").display()
        );
        std::fs::write(dir.join("kapel/config.toml"), config)?;
        let env = |k: &str| (k == "XDG_CONFIG_HOME").then(|| dir.display().to_string());
        let mut out = Vec::new();
        let code = device_list(&env, &mut out);
        assert_eq!((code, String::from_utf8(out)?), (0, "dev-a own proj-a\n".to_string()));
        Ok(())
    }

    #[test]
    fn device_connect_loads_a_folder_without_its_plan_file_from_the_journal() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = temp("noplan")?;
        std::fs::create_dir_all(dir.join(".kapel"))?;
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
        std::fs::write(dir.join(".kapel/project.toml"), project)?;
        std::fs::write(dir.join("requirements.md"), "### R-001 First\n- What: a thing\n")?;
        let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
        // No config lists this device, so nothing is reached over the network.
        let id = "no-such-device-for-this-test";
        let without = device_connect(&journal, &socket, id, &dir.0);
        assert!(without.as_ref().is_err_and(|e| e.contains("plan.toml")), "{without:?}");
        let mut core = Core::open(&journal)?;
        let seq = core.events_after(0).last().map_or(1, |r| r.event().seq + 1);
        let header = serde_json::json!({"seq": seq, "kind": "plan_header", "project": "demo",
            "who": {"role": "program"}, "data": {"wave": 1}});
        core.append(serde_json::from_value(header)?)?;
        drop(core);
        // The unknown device is only looked up once the project is loaded.
        assert_eq!(
            device_connect(&journal, &socket, id, &dir.0),
            Err(format!("no ssh device {id}"))
        );
        Ok(())
    }

    #[test]
    fn status_without_a_core_exits_with_code_3() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp("none")?;
        let mut out = Vec::new();
        let code = status(&dir.join("none.sock"), &mut out, STATUS_WAIT);
        assert_eq!(
            (code, String::from_utf8(out)?),
            (3, "kapel core is not running\n".to_string())
        );
        Ok(())
    }
}
