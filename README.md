# Kapel

*Build manager for AI coding agents.*

Kapel is an organizer of work systems for AI coding agent environments. A work system is the plan, rules, tools and hooks that make agents follow the same process: rules are kept, tests and runs go the right way, context is not overloaded with rules. Kapel stores such systems, applies them to a project, and connects several agent sessions, possibly on different devices, to one project so they work by one plan.

It is not an agent and not an environment: it has no harness of its own. Claude Code is supported first; other harnesses (Codex, Grok Build and others) are planned through wrappers. The core talks to Claude Code through its two-way JSON stream (see `docs/claude-code-stream.md`). The structure is in `docs/structure.md`; the requirements are in `docs/requirements.md`.

## Status

In active development, not ready for use yet. The program `kapel` (a core and its terminal interface) builds and its tests pass on every merge, but the full path on a real project - from a new project through units, gates, review and merges to working commands - is still being checked end to end. Kapel is itself being built by the process it describes (see below).

## Use

Install the `kapel` program from a checkout. The `kapel` package of the workspace builds one binary, also called `kapel`, and needs a Rust toolchain of version 1.95 or newer (edition 2024). The package also holds a stand-in binary used only by tests, so name the binary, or a plain install would put the stand-in into the cargo bin directory too:

```
cargo install --path crates/kapel --bin kapel
```

Commands (`kapel` with no command or `--version` prints the version):

- `kapel serve` runs the core in the foreground; `kapel start` starts it detached; `kapel status` and `kapel stop` ask a running core and stop it. `serve` and `start` take `--project <dir>` (repeatable); `serve` also takes `--device <id>` with exactly one project.
- `kapel register --project <dir> --kind new|existing` registers a project as a new or an existing one; `kapel step <step> --project <dir>` records a template step; `kapel baseline --project <dir> --what <text> --why <text>` records the baseline version.
- `kapel device list` and `kapel device connect <id> --project <folder>` work with devices.
- `kapel tui` opens the terminal window; `--lang ru|en` picks the language (Russian unless a language is saved in the settings), `--sample` shows sample data, and `--shot <id> [WxH]` prints one screen as text.

`serve`, `start`, `register`, `step` and `baseline` take `--journal <path>` and `--socket <path>`; `status` and `stop` take only `--socket`; `device connect` takes only `--journal`; `tui` and `device list` take neither, so the window always uses the default journal and socket. By default the journal is `kapel/journal.jsonl` under `$XDG_DATA_HOME` (else `~/.local/share`) and the socket is `kapel/core.sock` under `$XDG_RUNTIME_DIR` (else the same data directory); on Windows both are in `%LOCALAPPDATA%\kapel`.

`kapel tui` does not start the core by itself. With no core running it shows "No core is running" and starts one, detached, when you press Ctrl+R; you can also run `kapel start` first. The first page of the window is the home screen, a menu with Projects, Sessions, Processes, Connect, Systems, Settings and Exit. In Projects, the row after the listed projects opens the form for a new project (name, device, folder, system) and `o` opens the form that adds a project whose folder already exists; `kapel register` does the same registration from the command line.

Settings live in `config.toml` under `$XDG_CONFIG_HOME/kapel` (else `~/.config/kapel`); see Local configuration below. Ssh devices are `[[ssh_device]]` tables in that same file, and `kapel device list` and `kapel device connect` read them from there. Each table requires `id`, `user`, `address`, `key`, `root`, `projects` and `env_version`. `kind` is optional and defaults to `own`; `port`, `ssh`, `limiter`, `limiter_busy_code` and `claude_version` are optional too. Any other key is refused.

## Layout

- `crates/` - the Rust workspace: `kapel` (the program: core and command line), `kapel-tui` (terminal interface), and library crates for the plan, journal, gates, merges, runs, sessions, devices, projects, requirements, metrics and the Claude Code stream (each crate's `Cargo.toml` says what it holds).
- `plan/plan.toml` - the build plan: items and units.
- `docs/` - structure, requirements and decisions, notes on the Claude Code stream, the generated code map.
- `templates/` - the default work system and the code rules.
- `tools/` - bootstrap tools (`bm`, `bmboot`, `req_check.py`) that play Kapel's roles until it builds itself.
- `config/` - example local configuration.
- `locales/` - translations.

## How it is built

Kapel is built by its own rules. Until it exists, the scripts in `tools/` play its roles:

- the work is split into units from `plan/plan.toml`: one finished thing of about 100-150 lines, code and tests together; each unit lives in branch `unit/U-NNN` and worktree `.bm/wt/U-NNN`;
- a unit is done only after the gate is green (`python3 tools/bm gate U-NNN`: format, lints, tests, size limit, checks);
- a reviewer who did not write the code checks the unit;
- a green, approved unit is merged by `python3 tools/bm merge U-NNN`, which runs the full gate again.

Statuses are set by the program in an append-only journal, not written by hand. See `CLAUDE.md` for the rules agents follow.

## Build and test

```
cargo build --workspace
cargo test --workspace
python3 tools/bm status        # unit statuses
python3 tools/bm codemap       # rebuild docs/code-map.md
```

## Local configuration

Copy the examples and edit them; the real files stay out of the repository:

```
mkdir -p ~/.config/kapel
cp config/config.example.toml ~/.config/kapel/config.toml
```

`config.toml` sets the run limiter and the list of forbidden words, and holds the `[[ssh_device]]` tables described in Use.

## Author

Created by one.dyor.

## License

MIT, see [LICENSE](LICENSE).
