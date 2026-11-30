# Code map — built by `tools/bm codemap` from module headers; do not edit by hand

| File | Purpose |
|---|---|
| `crates/bm-claude/src/capabilities.rs` | Capability check: which required capabilities are missing from the init list. |
| `crates/bm-claude/src/incoming.rs` | Parse one line of the Claude Code stream: init, result, control requests, other. |
| `crates/bm-claude/src/lib.rs` | Crate bm-claude: parsing and driving the `claude --output-format stream-json` stream. |
| `crates/bm-claude/src/outgoing.rs` | Outgoing stream lines: user message, control_request, control_response. |
| `crates/bm-claude/src/process.rs` | Run a Claude Code process: lines in, parsed output events on a channel. |
| `crates/bm-claude/src/session.rs` | Claude Code session: initialize with hooks, user message, interrupt, rule answers to requests. |
| `crates/bm-claude/src/turn.rs` | Parse turn messages: text, tools, subagents, compaction, limits. |
| `crates/bm-journal/src/chain.rs` | Fingerprint chain: each line stores the SHA-256 of the previous line (R-099). |
| `crates/bm-journal/src/event.rs` | Event envelope per R-100: the event fields and a record with a time set only by the journal. |
| `crates/bm-journal/src/lib.rs` | Build Manager event journal: the event envelope (R-100). |
| `crates/bm-journal/src/read.rs` | Journal reading: all events in order; a truncated last line is skipped. |
| `crates/bm-journal/src/secrets.rs` | Secrets never reach the journal (R-102): a value is replaced by a reference "secret:<name>". |
| `crates/bm-journal/src/state.rs` | Unit state from the journal: status and time of the last move (R-099, R-101). |
| `crates/bm-journal/src/write.rs` | Journal writing: JSONL, append only, time set by the journal, flush to disk after every line. |
| `crates/bm-model/src/lib.rs` | Build Manager data model: closed lists of values. |
| `crates/bm-model/src/outcome.rs` | Run outcome: green, red or no result (R-064), and whether it counts as an attempt. |
| `crates/bm-model/src/role.rs` | Role of a step author (center, executor, reviewer, program, owner) and an environment value or explicit "no data" (R-131). |
| `crates/bm-model/src/status.rs` | Unit and plan item statuses: the closed lists of R-040 with machine names and English labels. |
| `crates/bm/src/main.rs` | Entry point of the `bm` program: for now it only prints the version; commands come per the plan. |
