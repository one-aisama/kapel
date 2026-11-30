# Build Manager structure - two schemes

Two schemes: the system in its surroundings, and its large parts.

**Status:** a technical decision of the build center (2026-11-30).

**Basis:**
- the design frames 1-14;
- the decisions in `docs/requirements-decisions.md`;
- the stack is Rust;
- the stream experiments of 2026-11-29 and 2026-11-30 (see `docs/claude-code-stream.md`).

## Scheme 1. The system in its surroundings

| Who or what | How it is connected to Build Manager |
|---|---|
| **You (the owner)** | Through a TUI in a terminal on any of your devices. The TUI connects to the Build Manager core. |
| **Build Manager core** | One long-lived program on the main machine. It holds the event journal, the plan, the queues and the pool. |
| **Pool devices** (other devices in the pool: Linux, Windows, cloud servers) | The core reaches them over SSH. There is no Build Manager program on a device: only Claude Code with a login, a copy of the project repository, and the environment package. |
| **Claude Code on a device** | A `claude` process in a two-way JSON stream. The core answers permission requests and hooks, interrupts a turn, and resumes a session by its id. Verified on a Linux device and a Windows device. |
| **Claude Code login** | The device's own login (a subscription). Build Manager does not pass keys. |
| **Project repository** | The main one belongs to the core: the main branch and the merge queue. Devices hold copies; unit branches travel between them through git. |
| **Release channels** | A fast one (the owner's own install, test stands) and a stable one (users). The release is made by a command of the project, recorded in the project card; Build Manager calls it. |
| **Other environments** (Codex, Grok Build) | Later, through a wrapper for that environment. The core does not depend on the environment. |

## Scheme 2. Large parts

One Rust program, `bm`, with the commands:
- `bm serve` - the core;
- `bm tui` - the terminal window;
- service commands.

Parts of the core:

| Part | Responsibility |
|---|---|
| **Event journal** | The only source of state. Append-only; the program sets the time; a restart restores the work from the journal. |
| **Model** | Objects and their closed lists of states: project, requirement, item, unit, attempt, run, device, version, the owner's word. |
| **Plan and tasks** | The plan (changed only by the center), the task list, the check before handing out, handing out by capacity, taking a unit back. |
| **Sessions** | The link to an environment. For Claude Code: the process stream - start locally or over SSH, answers to permissions and hooks, interrupt, resume, Build Manager tools inside the session. Wrappers for other environments come later. |
| **Devices** | Device cards, checks on the device itself, load (memory, processor, sessions), leaving the pool, the SSH transport. |
| **Runs** | One list of runs, order and share per project, repeating the same input, parts, three outcomes, a clean separate environment. |
| **Merge and versions** | A depth-first merge queue, a full run on a snapshot, finding the guilty change, rollback, version numbers, channels, rollback for users. |
| **Environment** | The versioned environment package: install into a project and onto devices, version check, restoring the previous version, a wrapper for Claude Code. |
| **Owner's word and "Waiting for you"** | Questions to the owner, answers, recording the owner's word. |
| **Measurements and signals** | Counters, thresholds, recorded actions, a summary. |
| **Client link** | A local channel for the TUI: a Unix socket, on Windows a named pipe. |
| **TUI** | Pages as described in the TUI structure; waits for the owner's review. |

## How the parts map to code

A Cargo workspace, folder `crates/`, one crate per part:
- `bm-model`;
- `bm-journal`;
- `bm-plan`;
- `bm-claude` - the Claude Code stream;
- `bm-device`;
- `bm-runs`;
- `bm-merge`;
- `bm-env`;
- `bm-core` - assembling the core and the client link;
- `bm-tui`;
- `bm` - the program.

A crate appears only when the plan reaches it.

## Still to check by experiment (before the matching units)

- **Build Manager tools inside a session, through the stream.** The official Python SDK has a request kind `mcp_message` for this. Not verified by experiment.
- **An SSH drop in the middle of a turn, and resuming after it.** Not verified.
