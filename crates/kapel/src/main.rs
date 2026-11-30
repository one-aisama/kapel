//! Entry point of the `kapel` program: parses the command line and resolves the default paths.

use std::path::PathBuf;

const USAGE: &str = "usage: kapel [--version] | serve [--journal <path>] [--socket <path>] | status [--socket <path>]";

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Command {
    Version,
    Serve {
        journal: Option<PathBuf>,
        socket: Option<PathBuf>,
    },
    Status {
        socket: Option<PathBuf>,
    },
}

/// Parses the arguments after the program name; the error is the usage text.
fn parse(args: &[String]) -> Result<Command, &'static str> {
    let mut rest = args.iter().skip(1).map(String::as_str);
    let name = rest.next();
    let (mut journal, mut socket) = (None, None);
    while let Some(flag) = rest.next().filter(|_| matches!(name, Some("serve" | "status"))) {
        let value = rest.next().map(PathBuf::from).ok_or(USAGE)?;
        match flag {
            "--journal" if name == Some("serve") => journal = Some(value),
            "--socket" => socket = Some(value),
            _ => return Err(USAGE),
        }
    }
    match name {
        None | Some("--version") if rest.next().is_none() => Ok(Command::Version),
        Some("serve") => Ok(Command::Serve { journal, socket }),
        Some("status") => Ok(Command::Status { socket }),
        _ => Err(USAGE),
    }
}

/// Journal and socket paths from the user data and runtime directories; `None` without a home directory.
fn default_paths(env: &dyn Fn(&str) -> Option<String>) -> Option<(PathBuf, PathBuf)> {
    let data = env("XDG_DATA_HOME").map_or_else(
        || env("HOME").map(|h| PathBuf::from(h).join(".local/share")),
        |d| Some(d.into()),
    )?;
    let runtime = env("XDG_RUNTIME_DIR").map_or_else(|| data.clone(), PathBuf::from);
    Some((data.join("kapel/journal.jsonl"), runtime.join("kapel/core.sock")))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let command = parse(&args).unwrap_or_else(|usage| {
        eprintln!("{usage}");
        std::process::exit(2);
    });
    let paths = default_paths(&|k| std::env::var(k).ok());
    match command {
        Command::Version => println!("kapel {}", env!("CARGO_PKG_VERSION")),
        Command::Serve { journal, socket } => {
            println!(
                "serve: {:?} {:?} (the core runs in a later unit)",
                journal.or(paths.clone().map(|p| p.0)),
                socket.or(paths.map(|p| p.1))
            );
        }
        Command::Status { socket } => {
            println!(
                "status: {:?} (the core runs in a later unit)",
                socket.or(paths.map(|p| p.1))
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_every_command_and_rejects_the_rest() {
        assert_eq!(parse(&args(&["kapel"])), Ok(Command::Version));
        assert_eq!(parse(&args(&["kapel", "--version"])), Ok(Command::Version));
        assert_eq!(
            parse(&args(&["kapel", "serve"])),
            Ok(Command::Serve {
                journal: None,
                socket: None
            })
        );
        let flags = parse(&args(&["kapel", "serve", "--journal", "j", "--socket", "s"]));
        assert_eq!(
            flags,
            Ok(Command::Serve {
                journal: Some("j".into()),
                socket: Some("s".into())
            })
        );
        let status = parse(&args(&["kapel", "status", "--socket", "s"]));
        assert_eq!(
            status,
            Ok(Command::Status {
                socket: Some("s".into())
            })
        );
        for bad in [
            &["kapel", "nope"][..],
            &["kapel", "status", "--journal", "j"],
            &["kapel", "serve", "--socket"],
        ] {
            assert_eq!(parse(&args(bad)), Err(USAGE));
        }
    }

    #[test]
    fn default_paths_follow_the_xdg_variables_then_home() {
        let xdg = |k: &str| {
            (k == "XDG_DATA_HOME")
                .then(|| "/d".to_string())
                .or((k == "XDG_RUNTIME_DIR").then(|| "/r".to_string()))
        };
        assert_eq!(
            default_paths(&xdg),
            Some(("/d/kapel/journal.jsonl".into(), "/r/kapel/core.sock".into()))
        );
        let home = |k: &str| (k == "HOME").then(|| "/h".to_string());
        assert_eq!(
            default_paths(&home),
            Some((
                "/h/.local/share/kapel/journal.jsonl".into(),
                "/h/.local/share/kapel/core.sock".into()
            ))
        );
        assert_eq!(default_paths(&|_| None), None);
    }
}
