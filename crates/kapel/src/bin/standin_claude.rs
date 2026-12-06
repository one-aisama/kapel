//! Stand-in claude program: plays the script stored next to this executable.

fn main() {
    let script_path = std::env::current_exe().map(|p| p.with_extension("script"));
    let script = match script_path {
        Ok(p) => std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) => Err(e.to_string()),
    };
    let result = script.and_then(|s| {
        let call = kapel::standin::Call {
            exe: std::env::current_exe().map_err(|e| e.to_string())?,
            args: std::env::args().skip(1).collect(),
            cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        };
        let mut input = std::io::stdin().lock();
        kapel::standin::run(&s, &call, &mut input, &mut std::io::stdout(), &mut std::io::stderr())
    });
    match result {
        Ok(code) => std::process::exit(code),
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    }
}
