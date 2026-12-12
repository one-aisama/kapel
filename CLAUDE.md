# Kapel - rules for agents

Kapel is built by its own rules. Until it exists, `tools/bm` plays its roles. Everything in this repository is in English.

## Work

- Work comes in units from `plan/plan.toml`: one unit is one whole section of a part, built, checked and merged once; its size limit is `unit_size_limit` in the plan settings; files are split by meaning, each one a reader can hold. A unit lives in branch `unit/U-NNN` and worktree `.bm/wt/U-NNN`.
- Only what passed the gate is done: `python3 <main checkout>/tools/bm gate U-NNN`, run in the unit worktree. The tools always run from the main checkout, never from a copy in a worktree. The exit code decides. Do not write "done" without a green gate.
- Statuses are set by the program; only the center changes the plan.
- Every `.rs` file starts with `//! <purpose in one line>`. The code map `docs/code-map.md` is built from these lines (`python3 tools/bm codemap`). Read code narrowly: the map, the needed file, the needed place.
- No explanatory comments in code: names and tests say what code does. A comment only where code cannot say why, in one line. No history, decisions, live-check notes or quotes in code files. The one-line `//! purpose` header of every file stays: the code map is built from it and the gate requires it.
- Tests never wait on wall-clock time: they wait on the event or state, or use an injected clock.
- Code rules that a machine can check live in `[workspace.lints]` and `clippy.toml`, not in this text. Disable a rule only with `#[allow(..., reason = "...")]` and a real reason.
- Heavy runs (build, tests) go through the run limiter configured in `~/.config/kapel/config.toml` (key `limiter`); the gate does this itself.
- Time in the journal is set by the program, never by hand.

## Repository hygiene

- No secrets in code, journal or test data.
- English only, for code, comments, docs, commit messages and test data. No Cyrillic outside `locales/`.
- No machine addresses, host names or user names. Devices connect through local config (`~/.config/kapel/`), never through values in the repository. Examples use placeholders such as `user@host`.
- Words listed in `forbidden_words` in the local config must not appear anywhere in the repository.
