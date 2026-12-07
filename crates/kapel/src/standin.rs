//! Cross-platform interpreter that plays a stand-in claude from a script of answers.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn num<T: std::str::FromStr>(text: &str, n: usize) -> Result<T, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("line {n}: bad number '{text}'"))
}

fn line_of(input: &mut dyn BufRead, last: &mut String) -> Option<String> {
    let mut buf = String::new();
    match input.read_line(&mut buf) {
        Ok(0) | Err(_) => None,
        Ok(_) => {
            last.clone_from(&buf);
            Some(buf)
        }
    }
}

/// The real call of the program: its path, arguments and working folder.
pub struct Call {
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

impl Call {
    fn beside(&self, ext: &str) -> PathBuf {
        let mut name = self.exe.clone().into_os_string();
        name.push(ext);
        PathBuf::from(name)
    }

    fn append(&self, ext: &str, text: &str) -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.beside(ext))?;
        f.write_all(text.as_bytes())
    }

    fn note_args(&self) -> std::io::Result<()> {
        let mut text = format!("{}\n", self.cwd.display());
        for a in &self.args {
            text.push_str(a);
            text.push('\n');
        }
        let part = self.beside(".part");
        std::fs::write(&part, text)?;
        std::fs::rename(part, self.beside(".seen"))
    }
}

/// Runs the script for the given call on the given streams and returns the exit code.
pub fn run(
    script: &str,
    call: &Call,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, String> {
    let mut rules: Option<Vec<Rule>> = None;
    let mut last = String::new();
    for (i, raw) in script.lines().enumerate() {
        let n = i + 1;
        let mut line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("case-arg\t").filter(|_| rules.is_none()) {
            let Some((pat, action)) = rest
                .split_once('\t')
                .filter(|(_, a)| is_action(a) || a.starts_with("save-input\t"))
            else {
                return Err(format!("line {n}: bad or missing case-arg action '{line}'"));
            };
            if !call.args.last().is_some_and(|a| a.contains(pat)) {
                continue;
            }
            line = action;
        }
        let mut f = line.splitn(3, '\t');
        let op = f.next().unwrap_or("");
        let a = f.next();
        let exitpat = f.next();
        let io_err = |e: std::io::Error| format!("line {n}: {e}");
        if let Some(rs) = rules.as_mut() {
            if !matches!(op, "on" | "then") {
                return Err(format!("line {n}: only 'on' and 'then' after serve '{line}'"));
            }
            add_rule(rs, line, n)?;
            continue;
        }
        match (op, a) {
            ("read", _) => {
                if line_of(input, &mut last).is_none() {
                    return Ok(0);
                }
            }
            ("until", Some(pat)) => loop {
                let Some(got) = line_of(input, &mut last) else {
                    return Ok(0);
                };
                if exitpat.is_some_and(|x| got.contains(x)) {
                    return Ok(0);
                }
                if got.contains(pat) {
                    break;
                }
            },
            ("drain", _) => while line_of(input, &mut last).is_some() {},
            ("note-pid", _) => call
                .append(".pids", &format!("{}\n", std::process::id()))
                .map_err(io_err)?,
            ("note-args", _) => call.note_args().map_err(io_err)?,
            ("note-env", Some(name)) => {
                let value = std::env::var(name).unwrap_or_default();
                call.append(".env", &format!("{name}={value}\n")).map_err(io_err)?;
            }
            ("read-note", Some(pat)) => loop {
                let Some(got) = line_of(input, &mut last) else {
                    return Ok(0);
                };
                if got.contains(pat) {
                    std::fs::write(exitpat.unwrap_or(""), got).map_err(io_err)?;
                    break;
                }
            },
            ("save-input", Some(file)) => {
                std::fs::File::create(file)
                    .and_then(|mut f| std::io::copy(input, &mut f))
                    .map_err(io_err)?;
            }
            ("serve", _) => rules = Some(Vec::new()),
            ("on" | "then", _) => return Err(format!("line {n}: '{op}' outside serve '{line}'")),
            _ => {
                if let Some(code) = act(line, n, call, &last, out, err)? {
                    return Ok(code);
                }
            }
        }
    }
    while let Some(got) = rules.as_ref().and_then(|_| line_of(input, &mut last)) {
        let found = rules.iter().flatten().find(|r| got.contains(&r.0));
        for (n, action) in found.map_or(&[][..], |r| &r.1) {
            if let Some(code) = act(action, *n, call, &got, out, err)? {
                return Ok(code);
            }
        }
    }
    Ok(0)
}

/// A rule of `serve`: the pattern and its actions with their script line numbers.
type Rule = (String, Vec<(usize, String)>);

/// Runs one action line `op<TAB>args`; returns the exit code if the action ends the run.
fn act(
    line: &str,
    n: usize,
    call: &Call,
    input: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<Option<i32>, String> {
    let (op, arg) = line.split_once('\t').map_or((line, None), |(o, a)| (o, Some(a)));
    let io_err = |e: std::io::Error| format!("line {n}: {e}");
    match (op, arg) {
        ("print" | "eprint", _) => {
            let w: &mut dyn Write = if op == "print" { out } else { err };
            writeln!(w, "{}", arg.unwrap_or(""))
                .and_then(|()| w.flush())
                .map_err(io_err)?;
        }
        ("sleep", Some(ms)) => std::thread::sleep(Duration::from_millis(num(ms, n)?)),
        ("wait-file", Some(path)) => {
            while !Path::new(path).exists() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        ("note-line", Some(text)) => call.append(".lines", &format!("{text}\n")).map_err(io_err)?,
        ("save-line", Some(file)) => std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .and_then(|mut f| writeln!(f, "{}", input.trim_end_matches(['\r', '\n'])))
            .map_err(io_err)?,
        ("exit", Some(code)) => return Ok(Some(num(code, n)?)),
        ("skip", _) => {}
        _ => return Err(format!("line {n}: unknown op or missing field '{line}'")),
    }
    Ok(None)
}

/// Tells whether the line starts with an op that `act` knows.
fn is_action(line: &str) -> bool {
    [
        "print",
        "eprint",
        "sleep",
        "wait-file",
        "exit",
        "note-line",
        "save-line",
        "skip",
    ]
    .contains(&line.split('\t').next().unwrap_or(""))
}

/// Adds the `on` or `then` line to the rules of `serve`.
fn add_rule(rules: &mut Vec<Rule>, line: &str, n: usize) -> Result<(), String> {
    let mut f = line.splitn(3, '\t');
    let (op, pat, action) = (f.next(), f.next(), f.next());
    let (new, action) = match (op, pat, action) {
        (Some("on"), Some(pat), Some(action)) => (Some(pat), action),
        (Some("then"), Some(_), _) if !rules.is_empty() => (None, &line[5..]),
        _ => return Err(format!("line {n}: bad rule or 'then' without 'on' '{line}'")),
    };
    if !is_action(action) {
        return Err(format!("line {n}: unknown rule action '{line}'"));
    }
    match new {
        Some(pat) => rules.push((pat.to_string(), vec![(n, action.to_string())])),
        None => rules.last_mut().map_or((), |r| r.1.push((n, action.to_string()))),
    }
    Ok(())
}

/// Copies the program through a child process: a write handle held here could be
/// copied into another thread's fork and make starting the copy fail as "Text file busy".
#[cfg(unix)]
fn copy_program(source: &Path, target: &Path) -> std::io::Result<()> {
    let status = std::process::Command::new("cp").arg(source).arg(target).status()?;
    if !status.success() {
        return Err(std::io::Error::other(format!("copying {}: {status}", target.display())));
    }
    Ok(())
}

#[cfg(not(unix))]
fn copy_program(source: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::copy(source, target).map(drop)
}

/// Makes the stand-in program available as `folder/name` with `script` beside it; returns its path.
pub fn install(folder: &Path, name: &str, script: &str) -> std::io::Result<PathBuf> {
    let exe = format!("standin_claude{}", std::env::consts::EXE_SUFFIX);
    let source = std::env::current_exe()?
        .parent()
        .and_then(Path::parent)
        .map(|d| d.join(&exe))
        .ok_or_else(|| std::io::Error::other("no folder above the test program"))?;
    if !source.exists() {
        // `cargo test --lib` alone does not build the stand-in binary; say so instead of a bare "not found".
        let note = format!("{} is not built: test with --lib --bins", source.display());
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, note));
    }
    let target = folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let _ = std::fs::remove_file(&target);
    if std::fs::hard_link(&source, &target).is_err() {
        copy_program(&source, &target)?;
    }
    std::fs::write(target.with_extension("script"), script)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(script: &str, input: &str) -> (Result<i32, String>, String, String, String) {
        let mut inp = std::io::Cursor::new(input.as_bytes().to_vec());
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let call = Call {
            exe: PathBuf::from("none"),
            args: Vec::new(),
            cwd: PathBuf::new(),
        };
        let r = run(script, &call, &mut inp, &mut o, &mut e);
        let mut rest = String::new();
        let _ = std::io::Read::read_to_string(&mut inp, &mut rest);
        (
            r,
            String::from_utf8_lossy(&o).into(),
            String::from_utf8_lossy(&e).into(),
            rest,
        )
    }

    #[test]
    fn print_and_eprint() {
        let (r, o, e, _) = go("print\thi\n\neprint\toops\n", "");
        assert_eq!((r, o.as_str(), e.as_str()), (Ok(0), "hi\n", "oops\n"));
    }

    #[test]
    fn until_leaves_next_lines() {
        let (r, o, _, rest) = go("until\tb\nprint\tdone\n", "a\nb\nc\n");
        assert_eq!((r, o.as_str(), rest.as_str()), (Ok(0), "done\n", "c\n"));
    }

    #[test]
    fn exitpat_ends_before_print() {
        let (r, o, _, rest) = go("until\tgo\tbye\nprint\tno\n", "x\nbye\ngo\n");
        assert_eq!((r, o.as_str(), rest.as_str()), (Ok(0), "", "go\n"));
    }

    #[test]
    fn read_at_end_and_exit_code() {
        let (r, o, ..) = go("read\nprint\tno\n", "");
        assert_eq!((r, o.as_str()), (Ok(0), ""));
        assert_eq!(go("read\nexit\t7\nprint\tno\n", "x\n").0, Ok(7));
    }

    #[test]
    fn unknown_op_is_error() {
        let (r, ..) = go("print\ta\nfly\n", "");
        assert!(r.is_err_and(|m| m.contains("line 2")));
        assert!(go("exit\tx\n", "").0.is_err());
    }

    #[test]
    fn wait_file_sees_other_thread() {
        let path = std::env::temp_dir().join(format!("kapel-standin-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let p = path.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            let _ = std::fs::write(p, "x");
        });
        let (r, o, ..) = go(&format!("wait-file\t{}\nprint\tok\n", path.display()), "");
        let _ = t.join();
        let _ = std::fs::remove_file(&path);
        assert_eq!((r, o.as_str()), (Ok(0), "ok\n"));
    }

    #[test]
    fn serve_answers_rules_and_ignores_the_rest() {
        let script = "print\thi\nserve\non\tping\tprint\tpong\non\tbye\teprint\tciao\n";
        let (r, o, e, _) = go(script, "ping\nzzz\nbye\nping x\n");
        assert_eq!((r, o.as_str(), e.as_str()), (Ok(0), "hi\npong\npong\n", "ciao\n"));
    }

    #[test]
    fn serve_first_match_wins_and_then_runs_in_order() {
        let script = "serve\non\tab\tskip\non\ta\tprint\tbroad\nthen\tprint\tmore\non\tb\tprint\tb\n";
        let (r, o, ..) = go(script, "ab\na\nb\n");
        assert_eq!((r, o.as_str()), (Ok(0), "broad\nmore\nb\n"));
    }

    #[test]
    fn serve_wait_file_blocks_until_other_thread() {
        let path = std::env::temp_dir().join(format!("kapel-serve-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let p = path.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            let _ = std::fs::write(p, "x");
        });
        let script = format!("serve\non\tgo\twait-file\t{}\nthen\tprint\tok\n", path.display());
        let (r, o, ..) = go(&script, "go\n");
        assert!(path.exists());
        let _ = t.join();
        let _ = std::fs::remove_file(&path);
        assert_eq!((r, o.as_str()), (Ok(0), "ok\n"));
    }

    #[test]
    fn save_line_appends_the_matched_line_in_a_rule_and_the_last_one_as_op() {
        let path = std::env::temp_dir().join(format!("kapel-save-line-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let script = format!("serve\non\tb\tsave-line\t{}\n", path.display());
        assert_eq!(go(&script, "a\nb1\nc\nb2\n").0, Ok(0));
        let plain = format!("read\nsave-line\t{}\n", path.display());
        assert_eq!(go(&plain, "last\n").0, Ok(0));
        let saved = std::fs::read_to_string(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(saved.ok().as_deref(), Some("b1\nb2\nlast\n"));
    }

    #[test]
    fn serve_exit_ends_run_with_code() {
        let (r, o, _, rest) = go("serve\non\tq\texit\t4\non\tx\tprint\tx\n", "x\nq\nx\n");
        assert_eq!((r, o.as_str(), rest.as_str()), (Ok(4), "x\n", "x\n"));
    }

    #[test]
    fn serve_errors_name_the_line() {
        for (script, line) in [
            ("serve\nprint\ta\n", "line 2"),
            ("on\tx\tprint\ta\n", "line 1"),
            ("then\tprint\ta\n", "line 1"),
            ("serve\nthen\tprint\ta\n", "line 2"),
            ("serve\non\tx\tfly\n", "line 2"),
            ("serve\non\tx\n", "line 2"),
        ] {
            assert!(go(script, "").0.is_err_and(|m| m.contains(line)), "{script}");
        }
    }

    fn go_args(script: &str, input: &str) -> (Result<i32, String>, String) {
        let call = Call {
            exe: PathBuf::from("none"),
            args: vec!["host".into(), "uname -s".into()],
            cwd: PathBuf::new(),
        };
        let mut inp = std::io::Cursor::new(input.as_bytes().to_vec());
        let mut o = Vec::new();
        let r = run(script, &call, &mut inp, &mut o, &mut Vec::new());
        (r, String::from_utf8_lossy(&o).into())
    }

    #[test]
    fn case_arg_acts_only_on_a_matching_last_argument() {
        let script = "case-arg\thost\tprint\tno\ncase-arg\thost\texit\t5\ncase-arg\tuname\tprint\tyes\ncase-arg\tuname\texit\t3\nprint\tafter\n";
        assert_eq!(go_args(script, ""), (Ok(3), "yes\n".to_string()));
    }

    #[test]
    fn save_input_copies_the_rest_and_continues() {
        let dir = fresh_dir("saveinput");
        let (plain, cased) = (dir.join("plain"), dir.join("cased"));
        let script = format!("read\nsave-input\t{}\nprint\tok\n", plain.display());
        assert_eq!(go_args(&script, "a\nb\nc"), (Ok(0), "ok\n".to_string()));
        let script = format!("case-arg\tuname\tsave-input\t{}\n", cased.display());
        assert_eq!(go_args(&script, "x\ny\n").0, Ok(0));
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        assert_eq!((read(&plain).as_str(), read(&cased).as_str()), ("b\nc", "x\ny\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn case_arg_without_an_action_is_an_error() {
        for script in ["case-arg\tuname\n", "case-arg\tabsent\n", "case-arg\tabsent\tfly\n"] {
            assert!(go_args(script, "").0.is_err_and(|m| m.contains("line 1")), "{script}");
        }
    }

    fn note_call(dir: &Path, script: &str, input: &str) -> Call {
        let call = Call {
            exe: dir.join("fake"),
            args: vec!["-p".into(), "a b".into()],
            cwd: dir.to_path_buf(),
        };
        let mut inp = std::io::Cursor::new(input.as_bytes().to_vec());
        let r = run(script, &call, &mut inp, &mut Vec::new(), &mut Vec::new());
        assert_eq!(r, Ok(0));
        call
    }

    #[test]
    fn note_ops_write_beside_exe() {
        let dir = fresh_dir("notes");
        let script = "note-pid\nnote-pid\nnote-args\nnote-line\thi there\nnote-env\tCARGO_PKG_NAME\nnote-env\tKAPEL_STANDIN_UNSET\n";
        let c = note_call(&dir, script, "");
        let read = |e: &str| std::fs::read_to_string(c.beside(e)).unwrap_or_default();
        assert_eq!(read(".pids"), format!("{0}\n{0}\n", std::process::id()));
        assert_eq!(read(".seen"), format!("{}\n-p\na b\n", dir.display()));
        assert!(!c.beside(".part").exists());
        assert_eq!(read(".lines"), "hi there\n");
        assert_eq!(read(".env"), "CARGO_PKG_NAME=kapel\nKAPEL_STANDIN_UNSET=\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_note_saves_matching_line() {
        let dir = fresh_dir("readnote");
        let file = dir.join("got.txt");
        let script = format!("read-note\tneedle\t{}\n", file.display());
        note_call(&dir, &script, "a\nxx needle yy\nb\n");
        assert_eq!(std::fs::read_to_string(&file).unwrap_or_default(), "xx needle yy\n");
        std::fs::remove_file(&file).unwrap_or_default();
        note_call(&dir, &script, "a\n");
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn fresh_dir(tag: &str) -> PathBuf {
        let base = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let dir = base.join(format!("kapel-standin-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn installed_program_prints_and_exits() {
        let dir = fresh_dir("exit");
        let exe = install(&dir, "fakeclaude", "print\thello\nexit\t3\n").unwrap();
        let out = std::process::Command::new(&exe).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
        assert_eq!(out.status.code(), Some(3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installed_program_reads_stdin() {
        use std::process::Stdio;
        let dir = fresh_dir("until");
        let exe = install(&dir, "fakeclaude", "until\tgo\nprint\tgot\n").unwrap();
        let mut child = std::process::Command::new(&exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"a\ngo\n").unwrap();
        drop(stdin);
        let out = child.wait_with_output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "got");
        assert_eq!(out.status.code(), Some(0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
