# Kapel

*Build manager for AI coding agents.*

Kapel is an organizer of work systems for AI coding agent environments. A work system is the plan, rules, tools and hooks that make agents follow the same process: rules are kept, tests and runs go the right way, context is not overloaded with rules. Kapel stores such systems, applies them to a project, and connects several agent sessions, possibly on different devices, to one project so they work by one plan.

It is not an agent and not an environment: it has no harness of its own. Claude Code is supported first; other harnesses (Codex, Grok Build and others) are planned through wrappers. The core talks to Claude Code through its two-way JSON stream (see `docs/claude-code-stream.md`). The structure is in `docs/structure.md`; the requirements are in `docs/requirements.md`.

## Status

In active development, not ready for use yet. The program `kapel` (a core and its terminal interface) builds and its tests pass on every merge, but the full path on a real project - from a new project through units, gates, review and merges to working commands - is still being checked end to end. Kapel is itself being built by the process it describes (see below).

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
cp config/devices.example.toml ~/.config/kapel/devices.toml
```

`config.toml` sets the run limiter and the list of forbidden words; `devices.toml` describes the devices that sessions run on.

## Author

Created by one.dyor.

## License

MIT, see [LICENSE](LICENSE).
