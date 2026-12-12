# Code map — built by `tools/bm codemap` from module headers; do not edit by hand

| File | Purpose |
|---|---|
| `crates/kapel-claude/src/capabilities.rs` | Capability check: which required capabilities are missing from the init list. |
| `crates/kapel-claude/src/incoming.rs` | Parse one line of the Claude Code stream: init, result, control requests, other. |
| `crates/kapel-claude/src/lib.rs` | Crate kapel-claude: parsing and driving the `claude --output-format stream-json` stream. |
| `crates/kapel-claude/src/limit.rs` | Rate limit readings: reset time, used share and whether a rejection is still in force (R-039). |
| `crates/kapel-claude/src/outgoing.rs` | Outgoing stream lines: user message, control_request, control_response. |
| `crates/kapel-claude/src/process.rs` | Run a Claude Code process: lines in, parsed output events on a channel. |
| `crates/kapel-claude/src/session.rs` | Claude Code session: initialize with hooks, user message, interrupt, rule answers to requests. |
| `crates/kapel-claude/src/tokens.rs` | Token use and context of a turn, read from a result line (R-105, R-126). |
| `crates/kapel-claude/src/turn.rs` | Parse turn messages: text, tools, subagents, compaction, limits. |
| `crates/kapel-code/src/codemap.rs` | Code map text built from module headers (R-092). |
| `crates/kapel-code/src/diff.rs` | Added and removed lines of a unified diff as printed by `git diff` (R-052, R-056). |
| `crates/kapel-code/src/hotspots.rs` | Hot spots: the files that change most often in the history of a repository (R-111). |
| `crates/kapel-code/src/judgments.rs` | Mutant judgments stored by fingerprint, so a mutant is not repeated on a tip (R-056). |
| `crates/kapel-code/src/lib.rs` | Crate kapel-code: Kapel's code tools as pure logic. |
| `crates/kapel-code/src/linesigns.rs` | Recorded signs of the tests of a language without attribute syntax, found by line patterns (R-146). |
| `crates/kapel-code/src/mapfs.rs` | Stale code map check and rebuild on disk (R-092). |
| `crates/kapel-code/src/mask.rs` | Blanks comments and literals of Rust source, so later scans see only code (R-054). |
| `crates/kapel-code/src/mutants.rs` | Selects mutants only on changed lines covered by tests, at most one per line (R-056). |
| `crates/kapel-code/src/narrow.rs` | Narrow code reading: the skeleton of a file and a window of its lines (R-093). |
| `crates/kapel-code/src/ruleskeeper.rs` | Which code rules the rules keeper accepts: errors found twice and a mechanical check (R-094). |
| `crates/kapel-code/src/search.rs` | Combined search over paths, module headers and lines, and the code map query (R-093). |
| `crates/kapel-code/src/signsdata.rs` | The signs of one language (tests, skips, checks, type widening) read from TOML text (R-146). |
| `crates/kapel-code/src/testchange.rs` | The weakened tests of a change, from its touched files before and after (R-054). |
| `crates/kapel-code/src/testsigns.rs` | Recorded signs of the tests in Rust source: checks and lower thresholds per test, skipped tests (R-054). |
| `crates/kapel-code/src/types.rs` | Weakened types in a diff, found by recorded signs (R-052). |
| `crates/kapel-core/src/channel.rs` | Local channel layer: one socket API on Linux and Windows, the one place of the core that knows the OS. |
| `crates/kapel-core/src/channel_acl.rs` | Windows access lists: restrict a file to the current user. |
| `crates/kapel-core/src/client.rs` | CoreLink: the TUI's link to the core over its local socket (R-010, R-125). |
| `crates/kapel-core/src/codec.rs` | Line codec of the client protocol: one JSON object per line. |
| `crates/kapel-core/src/core.rs` | Core state: the journal opened, its events read, and the unit list rebuilt from them. |
| `crates/kapel-core/src/cpuuse.rs` | Process processor time: user plus system time of the whole process, read on Linux (R-010). |
| `crates/kapel-core/src/failures.rs` | Records of the core's own failures: start, clean stop, guard crash, stuck-unit analysis (R-116, R-117, R-119). |
| `crates/kapel-core/src/handler.rs` | Request handler: turns one client request into responses, without any transport. |
| `crates/kapel-core/src/lib.rs` | Kapel core: the client protocol and, later, the core loop that serves it. |
| `crates/kapel-core/src/pages.rs` | The Pages hook of the core: who answers the page queries and owner actions of a client (R-010, R-125). |
| `crates/kapel-core/src/peer.rs` | Peer check: whether a client of the core's socket is an agent process of this core (R-021, R-100). |
| `crates/kapel-core/src/peer_macos.rs` | macOS peer lookup: the process of a socket client and the parent of a process (R-021). |
| `crates/kapel-core/src/peer_windows.rs` | Windows peer lookup: the process of a socket client and the parent of a process (R-021, R-133). |
| `crates/kapel-core/src/protocol.rs` | Client protocol of the core: request and response messages. |
| `crates/kapel-core/src/server.rs` | Local socket server of the core and a sync client helper, on Linux and Windows. |
| `crates/kapel-core/src/turnmark.rs` | Part marker: a part of a turn longer than the slow limit is reported with its path and duration (R-010). |
| `crates/kapel-device/src/card.rs` | Device card (R-061) and `parse_devices` for the text of devices.toml. |
| `crates/kapel-device/src/confirm.rs` | Confirming a device card against what the device itself reported, with the Claude version pin (R-062). |
| `crates/kapel-device/src/fit.rs` | Fit of a run to the devices of the pool: admission, OS, programs, free memory and cores (R-060, R-061, R-067). |
| `crates/kapel-device/src/lib.rs` | Kapel device pool: the device card and the device probe plan. |
| `crates/kapel-device/src/loadread.rs` | The load of a device read from what its system printed: the command per OS and its parser (R-067, R-072). |
| `crates/kapel-device/src/pool.rs` | Device pool: states and the in-memory registry of devices (R-060, R-062). |
| `crates/kapel-device/src/probe.rs` | Device probe plan (commands per OS as data) and parsing of what a device printed (R-062). |
| `crates/kapel-device/src/probecard.rs` | The device card built from what a probe of the device printed (R-061, R-073). |
| `crates/kapel-device/src/silent.rs` | A withdrawn device that goes silent while its runs are going is reported lost (R-063, R-137). |
| `crates/kapel-device/src/ssh.rs` | An ssh target of a device and the ssh command line that reaches it (R-005, R-061). |
| `crates/kapel-device/src/sshchild.rs` | A child process run with a time limit (R-061, R-064). |
| `crates/kapel-device/src/sshconfig.rs` | The ssh devices of the local machine config: its `[[ssh_device]]` tables (R-061, R-073, R-106). |
| `crates/kapel-device/src/sshkeys.rs` | Typed keys of an ssh device table in the local machine config, and why one is refused (R-061, R-106). |
| `crates/kapel-device/src/sshline.rs` | The one command string that ssh hands to the shell of a device (R-061, R-133). |
| `crates/kapel-device/src/sshprobe.rs` | The probe of a device over ssh: detects its system and runs the probe plan (R-061, R-062, R-133). |
| `crates/kapel-device/src/sshrun.rs` | One command run over ssh with a time limit (R-061, R-064). |
| `crates/kapel-device/src/vanish.rs` | The vanished device rule: heartbeat and sweep over the pool (R-063). |
| `crates/kapel-device/src/waitreason.rs` | Why a queued run waits: all fitting devices are busy, or there is no device for it (R-137). |
| `crates/kapel-env/src/change.rs` | Who may change a guard or check: the center, or the owner's word for security-class elements. |
| `crates/kapel-env/src/checkscope.rs` | The scope of a check: its step, paths and setting, and where it applies (R-145). |
| `crates/kapel-env/src/class.rs` | Class of a guard or check and the mechanical security rule applied when one is created. |
| `crates/kapel-env/src/codeprompt.rs` | The code rules section of the executor's starting prompt (R-095). |
| `crates/kapel-env/src/coderules.rs` | Code rules with a scope mark, and the general ones that form a new project's template (R-095). |
| `crates/kapel-env/src/counter.rs` | A counter that cannot exist without the action recorded for its threshold (R-090). |
| `crates/kapel-env/src/countersignal.rs` | A reached threshold runs the recorded action and signals the center; the owner only per R-018 (R-090). |
| `crates/kapel-env/src/datadecl.rs` | Read the kind and the topic list of a Data element text (R-148). |
| `crates/kapel-env/src/declared.rs` | The declaration of a setting read from TOML text, its domain, values and project facts (R-144). |
| `crates/kapel-env/src/declaredchange.rs` | Who may override a declared setting for a project, and what an accepted override records (R-144). |
| `crates/kapel-env/src/devicecheck.rs` | Version check of a device before work is given out (R-083). |
| `crates/kapel-env/src/generalrules.rs` | The built-in general code rules of the new-project template (R-095). |
| `crates/kapel-env/src/helpcount.rs` | The "did not help" count of a check and the verdict on whether it must be fixed. |
| `crates/kapel-env/src/lib.rs` | Kapel environment elements: guards and checks with a security or quality class. |
| `crates/kapel-env/src/normmark.rs` | The mark of each clause of a norm and the counts per setting group (R-143). |
| `crates/kapel-env/src/norms.rs` | The declaration of a norm that a system applies, read from TOML text (R-143). |
| `crates/kapel-env/src/onehome.rs` | One rule, one place: finds duplicated and contradicting rules (R-086). |
| `crates/kapel-env/src/package.rs` | Package manifest of environment elements and docs, with validation. |
| `crates/kapel-env/src/rollback.rs` | Package history with restore, and the response to a broken guard: block and restore the previous version. |
| `crates/kapel-env/src/rulefollowup.rs` | What follows a violated text rule: a plan item to make it a guard or check, or a clarification (R-087). |
| `crates/kapel-env/src/rulescore.rs` | Where a rule is put, and the rules core must not be longer than its limit, or the check is red (R-085). |
| `crates/kapel-env/src/toolanswers.rs` | The ordered answers of a missing tool item, one list for raising, listing and answering it (R-064, R-125). |
| `crates/kapel-env/src/toolneed.rs` | Tools a unit needs that a device card's programs do not list, and the install note. |
| `crates/kapel-env/src/violation.rs` | Record of a violated text rule: which rule, where, who (R-087). |
| `crates/kapel-gate/src/addedfinding.rs` | A finding of an added reviewer question must name a rule or a requirement (R-147). |
| `crates/kapel-gate/src/batch.rs` | One review for a batch of small units of one module, one verdict each (R-057). |
| `crates/kapel-gate/src/counter.rs` | Unit failure counter across all gates: the cut finer decision (R-048, R-059). |
| `crates/kapel-gate/src/fixsize.rs` | Size verdict with the tolerance for the fix round after a failed review (R-035). |
| `crates/kapel-gate/src/fmtoff.rs` | Refuses an edit that turns formatting off (R-035). |
| `crates/kapel-gate/src/fork.rs` | Small and obvious edit fork: decided by numbers, not by the mark alone (R-051). |
| `crates/kapel-gate/src/knownfindings.rs` | Known findings of checks, counted by check, path and rule without line numbers (R-112). |
| `crates/kapel-gate/src/knownred.rs` | Known red list: judge a failing run only by its new failures (R-112). |
| `crates/kapel-gate/src/lib.rs` | Kapel gates: the fixed path of a unit, the same for every unit (R-050). |
| `crates/kapel-gate/src/lintoutput.rs` | Findings of an ordinary linter output, each in a tracked file (R-112). |
| `crates/kapel-gate/src/lintscope.rs` | Judge a red linter by the files the unit changes (R-112). |
| `crates/kapel-gate/src/mark.rs` | Gate mark: the outcome of a gate run stored with the fingerprint of the tip (R-055, R-058). |
| `crates/kapel-gate/src/path.rs` | The single order of steps of a unit: attempt steps and post-merge steps (R-050). |
| `crates/kapel-gate/src/place.rs` | Findings of a check with their place, read from its output (R-145). |
| `crates/kapel-gate/src/quarantine.rs` | Unstable tests found by two outcomes on one input, and the quarantine rule (R-150). |
| `crates/kapel-gate/src/readfacts.rs` | Facts the program reads itself are kept against an agent's report of them (R-058). |
| `crates/kapel-gate/src/releasefiles.rs` | Reads the files a check of the release step gives (R-152). |
| `crates/kapel-gate/src/required.rs` | The systems a project requires its gate to be green on, a project setting (R-133, R-106). |
| `crates/kapel-gate/src/results.rs` | Results keyed by commit fingerprint: no repeated run, flaky detection (R-055, R-064). |
| `crates/kapel-gate/src/review.rs` | Review gate: the verdict of a fresh reviewer only (R-057). |
| `crates/kapel-gate/src/reviewban.rs` | The reviewer's write ban lives in the tool set of its session, not in its prompt (R-057). |
| `crates/kapel-gate/src/reviewtask.rs` | Reviewer task with the plan item and parent requirement texts (R-057). |
| `crates/kapel-gate/src/selection.rs` | Fast-check test set: a wider set when the selection is empty, failed or uncertain (R-053). |
| `crates/kapel-gate/src/steps.rs` | Gate steps: exit codes of steps and aggregation into one run outcome (R-053, R-058). |
| `crates/kapel-gate/src/systems.rs` | One gate outcome of a commit from the results of its runs on each system (R-133). |
| `crates/kapel-gate/src/systemstore.rs` | Results per system: a result of one system is never reused for another (R-133). |
| `crates/kapel-gate/src/testoutcome.rs` | Test outcomes read from the output of a gate step: the lines `test-outcome: <name> | pass` or `| fail` (R-150). |
| `crates/kapel-gate/src/weaken.rs` | Detect weakening of tests against recorded signs: deleted, skipped, fewer checks, lower threshold (R-054). |
| `crates/kapel-journal/src/chain.rs` | Fingerprint chain: each line stores the SHA-256 of the previous line (R-099). |
| `crates/kapel-journal/src/corelog.rs` | The log of the core on stderr: every line is scrubbed of secret values (R-102). |
| `crates/kapel-journal/src/epoch.rs` | Process-wide journal epoch: a kept fold is valid only inside the epoch it was made in. |
| `crates/kapel-journal/src/event.rs` | Event envelope per R-100: the event fields and a record with a time set only by the journal. |
| `crates/kapel-journal/src/lib.rs` | Kapel event journal: the event envelope (R-100). |
| `crates/kapel-journal/src/read.rs` | Journal reading: all events in order; a truncated last line is skipped. |
| `crates/kapel-journal/src/secrets.rs` | Secrets never reach the journal (R-102): a value is replaced by a reference "secret:<name>". |
| `crates/kapel-journal/src/stamp.rs` | Fields the journal fills in itself: the attempt of a unit, harness version and run times (R-100). |
| `crates/kapel-journal/src/state.rs` | Unit state from the journal: status and time of the last move (R-099, R-101). |
| `crates/kapel-journal/src/testdir.rs` | Test-only temp folder guard: a thin wrapper over the shared `kapel_model::testdir::TestDir`. |
| `crates/kapel-journal/src/times.rs` | Open runs, active items, gates, sessions and merges, and the times set on the entry that ends each (R-100). |
| `crates/kapel-journal/src/write.rs` | Journal writing: JSONL, append only, time set by the journal, flush to disk after every line. |
| `crates/kapel-link/src/action.rs` | Owner actions of the client link and the replies to notifications (R-124, R-125, R-120, R-134..R-138, R-142). |
| `crates/kapel-link/src/attempt.rs` | Types of the Attempt and Run pages of a project in the client link: steps, runs and tests (R-104). |
| `crates/kapel-link/src/conversation.rs` | Types of the conversation page of a session in the client link (R-125, R-139). |
| `crates/kapel-link/src/coverage.rs` | Types of the coverage page of the client link: topic gaps and requirements no test names (R-148, R-149, R-120). |
| `crates/kapel-link/src/declared.rs` | Types of the settings a system declares in the client link: one row per setting, by group (R-144, R-143). |
| `crates/kapel-link/src/health.rs` | The health page of the client link: the journal write fault of the core (R-103). |
| `crates/kapel-link/src/journal.rs` | Types of the journal page of the client link: the events of a project or unit, without event data (R-098). |
| `crates/kapel-link/src/lib.rs` | Crate kapel-link: the message types of the client link between the TUI and the core (R-120, R-125). |
| `crates/kapel-link/src/limits.rs` | Types of the numeric settings of a project in the client link: each value with its change history (R-106). |
| `crates/kapel-link/src/metrics.rs` | Types of the metrics page of the client link: each metric with its definition and figures (R-105, R-107). |
| `crates/kapel-link/src/newproject.rs` | The step order of a new project, shared by the TUI and the core (R-142). |
| `crates/kapel-link/src/other.rs` | Types of the connect, systems, notifications and settings pages of the client link (R-124, R-137, R-138, R-142). |
| `crates/kapel-link/src/page.rs` | The pages of the client link: what the core answers to each page query (R-120, R-125). |
| `crates/kapel-link/src/projects.rs` | Types of the project and session pages of the client link (R-126, R-127, R-139). |
| `crates/kapel-link/src/query.rs` | Page queries of the client link: what the TUI asks the core to show (R-120, R-125). |
| `crates/kapel-link/src/sections.rs` | Types of the Merge and Environment sections of a project in the client link (R-107). |
| `crates/kapel-link/src/stall.rs` | The stall fact of the client link: why nothing moves (R-124). |
| `crates/kapel-link/src/system.rs` | Types of the page of one system of the client link: its parts and histories (R-084, R-136). |
| `crates/kapel-link/src/versions.rs` | Types of the versions page of the client link: the fast and stable channels of a project (R-080, R-081, R-082). |
| `crates/kapel-link/src/work.rs` | Types of the structure, jobs and processes pages of the client link (R-120, R-127, R-122). |
| `crates/kapel-merge/src/bisect.rs` | Bisection of a red snapshot to the guilty merge, and the rollback plan. |
| `crates/kapel-merge/src/changelog.rs` | List of changes per version, grouped as in Keep a Changelog. |
| `crates/kapel-merge/src/directwrite.rs` | Detection of a direct write that reached the main branch despite protection (R-077). |
| `crates/kapel-merge/src/growth.rs` | Version growth by the kind of change of the units in a snapshot. |
| `crates/kapel-merge/src/lib.rs` | Kapel merge queue, snapshots and versions. |
| `crates/kapel-merge/src/mapcheck.rs` | Stale code map verdict: compares the committed map with its rebuild and names the modules (R-076). |
| `crates/kapel-merge/src/mapqueue.rs` | The queue rebuilds the code map on the fresh main branch and refuses a stale one (R-076). |
| `crates/kapel-merge/src/ownerno.rs` | The owner's no on a stable version: a project setting chooses correction or rollback. |
| `crates/kapel-merge/src/protect.rs` | Main branch protection: the decision that refuses a direct write to the main branch (R-077). |
| `crates/kapel-merge/src/protection.rs` | Required server protection and agent sandbox rule of the main branch, their weaknesses and gaps (R-077). |
| `crates/kapel-merge/src/queue.rs` | Merge queue logic: admission of a checked change stack on the fresh main branch. |
| `crates/kapel-merge/src/releasekeep.rs` | What a released version keeps: the released files with their hashes and the build record. |
| `crates/kapel-merge/src/snapshot.rs` | Snapshots of merged units and the one-full-run-per-snapshot state machine. |
| `crates/kapel-merge/src/trailers.rs` | Trailer lines of a merge commit, as Conventional Commits 1.0.0 footers. |
| `crates/kapel-merge/src/version.rs` | Version numbers and the fast channel: each green snapshot gets the next patch number. |
| `crates/kapel-merge/src/window.rs` | Check window rule: how many items are checked at once, and how it moves. |
| `crates/kapel-metrics/src/branch.rs` | Share of green time of the main branch, with the not-checked state (R-105). |
| `crates/kapel-metrics/src/catalogue.rs` | Catalogue of the 24 metrics of R-105 and R-153 (name, definition, source event kinds) and the metric value type. |
| `crates/kapel-metrics/src/context.rs` | Permanent context size of agents: mean per role and the largest over all roles (R-105). |
| `crates/kapel-metrics/src/cost.rs` | Cost of a merged unit in tokens by role, and the share of runs that did not end in a merge (R-105). |
| `crates/kapel-metrics/src/datafield.rs` | Data fields of journal events: strings that are not blank, and the `no_data` list of fields not given. |
| `crates/kapel-metrics/src/freshness.rs` | Code map freshness: merges and time since the latest code map build (R-105). |
| `crates/kapel-metrics/src/helpshare.rs` | Did-not-help share of checks: the center's 'did not help' marks over a check's triggers (R-089, R-097, R-105). |
| `crates/kapel-metrics/src/lib.rs` | Metrics computed from the journal: the catalogue of 24 metrics and the value type (R-105, R-153). |
| `crates/kapel-metrics/src/load.rs` | Device load: the share of a time window each device spent running agents (R-105). |
| `crates/kapel-metrics/src/plan.rs` | Plan change reading, plan volatility, plan growth, items without a parent, owner appeals and guard triggers (R-105). |
| `crates/kapel-metrics/src/projshare.rs` | Project share: the share of all finished runs that belongs to each project (R-105). |
| `crates/kapel-metrics/src/release.rs` | Time from the first commit of a unit to its release per channel, and releases per period (R-153). |
| `crates/kapel-metrics/src/rules.rs` | Rule violations per rule, loaded rules per session: from rule_violated, rules_loaded and session_started (R-105). |
| `crates/kapel-metrics/src/settings.rs` | Settings with built-in defaults and a history of changes (R-106). |
| `crates/kapel-metrics/src/shortrun.rs` | Waiting of short runs before they start: the mean time between queued and started (R-105). |
| `crates/kapel-metrics/src/testjournal.rs` | Test-only journal helper: writes events to a real journal and reads them back. |
| `crates/kapel-metrics/src/threshold.rs` | Thresholds read from settings and the signals they raise (R-105, R-106). |
| `crates/kapel-metrics/src/waiting.rs` | Event view, waiting time, attempts and rework share per unit (R-105). |
| `crates/kapel-model/src/lib.rs` | Kapel data model: closed lists of values. |
| `crates/kapel-model/src/outcome.rs` | Run outcome: green, red or no result (R-064), and whether it counts as an attempt. |
| `crates/kapel-model/src/role.rs` | Role of a step author (center, executor, reviewer, program, owner) and an environment value or explicit "no data" (R-131). |
| `crates/kapel-model/src/status.rs` | Unit and plan item statuses: the closed lists of R-040 with machine names and English labels. |
| `crates/kapel-model/src/testdir.rs` | Test helper: a fresh, empty, unique temp folder removed on drop. |
| `crates/kapel-pages/src/answer.rs` | The owner's answer to a session permission notification (R-124, R-139). |
| `crates/kapel-pages/src/attemptfold.rs` | The steps and tests of an attempt of a unit, folded from journal events (R-104). |
| `crates/kapel-pages/src/attemptpage.rs` | The Attempt page of a unit: its steps, tests, runs and status, from the journal (R-104). |
| `crates/kapel-pages/src/backend.rs` | The page backend: the first page queries answered from the journal and the Live hook (R-120, R-125, R-127). |
| `crates/kapel-pages/src/card.rs` | The State and Information tabs of a project card, folded from the journal (R-127). |
| `crates/kapel-pages/src/connect.rs` | The rows of the connect and systems pages, folded from the journal (R-120, R-136, R-137, R-138). |
| `crates/kapel-pages/src/connectionactions.rs` | The owner's new connection record and the connections of a project (R-140, R-099, R-125). |
| `crates/kapel-pages/src/conversationpage.rs` | The conversation page of a session: a window of its kept entries and the session that continues it (R-125). |
| `crates/kapel-pages/src/create.rs` | The owner's creation of a project step by step, and what it can be created with (R-142). |
| `crates/kapel-pages/src/declared.rs` | The declared settings of a project's Norms page, by group, and the owner's change of one (R-144, R-143, R-088). |
| `crates/kapel-pages/src/deviceactions.rs` | The owner's withdraw, reconnect and places of a device, connect and disconnect of an environment (R-120, R-137, R-138). |
| `crates/kapel-pages/src/envpage.rs` | The Environment section of a project: its system, package version, rules and documents (R-107, R-084). |
| `crates/kapel-pages/src/helpaction.rs` | The owner's "did not help" mark on a check trigger from the client link (R-089, R-097). |
| `crates/kapel-pages/src/jobs.rs` | Jobs of the Jobs tab and the Processes page: the active runs (R-120, R-127). |
| `crates/kapel-pages/src/journalpage.rs` | The journal page: the events of a project or unit in journal order, a page at a time (R-098). |
| `crates/kapel-pages/src/lib.rs` | Crate kapel-pages: the core's answers to the pages and actions of the TUI (R-120, R-125). |
| `crates/kapel-pages/src/lifecycle.rs` | The owner's archive, return and system switch of a project (R-134, R-135). |
| `crates/kapel-pages/src/limits.rs` | The numeric settings of a project: the page rows and the owner's change, with their history (R-106). |
| `crates/kapel-pages/src/live.rs` | The hook for what the journal does not hold: plans, asks, machines, folders, outside sessions (R-125, R-127). |
| `crates/kapel-pages/src/mergepage.rs` | The Merge section of a project: its merge queue, merged units and red head, from the journal (R-107). |
| `crates/kapel-pages/src/metrics.rs` | The metrics page of a project: the twenty-four metrics computed from its journal events (R-105, R-153). |
| `crates/kapel-pages/src/networked.rs` | The owner's record that a project is networked (R-144, R-088). |
| `crates/kapel-pages/src/newdefaults.rs` | The defaults of a new session of a project, folded from the journal (R-004). |
| `crates/kapel-pages/src/norms.rs` | The norms of a project's Norms page: what holds each clause, why one is off, and the counts by group (R-143). |
| `crates/kapel-pages/src/notices.rs` | The notifications window: items that wait for the owner, folded from the journal (R-124, R-139). |
| `crates/kapel-pages/src/openpoint.rs` | The owner's reply to a retelling item that carries an open point: a chosen option or a No (R-111). |
| `crates/kapel-pages/src/openpoint/tests.rs` | Tests of the replies to a retelling item with an open point. |
| `crates/kapel-pages/src/ownerword.rs` | The owner's word given on its own: device admission, security elements and project weight (R-020). |
| `crates/kapel-pages/src/planoutcome.rs` | The owner's postponing or override of the plan item of a unit by the owner's word (R-045, R-021, R-020). |
| `crates/kapel-pages/src/projects.rs` | The rows of the projects page, folded from the journal (R-127, R-134, R-135). |
| `crates/kapel-pages/src/releasefiles.rs` | What a released version kept (files, hashes, build record) and the project card line when the setting is off (R-152). |
| `crates/kapel-pages/src/remarkaction.rs` | The owner's remark about the product: it is recorded verbatim and becomes a plan item (R-033). |
| `crates/kapel-pages/src/runpage.rs` | The Run page of one run: its unit, device, state, outcome and tests, from the journal (R-104). |
| `crates/kapel-pages/src/sessionactions.rs` | The owner's new session, continuation of a closed one and message, interrupt and close of a session, validated for the live host (R-004, R-125). |
| `crates/kapel-pages/src/slotjobs.rs` | Waits for a run place as waiting jobs: the busy answers of the run limiter since the current wait began (R-072). |
| `crates/kapel-pages/src/stall.rs` | Why nothing moves, folded from the journal: held merges and what waits (R-124, R-041). |
| `crates/kapel-pages/src/stepword.rs` | The owner's answer to a template step that waits for the word, recorded as an owner word (R-108, R-110, R-124). |
| `crates/kapel-pages/src/structure.rs` | The Structure tab of a project: its parts, their works and the journal of finished works (R-127). |
| `crates/kapel-pages/src/systemactions.rs` | The owner's archive of a system (R-136). |
| `crates/kapel-pages/src/systempage.rs` | The page of one system: its parts, package versions and life, folded from the journal (R-084, R-136). |
| `crates/kapel-pages/src/tree.rs` | The sessions of each project: the tree of active ones and the journal of finished ones (R-126, R-139). |
| `crates/kapel-pages/src/tuisettings.rs` | The TUI's own settings: the page rows and the owner's change, journaled (R-120, R-106). |
| `crates/kapel-pages/src/twinanswer.rs` | The owner's answer to an inbox item, copied to its open twins. |
| `crates/kapel-pages/src/typescover.rs` | The declared languages of a project whose types nothing checks, for the card (R-146). |
| `crates/kapel-pages/src/untested.rs` | The requirements of the baseline that no test names, with their share (R-149). |
| `crates/kapel-pages/src/usageaction.rs` | The owner's choice of what a system does at the usage threshold (R-039). |
| `crates/kapel-pages/src/versions.rs` | The versions page of a project: its fast and stable channels, folded from the journal (R-080, R-081, R-082). |
| `crates/kapel-pages/src/viewaction.rs` | The owner's changed view: the request is recorded verbatim, a confirmed retelling parks the affected units (R-046). |
| `crates/kapel-pages/src/violationaction.rs` | The owner reports a violation of a text rule (R-087). |
| `crates/kapel-pages/src/withdrawunit.rs` | The owner's withdrawal of a unit: runs cancelled, queue left, branch closed, open sessions stopped (R-047, R-021). |
| `crates/kapel-plan/src/affects.rs` | What a change of a plan item or unit affects (R-031). |
| `crates/kapel-plan/src/asked.rs` | The requirements a unit is asked for: its own list, else the parents of its plan item (R-149). |
| `crates/kapel-plan/src/checkgone.rs` | The files a unit check names, and the checks whose file a later unit deletes (R-078, R-079). |
| `crates/kapel-plan/src/cutcheck.rs` | Cut check: refuses a cut when a part is estimated above the cut target. |
| `crates/kapel-plan/src/giveout.rs` | Give-out check: the conditions a unit must meet before it is given out (R-037). |
| `crates/kapel-plan/src/lib.rs` | Kapel plan as a file: types for items and units, and parsing from TOML text. |
| `crates/kapel-plan/src/moves.rs` | Unit status moves as a pure check (R-041, R-044). |
| `crates/kapel-plan/src/tasks.rs` | Task list: which plan units are ready, blocked, waiting for a place or active (R-038). |
| `crates/kapel-plan/src/types.rs` | Plan file types (settings, items, units) and `parse_plan` from TOML text. |
| `crates/kapel-plan/src/usage.rs` | Usage threshold decision and the stop plan that follows from it (R-039). |
| `crates/kapel-plan/src/validate.rs` | Plan validation: ids, parents, items and dependencies of units. |
| `crates/kapel-plan/src/wave.rs` | Wave start and end events and stalled-item detection (R-049). |
| `crates/kapel-plan/src/withdraw.rs` | Plan for withdrawing a unit: what to cancel, leave and close (R-047, R-044). |
| `crates/kapel-project/src/archive.rs` | Archive and return of a project, journaled by the owner; nothing is erased (R-134, R-044, R-099). |
| `crates/kapel-project/src/archiveeffects.rs` | What an archive stops: give-out, open sessions and queued runs (R-134). |
| `crates/kapel-project/src/baselinelog.rs` | Baseline entries of the requirements in the journal: the first from the base version step, later ones from baseline_made. |
| `crates/kapel-project/src/card.rs` | Project card and default environment package, created at registration (R-108). |
| `crates/kapel-project/src/connections.rs` | The connections of a project and its primary one: the checks of a list, the event that sets it and its fold (R-140, R-099). |
| `crates/kapel-project/src/corecheck.rs` | The stored rules core checked again against the current rules and limit (R-085). |
| `crates/kapel-project/src/coreoverview.rs` | Decides whether a text of the rules core is a project overview, something the code already shows (R-113). |
| `crates/kapel-project/src/description.rs` | The project description with its four parts and unclear marks (R-023). |
| `crates/kapel-project/src/fastchecks.rs` | The fast checks and mutant commands a project declares in .kapel/project.toml (R-050, R-052, R-053, R-056). |
| `crates/kapel-project/src/folders.rs` | The folder browser of this machine: list, create and ensure folders (R-142). |
| `crates/kapel-project/src/lib.rs` | Kapel projects: registration, new-project template, description, stack, structure and skeleton. |
| `crates/kapel-project/src/localproject.rs` | The types of a project's run settings and the parsing of the text of .kapel/project.toml (R-013, R-106, R-133). |
| `crates/kapel-project/src/newproject.rs` | The draft of a new project, answered step by step: from the name to the system (R-142). |
| `crates/kapel-project/src/projectfolders.rs` | The folders of a project on its devices, set by the owner and folded from the journal (R-142, R-099). |
| `crates/kapel-project/src/projectparts.rs` | The parts of a project that a list of unit files touches (R-113). |
| `crates/kapel-project/src/projectseed.rs` | The files a new project needs so that the core can serve its folder (R-142, R-023, R-013). |
| `crates/kapel-project/src/projectsystem.rs` | The system a project is built by, switched by the owner and folded from the journal (R-135, R-136). |
| `crates/kapel-project/src/registry.rs` | The "project registered" journal event and the project registry folded from the journal (R-108). |
| `crates/kapel-project/src/retelling.rs` | The retelling to the owner, confirmed only by the owner's word (R-023). |
| `crates/kapel-project/src/rulescore.rs` | The rules core of a new project, built from its principles and the general code rules, and its limit (R-109). |
| `crates/kapel-project/src/rulesort.rs` | Sorting of an old text rule into guard, check, core, skill or outdated by its marks (R-114, R-085). |
| `crates/kapel-project/src/rulessource.rs` | Which set of code rules a rules core was built from, as the journal keeps it (R-095). |
| `crates/kapel-project/src/sample.rs` | A sound sample project "p" that passes every template step, for tests (R-109). |
| `crates/kapel-project/src/sensitive.rs` | The sensitive paths of a project: which changed files touch them and which names are refused. |
| `crates/kapel-project/src/signcover.rs` | The declared languages of a project that have no test signs (R-146). |
| `crates/kapel-project/src/skeleton.rs` | The skeleton check before the first unit: build, linter and tests run green (R-110). |
| `crates/kapel-project/src/skeletongate.rs` | Gate steps derived from the text of skeleton.toml, merged with the owner's steps (R-110). |
| `crates/kapel-project/src/stack.rs` | The stack choice record, its problems and the chosen stack (R-029). |
| `crates/kapel-project/src/stepcheck.rs` | Each template step is passed only by its check (R-109). |
| `crates/kapel-project/src/steplog.rs` | Template steps kept in the journal: the step event, progress and recording (R-109). |
| `crates/kapel-project/src/structure.rs` | The two structure diagrams of a project, tied to a requirements baseline (R-030). |
| `crates/kapel-project/src/systemuse.rs` | The system a unit works under, and the projects that use a system (R-135, R-136). |
| `crates/kapel-project/src/template.rs` | The new-project template as ordered steps (R-109). |
| `crates/kapel-reqs/src/assignment.rs` | The assignment of the project review by a fresh read-only agent before the baseline version (R-027). |
| `crates/kapel-reqs/src/baseline.rs` | Baseline versions of the requirements, their history of what and why, and the version fields (R-028). |
| `crates/kapel-reqs/src/doc.rs` | Parse the text of a requirements document into its requirement blocks (R-025). |
| `crates/kapel-reqs/src/form.rs` | Check the form of a requirements document: headings, numbers, fields, origins and wording (R-025). |
| `crates/kapel-reqs/src/freshness.rs` | Whether a reviewer is fresh, computed from the journal and never from what a session says (R-027). |
| `crates/kapel-reqs/src/impact.rs` | What a changed view of the owner affects, computed by the links of the plan (R-046). |
| `crates/kapel-reqs/src/kindsfound.rs` | Project kinds found by the analysis of an existing project, each marked confirmed or assumed (R-111). |
| `crates/kapel-reqs/src/lib.rs` | Kapel requirements: reading, form and wording check of a project's requirements document (R-025). |
| `crates/kapel-reqs/src/outline.rs` | Whether a plan is detailed for the near wave only and in outline beyond it (R-034). |
| `crates/kapel-reqs/src/own.rs` | The program's own requirement text by id, from its embedded requirements file. |
| `crates/kapel-reqs/src/ready.rs` | "Ready" belongs to a version: it is in the stable channel and has the owner's yes on its number (R-042). |
| `crates/kapel-reqs/src/recovered.rs` | A requirement recovered from code carries one of three marks and links to the code (R-111). |
| `crates/kapel-reqs/src/redirect.rs` | A new view of the owner: the record of the center, and its impact after the yes of the owner (R-046). |
| `crates/kapel-reqs/src/releaselog.rs` | A version's release record and the owner's words on it, read from the journal (R-042). |
| `crates/kapel-reqs/src/remark.rs` | The plan item of the owner's remark, placed by the center under the remark or a version (R-033, R-031). |
| `crates/kapel-reqs/src/testmarks.rs` | Requirement numbers named by a marker in the text of test source files (R-149). |
| `crates/kapel-reqs/src/topics.rs` | Topics the requirements must cover, and which of them a requirements file covers (R-148). |
| `crates/kapel-reqs/src/trace.rs` | Table of requirements to the test files that name them, and the share no test names (R-149). |
| `crates/kapel-reqs/src/tracegate.rs` | Parent requirements checked by a test that a unit adds no test naming (R-149 gate part). |
| `crates/kapel-reqs/src/view.rs` | The owner confirms only the records of their view of the product (R-026). |
| `crates/kapel-reqs/src/wording.rs` | Check the wording of a requirement: no deferred or vague words, and no 'how' in What (R-025). |
| `crates/kapel-runs/src/boundedread.rs` | The one read of a manifest or lock file of a project: a plain file of at most 4 MiB, never a part of one (R-077). |
| `crates/kapel-runs/src/cleanup.rs` | Store cleaning: removes gone projects' stores and live projects' unused builds (R-077). |
| `crates/kapel-runs/src/device.rs` | Matching a run to a device that has everything it needs (R-067, R-068). |
| `crates/kapel-runs/src/envcommands.rs` | Commands of the gate's Python tools in an environment that holds their module without the console script. |
| `crates/kapel-runs/src/envrunners.rs` | Test runners a project's gate environment must hold: the wanted list and the missing check. |
| `crates/kapel-runs/src/failures.rs` | Counter of prepare failures in a row on the same manifest and lock (R-077). |
| `crates/kapel-runs/src/flaky.rs` | Detects a flaky run by repeating the same input and comparing outcomes (R-064). |
| `crates/kapel-runs/src/host.rs` | Gate sandbox host: the caller's toolchain locations, all a gate takes from the caller (R-077). |
| `crates/kapel-runs/src/lib.rs` | Kapel runs: run kinds and strict requirements. |
| `crates/kapel-runs/src/list.rs` | Run record and the run list in arrival order (R-065, R-069). |
| `crates/kapel-runs/src/listcollect.rs` | Collects the dependency files of a folder, opening only regular files of a fair size. |
| `crates/kapel-runs/src/listdeps.rs` | Dependencies read from Cargo.lock, uv.lock, package-lock.json and requirements texts for the gate lists. |
| `crates/kapel-runs/src/listfetch.rs` | Composes the advisory and registry list files of a folder's dependencies from fetched pages. |
| `crates/kapel-runs/src/listkeep.rs` | The project store keeps the last fetched advisory and registry lists (R-158). |
| `crates/kapel-runs/src/listosv.rs` | Advisory request and reply of the OSV service for the gate lists. |
| `crates/kapel-runs/src/listreg.rs` | Registry page address, publish time and list line of one dependency for the gate lists. |
| `crates/kapel-runs/src/local.rs` | Local runner: the run limiter of the local machine config and gate steps run under it (R-053). |
| `crates/kapel-runs/src/npmdeps.rs` | Gate dependencies: the `node_modules` of a project, installed into its store (R-077, R-110). |
| `crates/kapel-runs/src/order.rs` | Pure ordering of waiting runs by kind, project share and aging (R-066). |
| `crates/kapel-runs/src/outcome.rs` | Starting and ending a run: green and red leave the list, no result returns it to waiting (R-064). |
| `crates/kapel-runs/src/parts.rs` | Splits a long suite into parts that each fit a time limit (R-071). |
| `crates/kapel-runs/src/prepare.rs` | Gate prepare step: dependencies are downloaded outside the sandbox without project code (R-077). |
| `crates/kapel-runs/src/pydeps.rs` | What a Python project declares as third-party dependencies, read as data (R-077, R-110). |
| `crates/kapel-runs/src/pylist.rs` | Gate dependencies of a Python project without `uv` or `pyproject.toml`: a venv and an install of prebuilt packages (R-077, R-110). |
| `crates/kapel-runs/src/pylock.rs` | The uv lock of a Python project kept in its store, one per dependency fingerprint of its manifests without it (R-077, R-110). |
| `crates/kapel-runs/src/pylockgiven.rs` | The record of a uv.lock the program wrote into a folder: its bytes and what tells that very file apart (R-077). |
| `crates/kapel-runs/src/pylockmarks.rs` | The busy and result files of the lock judge and update in a project store: who holds them and when they go (R-077). |
| `crates/kapel-runs/src/pyreqs.rs` | The pip requirement list of a Python project, written from its declared lists (R-077, R-110). |
| `crates/kapel-runs/src/pytestdeps.rs` | The test dependencies a Python project declares in tox.ini, setup.cfg, Pipfile and setup.py, read as data. |
| `crates/kapel-runs/src/pyuv.rs` | Gate dependencies of a Python project: `uv sync` of prebuilt packages into the project store (R-077, R-110). |
| `crates/kapel-runs/src/run.rs` | Run kinds and strict requirements (R-065, R-069). |
| `crates/kapel-runs/src/sandbox.rs` | Gate sandbox: the bubblewrap command with only the step's folders writable (R-077, R-053). |
| `crates/kapel-runs/src/sessiondeps.rs` | Prepared dependencies of a session folder: installed into the project store as the gate does (R-077, R-057). |
| `crates/kapel-runs/src/slotwait.rs` | A wait for a run slot is a list entry with a threshold (R-072). |
| `crates/kapel-runs/src/stacktools.rs` | Stack tools: what of the device's Python tools and node a sandbox shows (R-077, R-053, R-158). |
| `crates/kapel-runs/src/store.rs` | Per-project store: the folders of one project on this device (R-077). |
| `crates/kapel-runs/src/storeuse.rs` | Project store in use: the lock against removal and the last-use marks of its builds (R-077). |
| `crates/kapel-runs/src/toolchain.rs` | The project's toolchain pin, read as data: rustup never sees the file (R-077). |
| `crates/kapel-runs/src/toolinstall.rs` | Gate tools: a pinned bandit and eslint for the project store, clippy for its toolchain (R-158). |
| `crates/kapel-runs/src/toolmiss.rs` | Missing check tool: exit code and reading of the report file. |
| `crates/kapel-runs/src/unpin.rs` | Releasing waiting runs from a withdrawn device (R-137, R-065). |
| `crates/kapel-runs/src/winconfig.rs` | Windows gate settings of the local config and the synthetic SID of one run (R-077, R-133, R-053). |
| `crates/kapel-runs/src/winenv.rs` | The explicit environment of a Windows gate step: nothing is taken from the caller (R-077, R-133, R-053). |
| `crates/kapel-runs/src/wingrant.rs` | Rights of one Windows gate run on its folders, given with icacls and removed by a guard (R-077, R-133, R-053). |
| `crates/kapel-runs/src/winowner.rs` | The owner side of one Windows gate step: the runner started as the gate user and its result (R-077, R-133, R-053). |
| `crates/kapel-runs/src/winparts.rs` | The pieces of the owner side of a Windows gate step: credential text, account SID, run folder, runner wait (R-077, R-133, R-053). |
| `crates/kapel-runs/src/winprepare.rs` | Preparation of one Windows gate step by its owner: run folder, rights, desktop and request (R-077, R-133, R-053). |
| `crates/kapel-runs/src/winrunner.rs` | The runner of one Windows gate step inside the gate user: its request, its run and its result (R-077, R-133, R-053). |
| `crates/kapel-runs/src/winstep.rs` | The Windows part of the local gate: a step runs only as the gate user, else there is no result (R-077, R-133, R-053). |
| `crates/kapel-sessions/src/assigned.rs` | An executor's task is a given-out unit, in the plan and running; the hand-in of its result is checked (R-015). |
| `crates/kapel-sessions/src/bashguard.rs` | Bash guard: a command may not name a path outside the write roots (R-057, R-016). |
| `crates/kapel-sessions/src/capcheck.rs` | Start check of a session: pinned version and required capabilities per device (R-008). |
| `crates/kapel-sessions/src/codetools.rs` | The narrow code-reading tools of a session over one folder: code map, file skeleton, code window and combined search (R-093). |
| `crates/kapel-sessions/src/decision.rs` | Permission decision by rules and question routing (R-006). |
| `crates/kapel-sessions/src/folderrule.rs` | Folder rule: the working folder of a restricted session holds no write root of its own (R-057). |
| `crates/kapel-sessions/src/guarded.rs` | Write guard applied to a session's permission requests: file writes and Bash commands (R-057, R-016). |
| `crates/kapel-sessions/src/hardguard.rs` | Hard write guard: the PreToolUse hook, its answer and the rule of a session (R-057). |
| `crates/kapel-sessions/src/keptrules.rs` | Kapel's security rules in the settings of a launch that skips the harness questions (R-004, R-006, R-088). |
| `crates/kapel-sessions/src/launchargs.rs` | Launch arguments of the Bash sandbox for sessions with write roots (R-057). |
| `crates/kapel-sessions/src/lib.rs` | Kapel sessions: parameters, the session record, starts and sessions outside Kapel (R-004, R-009, R-013, R-015, R-057, R-095). |
| `crates/kapel-sessions/src/note.rs` | Session notes: how a session rule tells the program what to journal (R-006, R-015). |
| `crates/kapel-sessions/src/oldestopen.rs` | The requests of one session that no answer has closed yet, read from the journal (R-006). |
| `crates/kapel-sessions/src/openrequest.rs` | Open requests of sessions, left unanswered by their rule, and the owner's answer to one (R-139, R-006). |
| `crates/kapel-sessions/src/outside.rs` | Sessions started outside Kapel: listed apart and never taken over (R-009). |
| `crates/kapel-sessions/src/overview.rs` | The session overview: one row for every session, with its state group (R-139). |
| `crates/kapel-sessions/src/params.rs` | Session parameters: effort, permissions, role variant, system reference (R-013). |
| `crates/kapel-sessions/src/plantools.rs` | Kapel's plan, task and result tools of a session: it reads its plan and task and claims a result (R-005, R-015). |
| `crates/kapel-sessions/src/pushguard.rs` | Push guard: reads from a command whether a git push in it may write the main branch (R-077). |
| `crates/kapel-sessions/src/record.rs` | Session record: parameters, creation and resume by number (R-004, R-013). |
| `crates/kapel-sessions/src/registry.rs` | Session registry folded from journal events: creation and listing, state survives a restart (R-003, R-004). |
| `crates/kapel-sessions/src/rolemodel.rs` | Role models as a setting with a history of changes (R-013). |
| `crates/kapel-sessions/src/runcap.rs` | Cap of line runs of a sub-center: counts starts and refuses past the cap (R-016). |
| `crates/kapel-sessions/src/scope.rs` | Sub-center scopes: items and path areas of two sub-centers never overlap (R-016). |
| `crates/kapel-sessions/src/sourcetools.rs` | The narrow code-reading tools of a session over any file source (R-093). |
| `crates/kapel-sessions/src/start.rs` | Worker start checks with a journalled refusal; executor start with its starting prompt (R-095, R-015, R-005, R-016). |
| `crates/kapel-sessions/src/startcenter.rs` | Center start: the center session of the product only reads and decides, with no write root (R-014, R-006, R-005). |
| `crates/kapel-sessions/src/startflags.rs` | Start flags that carry the project's system into a session (R-005, R-002). |
| `crates/kapel-sessions/src/startowner.rs` | Owner start: a center, executor or reviewer session the owner creates, with no unit (R-004). |
| `crates/kapel-sessions/src/startreview.rs` | Reviewer start: the review task and the range under review are the starting prompt (R-005, R-057, R-058). |
| `crates/kapel-sessions/src/startset.rs` | Session start set: a session receives the project's system and nothing else (R-005). |
| `crates/kapel-sessions/src/startsub.rs` | Sub-center start: a guarded session started by the center's session, with absolute write roots (R-016). |
| `crates/kapel-sessions/src/startsystem.rs` | System author start: a center session that writes a system, only inside its own folder (R-011, R-014, R-006). |
| `crates/kapel-sessions/src/state.rs` | Session states, triggers and the pure transition function (R-004, R-006). |
| `crates/kapel-sessions/src/stategroup.rs` | The overview group of a session: needs the owner, working, waiting, finished (R-139). |
| `crates/kapel-sessions/src/stream.rs` | Map the session stream into journal events (R-007); no text and no tool input values are copied. |
| `crates/kapel-sessions/src/toolserver.rs` | Kapel's tool server: answers one JSON-RPC message of a session from its tool sets (R-005, R-015). |
| `crates/kapel-sessions/src/wake.rs` | Decision for a waiting session: wake before the cache expires, or end and start fresh (R-091). |
| `crates/kapel-sessions/src/workerinput.rs` | Worker start input: an executor or reviewer gets the task and not the owner's conversation (R-005). |
| `crates/kapel-sessions/src/workrules.rs` | Built-in permission rules of executor, reviewer, center and system author sessions (R-006, R-057, R-088). |
| `crates/kapel-sessions/src/workway.rs` | Way of work chosen per model: how prepare tasks are cut and how big a unit may be (R-013). |
| `crates/kapel-sessions/src/writeguard.rs` | Write guard: a sub-center writes only inside its worktrees (R-016). |
| `crates/kapel-system/src/archive.rs` | Archiving a system, refused while a project outside the archive is built by it (R-136). |
| `crates/kapel-system/src/authored.rs` | The edit steps that turn a stored system into a rewritten one (R-011, R-136). |
| `crates/kapel-system/src/change.rs` | Changing one system without changing the others, with a journal record per change (R-012). |
| `crates/kapel-system/src/connection.rs` | Connections: one harness with one login on one device, and the list of them (R-140). |
| `crates/kapel-system/src/content.rs` | Harness-neutral content of a system: parts, hooks and the moments they run at. |
| `crates/kapel-system/src/copy.rs` | Copying a system into a new one that names its origin (R-136, R-088). |
| `crates/kapel-system/src/counterbody.rs` | The TOML body of a system counter part: what it counts, over which window, and what follows (R-090). |
| `crates/kapel-system/src/edit.rs` | Edits of one system's parts: a pure change that returns a validated copy (R-012, R-084). |
| `crates/kapel-system/src/envlink.rs` | Connected environments and their history, folded from the journal (R-138). |
| `crates/kapel-system/src/envuse.rs` | What refuses the disconnect of an environment: open sessions and roles that use it (R-138). |
| `crates/kapel-system/src/feed/claude_code.rs` | Feeding a system into Claude Code: its text and hook registrations (R-130, R-132). |
| `crates/kapel-system/src/feed/mod.rs` | The feeding layer: the only part of a system's handling that differs between harnesses (R-132). |
| `crates/kapel-system/src/guard.rs` | Changing and adding the guards and checks of one system under the class rules (R-012, R-088). |
| `crates/kapel-system/src/history.rs` | The package history of one system listed for display, one row per saved version (R-084). |
| `crates/kapel-system/src/hookrules.rs` | The class rules of a hook change, one check for live changes and replay (R-088). |
| `crates/kapel-system/src/lib.rs` | Kapel system: the harness-neutral parts a system consists of. |
| `crates/kapel-system/src/lifehistory.rs` | The history of one system's life read from the journal: creation, changes, copies, archive (R-136, R-084). |
| `crates/kapel-system/src/record.rs` | Author and journal record of a system change: a session writes systems, not Kapel (R-011, R-012). |
| `crates/kapel-system/src/replay.rs` | The store rebuilt from its journal events, refusing any broken one (R-012, R-099, R-136). |
| `crates/kapel-system/src/replayguard.rs` | The guard class rules checked again on a replayed system change (R-088). |
| `crates/kapel-system/src/restore.rs` | Returning the previous version of a system's package when the current one is reported broken (R-096). |
| `crates/kapel-system/src/shipped.rs` | The journal record of the default system that ships with Kapel, written by the program (R-155). |
| `crates/kapel-system/src/store.rs` | The system store: saves several systems by name, with every version and its writing session (R-011, R-012). |
| `crates/kapel-system/src/switch.rs` | Switching a guard or check of one system off or on as a recorded change (R-089, R-088). |
| `crates/kapel-system/src/system.rs` | A system: an environment package plus a plan template and the other parts, with validation (R-011, R-012, R-084). |
| `crates/kapel-system/src/view.rs` | The parts of a system listed for display, each with a description and a storage location (R-084). |
| `crates/kapel-tui/src/app.rs` | The state of the interface: what the pages read and change (R-120, R-121). |
| `crates/kapel-tui/src/cli.rs` | The command line of the interface: its arguments, then a printed shot or the terminal run (R-129). |
| `crates/kapel-tui/src/data/card.rs` | Data and actions of the project card (R-125, R-127). |
| `crates/kapel-tui/src/data/devices.rs` | Data and actions of the devices (R-125). |
| `crates/kapel-tui/src/data/harness.rs` | Data and actions of the harness (R-125). |
| `crates/kapel-tui/src/data/journal.rs` | The journal of a project: the events of all its units (R-104, R-107). |
| `crates/kapel-tui/src/data/mod.rs` | What the pages read and send, one trait per area (R-125). |
| `crates/kapel-tui/src/data/newproject.rs` | Data and actions of the new project steps (R-125). |
| `crates/kapel-tui/src/data/norms.rs` | Data of the Norms page: the declared settings of a project by group (R-143, R-144). |
| `crates/kapel-tui/src/data/notices.rs` | Data and actions of the Notifications window (R-124). |
| `crates/kapel-tui/src/data/processes.rs` | Data and actions of the Processes page (R-125). |
| `crates/kapel-tui/src/data/processes/attempt.rs` | The attempt of a unit: its steps, runs and tests (R-104, R-125). |
| `crates/kapel-tui/src/data/processes/journal.rs` | The journal of a unit: its events in journal order (R-098, R-125). |
| `crates/kapel-tui/src/data/processes/run.rs` | The details of one run: where it stands and its tests (R-104, R-125). |
| `crates/kapel-tui/src/data/projects.rs` | Data and actions of the list of projects (R-125). |
| `crates/kapel-tui/src/data/sessions.rs` | Data and actions of the Sessions page (R-125). |
| `crates/kapel-tui/src/data/settings.rs` | Data of the interface settings: each setting with its value and choices (R-120, R-125). |
| `crates/kapel-tui/src/data/systems.rs` | Data and actions of the Systems page (R-125). |
| `crates/kapel-tui/src/data/work.rs` | Data and actions of the work area (R-125). |
| `crates/kapel-tui/src/draw/body.rs` | Body of a window: the rows of its page (R-121). |
| `crates/kapel-tui/src/draw/hit.rs` | What a click on a drawn place means (R-121). |
| `crates/kapel-tui/src/draw/mod.rs` | Drawing of the interface: what the screens share (R-129). |
| `crates/kapel-tui/src/draw/modal.rs` | A window: frame and tab row around its body (R-121, R-129). |
| `crates/kapel-tui/src/draw/rows.rs` | The row model of the tables and lists of the windows, with the search over rows (R-122). |
| `crates/kapel-tui/src/draw/table.rs` | Table rows of the windows, with the state column at the right edge (R-122). |
| `crates/kapel-tui/src/draw/view.rs` | The view model of a window page and the fitting of its table columns (R-122, R-129). |
| `crates/kapel-tui/src/draw/widgets.rs` | Small drawing helpers shared by the screens: text fitting, clipped writes and key hints (R-121). |
| `crates/kapel-tui/src/draw/window.rs` | Window rectangle and frame (R-121, R-129). |
| `crates/kapel-tui/src/keys.rs` | Keys of the interface: the global ones and those of the open window (R-121). |
| `crates/kapel-tui/src/layout.rs` | The Russian keyboard layout: its letters read as the Latin characters of the same keys (R-128). |
| `crates/kapel-tui/src/lib.rs` | Crate kapel-tui: the terminal interface of Kapel (R-120). |
| `crates/kapel-tui/src/linkcache.rs` | A link that keeps the answer of each query for a moment, so that one frame asks the core only once (R-129). |
| `crates/kapel-tui/src/live.rs` | The live source of the pages: reads and acts over the client link (R-125). |
| `crates/kapel-tui/src/live/card.rs` | The live project card: the structure and information of a project and the choice of its system (R-127). |
| `crates/kapel-tui/src/live/card/coverage.rs` | The mapping of the coverage page of the link to the project card (R-148, R-149). |
| `crates/kapel-tui/src/live/card/environment.rs` | The mapping of the environment section of the link to the project card (R-107, R-084). |
| `crates/kapel-tui/src/live/card/journal.rs` | The mapping of the journal page of the link to the journal of a project (R-104, R-107). |
| `crates/kapel-tui/src/live/card/limits.rs` | The mapping of the numeric settings of the link to the project card (R-106). |
| `crates/kapel-tui/src/live/card/links.rs` | The choice of the connections of a project and its primary one on the link (R-140). |
| `crates/kapel-tui/src/live/card/merge.rs` | The mapping of the merge section of the link to the project card (R-107). |
| `crates/kapel-tui/src/live/card/metrics.rs` | The mapping of the metrics page of the link to the project card (R-105, R-107). |
| `crates/kapel-tui/src/live/card/ownerwork.rs` | The owner's acts on a work of the structure page: withdraw a unit, add a remark (R-047, R-033). |
| `crates/kapel-tui/src/live/card/versions.rs` | The mapping of the versions page of the link to the project card (R-080, R-081). |
| `crates/kapel-tui/src/live/devices.rs` | The live devices and Processes page: the devices and machines of the link, its jobs and their journal (R-120). |
| `crates/kapel-tui/src/live/devices/attempt.rs` | The mapping of the Attempt page of the link to the attempt of a unit (R-104, R-125). |
| `crates/kapel-tui/src/live/devices/journal.rs` | The mapping of the journal page of the link to the journal of a unit (R-098, R-125). |
| `crates/kapel-tui/src/live/devices/run.rs` | The mapping of the Run page of the link to the details of a run (R-104, R-125). |
| `crates/kapel-tui/src/live/marks.rs` | Marks of a multi-answer question and the taking of an answer to the open question (R-124, R-139). |
| `crates/kapel-tui/src/live/newproject.rs` | The live new project steps: the folders of a device and the creation of folders and projects (R-142). |
| `crates/kapel-tui/src/live/norms.rs` | The live Norms page: the declared settings of the link and the owner's change of one (R-143, R-144, R-125). |
| `crates/kapel-tui/src/live/notices.rs` | The live Notifications window: the items of the link as items of the window (R-124). |
| `crates/kapel-tui/src/live/other.rs` | The live connections and systems: the harness links and the systems of the client link (R-136, R-137). |
| `crates/kapel-tui/src/live/sessions.rs` | The live Sessions page: the sessions of the link as session rows (R-126). |
| `crates/kapel-tui/src/live/settings.rs` | The live interface settings: the rows of the link and the owner's change of one (R-125). |
| `crates/kapel-tui/src/live/systemset.rs` | The live settings of a system: the model of a role and the usage action (R-013, R-039, R-106). |
| `crates/kapel-tui/src/live/work.rs` | The live work area: the conversation with a session and the message sent to it (R-125). |
| `crates/kapel-tui/src/mouse.rs` | The mouse: a click on a drawn place and the wheel (R-121, R-123). |
| `crates/kapel-tui/src/nocore.rs` | The interface without a running core: it retries the connection and offers to start the core (R-125, R-129). |
| `crates/kapel-tui/src/pages/addexisting.rs` | The form that adds a project a folder already holds: folder, device, connection, system (R-142). |
| `crates/kapel-tui/src/pages/attempt.rs` | The page of the attempt of a unit below a work: steps, selectable runs and tests (R-104). |
| `crates/kapel-tui/src/pages/card.rs` | Project card: the page dispatches by tab to one module per tab (R-127). |
| `crates/kapel-tui/src/pages/card/info.rs` | The Information tab of the project card: folders, repository, connections, use, totals and environment (R-127). |
| `crates/kapel-tui/src/pages/card/jobs.rs` | The Jobs tab of the project card: active and queued jobs, then the journal of done and failed ones (R-127). |
| `crates/kapel-tui/src/pages/card/journal.rs` | The Journal tab of the project card: all events of the project, newest first (R-104, R-107). |
| `crates/kapel-tui/src/pages/card/linkpick.rs` | The connection picker of a project: all connections with a mark on the project's own, toggle and primary (R-140). |
| `crates/kapel-tui/src/pages/card/sessions.rs` | The Sessions tab of the project card: the live tree of the project's sessions and the journal (R-126, R-127). |
| `crates/kapel-tui/src/pages/card/settings.rs` | The Settings tab of the project card: the project system and the connections with their settings (R-127). |
| `crates/kapel-tui/src/pages/card/state.rs` | The State tab of the project card: sessions by state, token use by model and the project block (R-127). |
| `crates/kapel-tui/src/pages/card/structure.rs` | The Structure tab of the project card: the tree of parts and works, then the journal of finished works (R-127). |
| `crates/kapel-tui/src/pages/connect.rs` | Connect page: the page dispatches by tab to devices and harnesses (R-120). |
| `crates/kapel-tui/src/pages/connect/devices.rs` | The Devices tab of the connect page: the devices and the row to connect one (R-120, R-122). |
| `crates/kapel-tui/src/pages/connect/harnesses.rs` | The IDE tab of the connect page: the harness connections and the row to add one (R-120, R-122). |
| `crates/kapel-tui/src/pages/connect/records.rs` | The Records tab of the connect page: the connection records of each project, the primary one marked (R-140). |
| `crates/kapel-tui/src/pages/device.rs` | The device page: the details of a device and the jobs on it (R-120, R-122). |
| `crates/kapel-tui/src/pages/device_new.rs` | The new device form and the check of the device it describes (R-125). |
| `crates/kapel-tui/src/pages/folders.rs` | The folder browser of the new project: the folders of the target device (R-142). |
| `crates/kapel-tui/src/pages/harness.rs` | The harness page: the details of a connection and the capabilities checked at connect (R-125). |
| `crates/kapel-tui/src/pages/harness_new.rs` | The new connection page: the harnesses with their account counts; Enter adds an account (R-125). |
| `crates/kapel-tui/src/pages/mod.rs` | The page and window types of the interface (R-120, R-129). |
| `crates/kapel-tui/src/pages/new_session.rs` | The new session panel: what a session starts with, or the number of one to continue (R-004). |
| `crates/kapel-tui/src/pages/newproject.rs` | The new project form: the draft of its steps and their view (R-142). |
| `crates/kapel-tui/src/pages/norms.rs` | The Norms page of a project: its setting groups, opened in place, and the norms with their marks (R-143, R-144). |
| `crates/kapel-tui/src/pages/notices.rs` | The Notifications window: every item that waits for the owner, answered in place (R-124). |
| `crates/kapel-tui/src/pages/pick.rs` | The pickers of additional connections and devices of a new project (R-142). |
| `crates/kapel-tui/src/pages/processes.rs` | The processes page: the machines with their load, the live jobs and merges, the journal (R-120). |
| `crates/kapel-tui/src/pages/processes/run.rs` | The lines under a job opened in place: where its run stands and its tests (R-104, R-129). |
| `crates/kapel-tui/src/pages/projects.rs` | The projects page: the list of projects with search and filter (R-120, R-122). |
| `crates/kapel-tui/src/pages/quit.rs` | The quit window: closing the interface takes two presses of Enter (R-124). |
| `crates/kapel-tui/src/pages/run.rs` | The page of one run below a job: unit, attempt, device, state and the tests (R-104). |
| `crates/kapel-tui/src/pages/sessions.rs` | The sessions page: live sessions by project, system and outside ones, the journal, a peek (R-124, R-126). |
| `crates/kapel-tui/src/pages/settings.rs` | The settings page: the look section, then the settings of the source (R-120, R-121, R-125). |
| `crates/kapel-tui/src/pages/stallline.rs` | The line that tells why nothing moves, for the home screen and the Notifications page (R-124). |
| `crates/kapel-tui/src/pages/switch.rs` | The session picker: live sessions by project tree, then system and outside ones (R-123). |
| `crates/kapel-tui/src/pages/system.rs` | The system page: parts, history and sessions of a system; its change, copy and archive (R-120, R-122). |
| `crates/kapel-tui/src/pages/system_picker.rs` | The system picker of a project: the systems with their descriptions, the chosen one marked (R-127). |
| `crates/kapel-tui/src/pages/systems.rs` | The systems page: the list of systems with the projects using each, search and a new one (R-120, R-122). |
| `crates/kapel-tui/src/pages/work.rs` | The page of one work: title, state, section path, owner's word, attempt and journal; removal, postponing, the word, remarks and violation reports (R-127, R-087). |
| `crates/kapel-tui/src/pages/work/attempt.rs` | The lines under the fields of a work: its current attempt with steps, runs and tests (R-104, R-127). |
| `crates/kapel-tui/src/pages/work/finished.rs` | The page of a finished work: title, state, finish date, merge commit, full run, attempt and journal (R-050, R-127). |
| `crates/kapel-tui/src/pages/work/journal.rs` | The lines under the attempt of a work: the journal of its unit, newest first (R-098, R-104, R-122). |
| `crates/kapel-tui/src/run.rs` | The terminal run loop: sets the terminal up, feeds its events to the app and restores it (R-129). |
| `crates/kapel-tui/src/sample/card.rs` | Sample data of the project card. |
| `crates/kapel-tui/src/sample/cardinfo.rs` | Sample information of the project card: folders, tokens, links and systems. |
| `crates/kapel-tui/src/sample/devices.rs` | Sample data of the devices. |
| `crates/kapel-tui/src/sample/harness.rs` | Sample data of the harness. |
| `crates/kapel-tui/src/sample/mod.rs` | Sample data: stand-in content for every area. |
| `crates/kapel-tui/src/sample/newproject.rs` | Sample data of the new project steps. |
| `crates/kapel-tui/src/sample/norms.rs` | Sample data of the Norms page. |
| `crates/kapel-tui/src/sample/notices.rs` | Sample data of the Notifications window. |
| `crates/kapel-tui/src/sample/processes.rs` | Sample data of the Processes page. |
| `crates/kapel-tui/src/sample/projects.rs` | Sample data of the list of projects. |
| `crates/kapel-tui/src/sample/sessions.rs` | Sample data of the Sessions page. |
| `crates/kapel-tui/src/sample/settings.rs` | Sample data of the interface settings. |
| `crates/kapel-tui/src/sample/systems.rs` | Sample data of the Systems page. |
| `crates/kapel-tui/src/sample/work.rs` | Sample data of the work area. |
| `crates/kapel-tui/src/screen/conversation.rs` | The work area: session line, conversation and the line of background work (R-125, R-129). |
| `crates/kapel-tui/src/screen/footer.rs` | The footer hints: the keys that work in the current place (R-121). |
| `crates/kapel-tui/src/screen/help.rs` | The help window: the keys of the interface, over everything until any key (R-121). |
| `crates/kapel-tui/src/screen/home.rs` | The home screen: a centred box with the menu, and a tip line (R-120). |
| `crates/kapel-tui/src/screen/input.rs` | Keys of the screen when no window is open: the home menu and the input line (R-121, R-125). |
| `crates/kapel-tui/src/screen/inputbox.rs` | The input box: the typed text, with model, effort, connection, role and permissions on its lower border (R-125). |
| `crates/kapel-tui/src/screen/mod.rs` | The screen: the home screen or the work area, the footer, the windows and help (R-120, R-129). |
| `crates/kapel-tui/src/screen/slash.rs` | The command list above the input: the commands, their matching, keys, run and drawing (R-120, R-121). |
| `crates/kapel-tui/src/screen/top.rs` | The top line: the place of the session, notifications, context and the menu (R-123). |
| `crates/kapel-tui/src/shot.rs` | Headless rendering and input helpers for tests and shots (R-121, R-123). |
| `crates/kapel-tui/src/shotlist.rs` | The shot list of the template: every screen and window, reached over the sample source (R-120, R-121). |
| `crates/kapel-tui/src/source.rs` | The data source of the pages: all area traits in one, and the offline source (R-125). |
| `crates/kapel-tui/src/text.rs` | Visible texts of the interface, read from `locales/tui/<area>.<lang>.toml`. |
| `crates/kapel-tui/src/theme.rs` | Palettes and background colours of the interface, with the styles built from them. |
| `crates/kapel-tui/src/tree.rs` | The sessions of a project as a tree (R-126). |
| `crates/kapel-winsandbox/src/attrs.rs` | The standard handles of a new process and the attribute list that names what it inherits and its job (R-077, R-133). |
| `crates/kapel-winsandbox/src/cmdline.rs` | The command line and the environment block of a Windows process, built in plain Rust on every system (R-077, R-133). |
| `crates/kapel-winsandbox/src/desktop.rs` | The private desktop of a step: a new desktop with its own access list, closed on drop (R-077, R-133). |
| `crates/kapel-winsandbox/src/job.rs` | The Job Object of a step: closing it kills every process in it, and no process can break away (R-077, R-133). |
| `crates/kapel-winsandbox/src/lib.rs` | Crate kapel-winsandbox: the one place of the workspace that calls Win32; a stub on other systems (R-077, R-133). |
| `crates/kapel-winsandbox/src/logon.rs` | The start of a runner as another local user without a window, and the handle to wait for it (R-077, R-133). |
| `crates/kapel-winsandbox/src/secret.rs` | The password of the sandbox account: decrypted by Windows data protection, held only in memory (R-077, R-133). |
| `crates/kapel-winsandbox/src/sid.rs` | Windows security identifiers: owned, made from text or read from the process token, and written back as text. |
| `crates/kapel-winsandbox/src/spawn.rs` | The start of a process under a restricted token in a job, and the wait for its end (R-077, R-133). |
| `crates/kapel-winsandbox/src/token.rs` | The write-restricted token of a step: made from the token of this process, with its own default DACL (R-077, R-133). |
| `crates/kapel-wire/src/active.rs` | Active lines, runs and merges with the session that started each (R-016). |
| `crates/kapel-wire/src/base.rs` | The shared event builder for all wiring modules. |
| `crates/kapel-wire/src/batchstart.rs` | Starting one reviewer for a group of handed-in small units (R-057). |
| `crates/kapel-wire/src/buildloop.rs` | Build loop: one step answers give-out and line start, gate and review result, rework, merge outcome, full run (R-091). |
| `crates/kapel-wire/src/buildloop_faults.rs` | Tests: a journal write that fails part way through a build loop step leaves only whole batches (R-091, R-099). |
| `crates/kapel-wire/src/caseorder.rs` | The order in which the open cases get their center calls: no kind starves another (R-014, R-111). |
| `crates/kapel-wire/src/centeracts.rs` | The leading lines of a center answer by which the center acts on the project (R-087, R-089, R-144, R-155). |
| `crates/kapel-wire/src/centeranswer.rs` | The final text of a center session, parsed into its decision (R-043). |
| `crates/kapel-wire/src/centerapply.rs` | The center's decision on a case, or its give-up, written to the journal (R-119, R-091, R-099). |
| `crates/kapel-wire/src/centerask.rs` | The center asks the owner about a unit: the decision, the inbox item and the wait (R-018, R-019, R-017). |
| `crates/kapel-wire/src/centerbreaker.rs` | Circuit breaker of center calls of a project: too many calls in a short time trip it. |
| `crates/kapel-wire/src/centercase.rs` | The units that wait for the center, read from the journal (R-014, R-091, R-119). |
| `crates/kapel-wire/src/centercompose.rs` | The center's composition of the units of a plan item, carried out in the journal (R-014, R-031). |
| `crates/kapel-wire/src/centercutapply.rs` | The center's cut of a unit into finer ones, carried out in the journal (R-035, R-043, R-048, R-031). |
| `crates/kapel-wire/src/centerfacts.rs` | The task text of a center session: the preamble, the case, its unit, what the journal says and the answer format (R-091). |
| `crates/kapel-wire/src/centergap.rs` | The GAP, RESEARCH, END_WAVE, SETTING, NOT_HELPED and VIOLATION lines of a center answer; rule gaps become plan items in the journal (R-014, R-016). |
| `crates/kapel-wire/src/centerhandover.rs` | The checks before a next central session of a project starts (R-141). |
| `crates/kapel-wire/src/centerheld.rs` | The owner's item for a held case that the center gave up three times (R-014, R-017). |
| `crates/kapel-wire/src/centerplan.rs` | The plan with the center's cuts and the journalled items and edit units: a view from the journal (R-031, R-051). |
| `crates/kapel-wire/src/centerreach_tests.rs` | Tests: a stuck unit, a question, an owner answer and a remark item reach the central session (R-014, R-141, R-046). |
| `crates/kapel-wire/src/centerreply.rs` | What follows the center's answer: apply the decision, ask again once, or give up (R-043, R-091). |
| `crates/kapel-wire/src/centerreports.rs` | What a new center session is told: the unread sub-center reports and what each sub-center leads (R-016). |
| `crates/kapel-wire/src/centerrotation_tests.rs` | Test of the central session hand-over when a connection reaches its limit (R-141). |
| `crates/kapel-wire/src/centersafety.rs` | The center's composition of a safety net: the plan item of a held hot spot and its units (R-111, R-014). |
| `crates/kapel-wire/src/centerstale.rs` | An open center question whose named plan item or unit has since finished is withdrawn. |
| `crates/kapel-wire/src/centerturn.rs` | Whose turn the central session is: keep it, start the next one on a free connection, or wait (R-141). |
| `crates/kapel-wire/src/centerwait.rs` | The center makes a unit wait for other units: the decision and its plan change (R-031). |
| `crates/kapel-wire/src/centerwithdraw.rs` | The center withdraws a unit; an item with the owner's view needs the owner's word (R-045, R-047, R-044). |
| `crates/kapel-wire/src/checkcmd.rs` | Decides whether a unit's check is a command the core can start (R-058, R-051). |
| `crates/kapel-wire/src/codegate.rs` | The weakened-test and weakened-type checks of a unit as gate steps and journal records (R-052, R-054). |
| `crates/kapel-wire/src/confirmgate.rs` | An added existing project gets no unit and no compose before the owner confirms its view (R-111, R-114). |
| `crates/kapel-wire/src/connectionchoice.rs` | The owner's model and effort of a connection, recorded and folded (R-013, R-140). |
| `crates/kapel-wire/src/connectionlife.rs` | Connections and the connections of a project, recorded in the journal (R-140, R-099). |
| `crates/kapel-wire/src/connlimit.rs` | Which connections are out of their limit now, read from the journal (R-141, R-039). |
| `crates/kapel-wire/src/counter.rs` | Wiring of the usage counter to the journal. |
| `crates/kapel-wire/src/counteract.rs` | What the unit counter asks after a failure, recorded by the program (R-048, R-059, R-119). |
| `crates/kapel-wire/src/creationstart.rs` | The creation session of a new project starts in the primary folder on the primary connection (R-142, R-140). |
| `crates/kapel-wire/src/declaredfacts.rs` | The recorded facts of a project that the defaults of declared settings depend on (R-144). |
| `crates/kapel-wire/src/declaredhistory.rs` | The history of one declared setting of a project at the system and project levels (R-144, R-106). |
| `crates/kapel-wire/src/declaredlog.rs` | Project overrides of declared settings, journaled with their level and folded back (R-144, R-106). |
| `crates/kapel-wire/src/declaredvalue.rs` | The declared settings of a project's current system with their effective values (R-144). |
| `crates/kapel-wire/src/depaccept.rs` | The too new dependency versions the owner accepted for a project, folded from the journal (R-110). |
| `crates/kapel-wire/src/device.rs` | Device pool rebuilt from journal events. |
| `crates/kapel-wire/src/deviceplaces.rs` | The owner's setting of how many runs a device is shown to have room for (R-120, R-099). |
| `crates/kapel-wire/src/deviceroom.rs` | Whether the journal shows that a device has room for a unit's run (R-064, R-067, R-115, R-120). |
| `crates/kapel-wire/src/devicewithdraw.rs` | The owner's withdrawal of a device is journaled and applied (R-137, R-099, R-124). |
| `crates/kapel-wire/src/diffcheck.rs` | The gate counts the added code lines of a unified diff, checks size and formatting, and keeps its facts against the report (R-035, R-058, R-099). |
| `crates/kapel-wire/src/duplicate.rs` | Duplicate plan items: the center marks one, and the program merges the two by the mark (R-032). |
| `crates/kapel-wire/src/editfork.rs` | The center's mark on a proposed edit; the program applies the small-edit fork to it (R-051). |
| `crates/kapel-wire/src/envjournal.rs` | Disconnect of an environment with its holders read from the journal (R-138, R-134, R-130, R-099). |
| `crates/kapel-wire/src/envlife.rs` | Connect and disconnect of an environment, written to the journal (R-138, R-130, R-099). |
| `crates/kapel-wire/src/envsessions.rs` | Open sessions of the journal, as holders of an environment (R-138, R-130). |
| `crates/kapel-wire/src/failure.rs` | Wiring of failure records to the journal. |
| `crates/kapel-wire/src/findingask.rs` | Finds an earlier owner question about the same finding of a system check (P-126, R-111). |
| `crates/kapel-wire/src/findings.rs` | A reviewer's non-blocking findings become edit proposals of their own, never part of a unit's task (R-051). |
| `crates/kapel-wire/src/fixplan.rs` | The plan with the fix units of rolled-back units added: a view of the plan from the journal (R-079, R-041). |
| `crates/kapel-wire/src/freshrun.rs` | A newer program build gives a unit stopped by a start refusal one fresh run (R-014, R-091). |
| `crates/kapel-wire/src/freshtree.rs` | The checked tree on disk, with its code map rebuilt by kapel-code (R-076). |
| `crates/kapel-wire/src/fullrun.rs` | Snapshots of the main branch and the results of full runs in the journal (R-078, R-049, R-079, R-099). |
| `crates/kapel-wire/src/gated.rs` | Build loop: how a run ends: a gate result with the review verdict, red diff checks, no hand-in or an unclear view (R-050, R-133, R-058, R-015, R-019). |
| `crates/kapel-wire/src/gatefp.rs` | The environment key of a gate result: the package version plus the content of the system's checks (R-055, R-135). |
| `crates/kapel-wire/src/gatepath.rs` | The gate path of a unit: it settles on the systems mark and the code, size and format checks of its real diff (R-035, R-050, R-052, R-054, R-133). |
| `crates/kapel-wire/src/gateresult.rs` | Gate result and review verdict are recorded in the journal (R-050, R-055, R-057, R-099). |
| `crates/kapel-wire/src/giveout.rs` | Give-out of the next unit: usage threshold, give-out check, then the unit runs (R-091, R-039, R-016). |
| `crates/kapel-wire/src/guardcrash.rs` | A crashed check is recorded and its system package returns to the previous version (R-096, R-117). |
| `crates/kapel-wire/src/handin.rs` | An executor's hand-in of its result: checked against the unit its session was given, then recorded (R-015). |
| `crates/kapel-wire/src/handovertext.rs` | The hand-over text of the next central session, built from the journal (R-141). |
| `crates/kapel-wire/src/helpwire.rs` | Check triggers and "did not help" marks in the journal; no inbox item is made (R-089, R-097). |
| `crates/kapel-wire/src/idleunits.rs` | Units in a working status with no journal event of their own for longer than the threshold (R-119, R-106). |
| `crates/kapel-wire/src/inbox.rs` | Inbox items and their answers recorded in the journal. |
| `crates/kapel-wire/src/itemoutcome.rs` | The outcome of a plan item at the end of a wave is checked and recorded (R-043, R-044, R-045). |
| `crates/kapel-wire/src/itemstatus.rs` | Statuses of plan items, computed from their outcomes and unit statuses, recorded on change (R-040). |
| `crates/kapel-wire/src/keeperwire.rs` | A rule violated twice reaches its counter and is offered to the rules keeper (R-090, R-094). |
| `crates/kapel-wire/src/knownredlog.rs` | Known red and known findings of an existing project, recorded in the journal and replayed (R-112). |
| `crates/kapel-wire/src/lib.rs` | Wiring: connects the module libraries to the journal and to each other (R-099, R-100). |
| `crates/kapel-wire/src/lifecycle_system_tests.rs` | Tests: the system of a project and the life cycle of a system, end to end on a real journal (R-135, R-136). |
| `crates/kapel-wire/src/lifecycle_tests.rs` | Tests: an archived project is stopped but stays readable, and works again after the return (R-134). |
| `crates/kapel-wire/src/linecount.rs` | Which added lines of a file are code, by its language: blank and comment-only lines are not (R-035). |
| `crates/kapel-wire/src/linestart.rs` | Starting the line of a given-out unit: executor session and run events (R-091, R-016). |
| `crates/kapel-wire/src/merge.rs` | Merge outcomes recorded in the journal. |
| `crates/kapel-wire/src/mergeadmit.rs` | Admission to the main branch goes through the fresh map check, and a map refusal is recorded (R-076). |
| `crates/kapel-wire/src/mergeapply.rs` | A merge outcome moves the merged units to Merged and the failed one to RolledBack (R-041, R-075, R-099). |
| `crates/kapel-wire/src/mergerun.rs` | Merge run: the merge of the unit branch in a merge folder at main's tip (R-041, R-076, R-077). |
| `crates/kapel-wire/src/mergetestmap.rs` | Test fake of a checked tree whose code map is fresh, shared by the merge tests (R-076). |
| `crates/kapel-wire/src/mergewindow.rs` | The size of the merge check window, folded from the journal (R-074, R-106). |
| `crates/kapel-wire/src/metricsreport.rs` | Metrics report core: twelve journal metrics computed with the kapel-metrics functions (R-105). |
| `crates/kapel-wire/src/newprojectrecord.rs` | A finished new-project draft recorded in one batch, for now only its registration by the owner (R-142). |
| `crates/kapel-wire/src/outcomeview.rs` | What item outcomes change: titles, restored removed items, and the items held back from give-out (R-043, R-044). |
| `crates/kapel-wire/src/outlinecheck.rs` | Records whether the plan is detailed for the near wave only and gives the findings as text (R-034). |
| `crates/kapel-wire/src/owneritems.rs` | Plan items the program adds from the owner's input, recorded as plan changes and read back (R-033, R-081, R-031). |
| `crates/kapel-wire/src/ownerviolation.rs` | A violation of a text rule that the owner reports is recorded like the center's (R-087). |
| `crates/kapel-wire/src/pick.rs` | Build loop: enters plan units in the list and gives out the next ready one (R-091, R-039). |
| `crates/kapel-wire/src/plan.rs` | Plan changes recorded in the journal with the center as author (R-014, R-099, R-105). |
| `crates/kapel-wire/src/planintake.rs` | Plan intake: an item without a known parent is rejected with a record (R-032). |
| `crates/kapel-wire/src/planjournal.rs` | Changes of the plan file recorded in the journal as program events (R-098). |
| `crates/kapel-wire/src/planrebuild.rs` | The plan file rebuilt from the journal's records of its changes (R-031). |
| `crates/kapel-wire/src/planview.rs` | The plan the served loop builds from: the journal's cuts, outcomes and duplicate marks, then the intake (R-031, R-032). |
| `crates/kapel-wire/src/projectflag.rs` | Reads one boolean key of the project file as it stands at a base commit (R-157). |
| `crates/kapel-wire/src/projectlife.rs` | A project's switch of system, archive and return, recorded in the journal (R-134, R-135, R-099). |
| `crates/kapel-wire/src/quarantinelog.rs` | Test outcomes and quarantine of unstable tests, journaled and replayed (R-150). |
| `crates/kapel-wire/src/reconcile.rs` | The gate keeps the program's facts against the agent's report and records each mismatch (R-058). |
| `crates/kapel-wire/src/refusals.rs` | Journal record of a unit rejected by the give-out check, with the conditions named (R-037). |
| `crates/kapel-wire/src/release.rs` | A version moving to stable is recorded in the journal (R-042). |
| `crates/kapel-wire/src/releasekeepwire.rs` | Whether a release keeps the files of its release checks (setting release_files), and the journal record of what it kept (R-152). |
| `crates/kapel-wire/src/releaserun.rs` | The release checks of a project's system run in the commit of a released version, and the files they name are kept (R-145, R-152). |
| `crates/kapel-wire/src/reportcase.rs` | The oldest report the center has not read, the task made of it and the record that it was read (R-016, R-091). |
| `crates/kapel-wire/src/reqtopics.rs` | The topics of the project's system that the requirements text does not cover yet (R-148). |
| `crates/kapel-wire/src/reqtrace.rs` | The table of requirements to the tests of a project's main branch, by the marks of its system (R-149). |
| `crates/kapel-wire/src/reqwording.rs` | The wording lists of the project's system chosen by the requirements language and the stack (R-146). |
| `crates/kapel-wire/src/research.rs` | Researches the center asks for: asked, started and reported (R-016). |
| `crates/kapel-wire/src/reviewcounter.rs` | The counter of the project's wave review loop, rebuilt from the journal (R-048). |
| `crates/kapel-wire/src/reviewfacts.rs` | The reviewer facts of a unit's commit, taken only from the journal, make the review verdict (R-057). |
| `crates/kapel-wire/src/rolemodel.rs` | Role model changes recorded in the journal, also per system (R-013, R-106). |
| `crates/kapel-wire/src/rollbackbranch.rs` | The revert branch of a rolled-back version: one commit on the main tip that takes the bad change back (R-082). |
| `crates/kapel-wire/src/rulegate.rs` | Which rules of an optional setting apply: only those whose setting is on (R-158, R-160). |
| `crates/kapel-wire/src/rulereport.rs` | A reviewer's violation lines become violation records and conversion items (R-087). |
| `crates/kapel-wire/src/rulescheck.rs` | The re-check of a stored rules core is journaled (R-085, R-106, R-099). |
| `crates/kapel-wire/src/rulesortlog.rs` | Journal of the sorting of old rules and of the removal of outdated ones (R-114, R-085). |
| `crates/kapel-wire/src/ruleunit.rs` | Tells units that turn a rule into a check from product units, so give-out takes them after product units (R-087). |
| `crates/kapel-wire/src/run.rs` | Wiring of run records to the journal. |
| `crates/kapel-wire/src/runestimate.rs` | Estimates the kind of a unit run from the past runs of the project (R-049). |
| `crates/kapel-wire/src/runevents.rs` | Run, merge and code map events that the metrics read (R-091). |
| `crates/kapel-wire/src/safetyheld.rs` | The spots a safety-net hold names in the journal, and the spots a done safety net covers (R-111). |
| `crates/kapel-wire/src/safetynet.rs` | Hot spots a unit touches that no safety-net test covers yet (R-111). |
| `crates/kapel-wire/src/scopequeue.rs` | The queue of sub-center scopes: which plan item the next sub-center gets (R-016). |
| `crates/kapel-wire/src/scripting.rs` | A repeated answer of the center becomes a plan item to script it (R-091, R-090). |
| `crates/kapel-wire/src/session.rs` | Wiring of the session list to the journal. |
| `crates/kapel-wire/src/sessionconn.rs` | The connection a session start runs on: chosen among the project's connections on its device (R-140). |
| `crates/kapel-wire/src/sessionexec.rs` | The loop's executor that starts sessions through the checks of `start_executor` (R-005, R-015, R-095). |
| `crates/kapel-wire/src/settingenv.rs` | Hands the values of a system's settings to its check scripts as environment exports (R-144, R-145). |
| `crates/kapel-wire/src/settingslog.rs` | Setting changes, lists included, are journaled and replayed (R-106). |
| `crates/kapel-wire/src/silence.rs` | Working sessions that went silent past the threshold of their project, read from the journal (R-101). |
| `crates/kapel-wire/src/sizegate.rs` | The size and formatting checks of a unit's real diff as gate steps, judged once per commit (R-035). |
| `crates/kapel-wire/src/skeletonchecks.rs` | The checks of the skeleton step of a project's current system (R-145, R-110). |
| `crates/kapel-wire/src/skeletongate.rs` | A new project gets no unit before its skeleton is ready (R-110, R-091). |
| `crates/kapel-wire/src/smallreview.rs` | Which small units may be reviewed in a batch, and whether a handed-in one waits (R-057). |
| `crates/kapel-wire/src/status.rs` | Plan status moves recorded in the journal. |
| `crates/kapel-wire/src/subcenter.rs` | What each sub-center of a center leads: the active items its session started (R-016). |
| `crates/kapel-wire/src/subcentercase.rs` | The cases a sub-center answers: which are its own, and what its answer does or escalates to the center (R-016). |
| `crates/kapel-wire/src/subcenterhandoff.rs` | What a sub-center starts with: the main center session it hangs under and its hand-over text (R-014, R-016). |
| `crates/kapel-wire/src/subcenterlines.rs` | Lines of a sub-center's item: the live sub-center a unit's line and its sessions are bound to, up to its cap (R-016). |
| `crates/kapel-wire/src/subcenterreport.rs` | The end of a sub-center: which live ones ended and why, their reports and the reports not yet read (R-016). |
| `crates/kapel-wire/src/subcenterstart.rs` | The loop's start of a sub-center: its scope is checked against the journalled ones and recorded (R-016). |
| `crates/kapel-wire/src/substop.rs` | Which sub-centers are running and which of them are at a safe point to stop (R-016, R-039). |
| `crates/kapel-wire/src/systemauthored.rs` | A system file written by a session is applied to the journal with that session as author (R-011, R-136). |
| `crates/kapel-wire/src/systemchecks.rs` | The checks of the system a unit works under, for the gate to run (R-135, R-084, R-053). |
| `crates/kapel-wire/src/systemcounters.rs` | The counters of a project's system are counted over its journal; a reached threshold is recorded (R-090). |
| `crates/kapel-wire/src/systemgate.rs` | Required systems of the gate from the project setting, each system's gate mark in the journal, and a unit settled by the mark over all required systems (R-133, R-055, R-106, R-050, R-058). |
| `crates/kapel-wire/src/systemgift.rs` | What the project's system gives a session at start: rules, hooks and subagent roles (R-005, R-006, R-011). |
| `crates/kapel-wire/src/systemlife.rs` | Live archive of a system and the history of its life, both from the journal (R-136, R-099). |
| `crates/kapel-wire/src/systemupdate.rs` | Brings a recorded default system to the shipped content, with history (R-155, R-012, R-021). |
| `crates/kapel-wire/src/systemwaits.rs` | A system change that needs the owner's word waits as a notification (R-088, R-021, R-017). |
| `crates/kapel-wire/src/systemword.rs` | A cited owner word must be an owner word record in the journal, used once (R-021, R-088). |
| `crates/kapel-wire/src/testdir.rs` | Test-only temp folder guard that removes the folder when dropped. |
| `crates/kapel-wire/src/unitclone.rs` | The unit folder of an agent: a local clone on the unit branch (R-015, R-077). |
| `crates/kapel-wire/src/unitcounter.rs` | The one failure counter of a unit across all gates, rebuilt from the journal with its settings (R-048, R-059, R-119). |
| `crates/kapel-wire/src/unitdiff.rs` | The real diff of a unit, read from git (R-052, R-054). |
| `crates/kapel-wire/src/unpinreplay.rs` | Journaled unpins are replayed onto a run list the caller built (R-137, R-099). |
| `crates/kapel-wire/src/usageaction.rs` | What a system does at the usage threshold, set by the owner and folded from the journal (R-039). |
| `crates/kapel-wire/src/usageguard.rs` | Wiring of the usage threshold decision to give-out and the journal (R-039). |
| `crates/kapel-wire/src/usagemeter.rs` | The used percent of a connection and of a project's connections, read from the journal (R-039, R-141). |
| `crates/kapel-wire/src/usagenotice.rs` | The usage threshold as one waiting item of the owner's notifications for each episode (R-039). |
| `crates/kapel-wire/src/versionanswer.rs` | The owner's answer on a version releases it or records the no (R-081). |
| `crates/kapel-wire/src/versions.rs` | A green snapshot gets a version number, and a restored one returns to stable (R-080, R-082). |
| `crates/kapel-wire/src/viewchange.rs` | A changed view of the owner in the journal: request, retelling and confirmation item (R-046, R-020). |
| `crates/kapel-wire/src/viewimpact.rs` | The owner's yes on a retelling: its impact goes into the journal and the affected running units are parked (R-046). |
| `crates/kapel-wire/src/violation.rs` | Violations of text rules recorded in the journal (R-087). |
| `crates/kapel-wire/src/waitslot.rs` | Records in the journal which listed units wait for a slot (R-040). |
| `crates/kapel-wire/src/waker.rs` | Wiring of the wake decision for a waiting session to the journal (R-091). |
| `crates/kapel-wire/src/wave.rs` | Wave progress recorded in the journal. |
| `crates/kapel-wire/src/waveanswer.rs` | The `DECISION: wave` answer of a wave review, parsed, checked and recorded (R-043). |
| `crates/kapel-wire/src/waveend.rs` | The center's record that ends the started wave of a project (R-049). |
| `crates/kapel-wire/src/wavereview.rs` | Which ended wave waits for the center's review, which of its open items need an analysis, and the task text (R-043). |
| `crates/kapel-wire/src/weakreview.rs` | The step that starts the separate review of weakened tests of a change (R-054, R-057). |
| `crates/kapel-wire/src/withdraw.rs` | Withdraws a unit: cancels its runs, leaves the merge queue, records the branch close and the move to Dropped (R-047, R-044, R-099). |
| `crates/kapel-wire/src/withdrawfacts.rs` | Reads what a withdrawal takes from the journal: the unit's open runs, queue place and branch (R-047). |
| `crates/kapel-wire/src/withdrawnruns.rs` | Waiting runs pinned to a withdrawn device are released again after a run ends (R-137, R-099). |
| `crates/kapel-wire/src/withdrawnsweep.rs` | The loop's sweep of withdrawn devices: a silent one is lost and its going runs return (R-063, R-064, R-137, R-099). |
| `crates/kapel-wire/src/word.rs` | Owner words recorded in the journal. |
| `crates/kapel-wire/src/workway.rs` | Ways of work recorded in the journal (R-013). |
| `crates/kapel-word/src/authority.rs` | Who may record the owner's word and which protected actions it authorizes (R-021). |
| `crates/kapel-word/src/inbox.rs` | The inbox list: items waiting for the owner across projects and option questions (R-017, R-019). |
| `crates/kapel-word/src/inbox_kind.rs` | Closed list of the ten kinds of inbox items that need the owner (R-017). |
| `crates/kapel-word/src/lib.rs` | Kapel words to the owner: closed lists such as the kinds of inbox items. |
| `crates/kapel-word/src/reason.rs` | The four reasons to call the owner, the triggers that raise them and a call counter (R-018). |
| `crates/kapel-word/src/route.rs` | Routing of a session question to the center or to the owner's inbox (R-006). |
| `crates/kapel-word/src/word.rs` | The owner's word: ten kinds and the verbatim word record (R-020). |
| `crates/kapel/src/addedrefusal.rs` | Refuses findings of added reviewer questions that name no rule or requirement (R-147). |
| `crates/kapel/src/adoptfolder.rs` | An ordinary repository is prepared to be added as an existing project (R-111). |
| `crates/kapel/src/archivequiet.rs` | The feed of an archived project: its sessions are closed and only their stream lines are kept (R-134). |
| `crates/kapel/src/asvsgaps.rs` | Application security level of a project: which requirements a security rule holds and which stay open. |
| `crates/kapel/src/basereviewrounds.rs` | Counts the failed Base version and Structure reviews of a project since that step last passed (for Structure also since structure_updated) (R-109, R-028, R-027). |
| `crates/kapel/src/batchanswer.rs` | A batch reviewer's answer split into one answer for each of its units (R-057). |
| `crates/kapel/src/bin/standin_claude.rs` | Stand-in claude program: plays the script stored next to this executable. |
| `crates/kapel/src/busymove.rs` | A gate run that moves to another device when the run limiter of one is busy (R-072, R-064, R-067). |
| `crates/kapel/src/busyseen.rs` | The memory of which device answered busy lately, so runs try the others first (R-072, R-067). |
| `crates/kapel/src/cardversions.rs` | The Claude Code versions of the device cards, shared and following the journal (R-005, R-083). |
| `crates/kapel/src/centerdesk.rs` | The center desk: one center session at a time answers waiting units and ended waves (R-014, R-091, R-039, R-043). |
| `crates/kapel/src/centerlaunch.rs` | The launch of a center session on this device (R-014, R-091, R-005, R-016). |
| `crates/kapel/src/checkretire.rs` | A check whose file a merged unit removed is retired from the full run; the removals are journaled (R-078, R-079). |
| `crates/kapel/src/claudeargs.rs` | The command line of a Claude Code session: its flags (R-005, R-013, R-057). |
| `crates/kapel/src/cleaning.rs` | Cleans the project stores of the build folder at most once an hour while `kapel serve` runs (R-077). |
| `crates/kapel/src/commandcreation.rs` | A served core starts the creation session of a repository added from the command line (R-111). |
| `crates/kapel/src/connectionstart.rs` | Gives a new session the model and effort the owner chose for its connection (R-013, R-140). |
| `crates/kapel/src/coreentries.rs` | Entries leave the principles file by content, on the device's current file for a remote project (R-113, R-051). |
| `crates/kapel/src/corehold.rs` | A rules core refused twice for a project overview or its length asks the owner and carries out the answer (R-113, R-085). |
| `crates/kapel/src/coreremove.rs` | Removal of the folders of a unit on the core, review clones included (R-015, R-057, R-077). |
| `crates/kapel/src/deadruns.rs` | Closes the queued runs of units that left the status running, and their started line runs (R-067, R-068). |
| `crates/kapel/src/defaultcheck.rs` | Test of the default system as a new project gets it: five groups, a mark on every clause (R-155). |
| `crates/kapel/src/defaultdata.rs` | Default system rules on language models and personal data, with the reviewer question on models, and the personal data topic (R-158). |
| `crates/kapel/src/defaultlicence.rs` | The licence check of the default system (R-158): one script, run at the gate and at the release. |
| `crates/kapel/src/defaultmutants.rs` | The mutation candidates, coverage and judge scripts of the default system for Rust and Python folders. |
| `crates/kapel/src/defaultrel.rs` | Default system content of the release group that is not a setting or a norm (R-159). |
| `crates/kapel/src/defaultreq.rs` | Default system content of the requirements group: the nine characteristics as topics (R-156). |
| `crates/kapel/src/defaultsystem.rs` | The content of the default system (R-155): its settings, norms and rules, read from templates/default-system. |
| `crates/kapel/src/defaulttelemetry.rs` | The telemetry skeleton of the default system (R-160): a check of the sample run and its two rules. |
| `crates/kapel/src/depage.rs` | The owner item of a dependency-age red at the Skeleton step and what its answers do (R-110, R-125). |
| `crates/kapel/src/depage/tests.rs` | Tests of the Skeleton step with a busy limiter and with too new dependencies (R-110, R-125). |
| `crates/kapel/src/detach.rs` | Starts a process that does not belong to its caller, so a client never owns the core (R-010). |
| `crates/kapel/src/devbeat.rs` | Sign of life of the devices: probes them and feeds the pool heartbeats (R-062, R-063, R-137). |
| `crates/kapel/src/devcard.rs` | Device cards rebuilt from the `device_added` events of the journal (R-060, R-061, R-073). |
| `crates/kapel/src/devcheck.rs` | The local device check before the build loop starts (R-008, R-062, R-083). |
| `crates/kapel/src/devdesk.rs` | The device desk: the pool, the run list, upkeep and the next start decision of the loop (R-060, R-062, R-063, R-067, R-068, R-072). |
| `crates/kapel/src/devjournal.rs` | The outcome of the local device check in the journal, with the full card (R-061, R-062, R-099). |
| `crates/kapel/src/devlife.rs` | Signs of life that ssh runs on a device leave for the desk (R-063, R-137). |
| `crates/kapel/src/devlist.rs` | A shared, cloneable list of the ssh devices of a running core. |
| `crates/kapel/src/devload.rs` | Load of the devices: measured by the serve program itself on the cadence of the settings (R-067, R-072). |
| `crates/kapel/src/devloss.rs` | A lost device: the sweep of silent devices, the return of their runs and the release of the pins (R-063, R-137). |
| `crates/kapel/src/devpool.rs` | The device pool of the loop: rebuilt from the journal, shown as views (R-060, R-062, R-067). |
| `crates/kapel/src/devprobe.rs` | The probe of this device itself: its system, memory and processor (R-061, R-062). |
| `crates/kapel/src/devreturn.rs` | A vanished device that answers again: checked on itself and journaled back into the pool (R-062, R-063). |
| `crates/kapel/src/dirtyaction.rs` | Git actions for a dirty checkout: commit exactly the listed files, or discard them. |
| `crates/kapel/src/dirtyanswer.rs` | Carries out the owner's answer to the dirty-checkout notice: commit the files, or leave them (R-041). |
| `crates/kapel/src/drive.rs` | Build loop driver: one scheduled turn answers the pending signals and asks for the next unit (R-010, R-091). |
| `crates/kapel/src/dropped.rs` | The git branch and the sessions of a withdrawn unit are closed (R-047). |
| `crates/kapel/src/envcheck.rs` | The environment package held on this device and the version check before work is given out. |
| `crates/kapel/src/existingcommit.rs` | The program's commit of an existing project holds only the Kapel files (R-111). |
| `crates/kapel/src/existingprompt.rs` | What the creation session of an added existing project is told first (R-111). |
| `crates/kapel/src/failuresummary.rs` | The notice text of a red step: each failed command by name with the first informative lines of its failure (R-017). |
| `crates/kapel/src/fastdesk.rs` | The desk of pending fast checks by session: start, forget, and what follows an ended job (R-050). |
| `crates/kapel/src/fastjob.rs` | The fast checks of a commit: the ask, the listed steps, their run on a fresh clone (R-050, R-052, R-053). |
| `crates/kapel/src/fastselect.rs` | Runs the project's test selection on a change and names the test step to run (R-053). |
| `crates/kapel/src/fastverdict.rs` | The record of ended fast checks and what follows them: hand in, or send a red back (R-050, R-052). |
| `crates/kapel/src/feed.rs` | The feed of a local run: session lines become journal events and loop signals (R-007, R-015, R-039, R-058). |
| `crates/kapel/src/findingsjournal.rs` | The findings of a red system check of a handed-in unit, journaled with their place (R-145). |
| `crates/kapel/src/firstchange.rs` | The first plan item of an added existing project stays in one part of it (R-113). |
| `crates/kapel/src/firststart.rs` | What the core records about this machine at every start: the device, environments and default system. |
| `crates/kapel/src/fleet.rs` | The fleet of a project: its connected ssh devices and their sign of life (R-060, R-061, R-063). |
| `crates/kapel/src/fleetharness.rs` | The harness of a fleet: executors go where the placer picks, reviewers stay on the core (R-005, R-057, R-058). |
| `crates/kapel/src/fleetpackages.rs` | The environment package of every fleet device, checked off the core's turn (R-083, R-037). |
| `crates/kapel/src/fullrunjob.rs` | The steps of a full run after a merge, and the reuse of an input that ran green (R-078, R-055). |
| `crates/kapel/src/fullrunner.rs` | The full run on a snapshot of the main branch after merges, run in a thread of the feed (R-078, R-055). |
| `crates/kapel/src/gatecache.rs` | A unit gate result journaled and reused for the same commit, environment and commands (R-055). |
| `crates/kapel/src/gatedrop.rs` | Stored unit gates that are not reused: a gate with a missing tool, a gate released to run again and a gate run again (R-055). |
| `crates/kapel/src/gateenv.rs` | The identity of the prepared dependency environments of a project, part of the gate cache key (R-055). |
| `crates/kapel/src/gatejob.rs` | The gate of a handed-in commit, run in its own thread on a fresh clone (R-053, R-058). |
| `crates/kapel/src/gatejudge.rs` | The known red judgment of one gate step as one value that can be cloned and sent. |
| `crates/kapel/src/gatekeep.rs` | Removes the gate folders kept for red runs once a day has passed since their last change. |
| `crates/kapel/src/gatenotice.rs` | Tells the owner once about each failure of a gate step of a unit, or the Skeleton step, red or no result (R-017, R-058). |
| `crates/kapel/src/gaterun.rs` | The unit gate of a handed-in commit and the merge gates of units, rollbacks and reverts as entries of the common run list (R-065). |
| `crates/kapel/src/gatetests.rs` | The journal entries on the tests of a unit gate: which are planned, start and how they ended (R-104). |
| `crates/kapel/src/guardseen.rs` | A denial by a session's rule is journaled as a guard trigger of that session (R-105, R-098). |
| `crates/kapel/src/handin_end.rs` | The ended turns whose hand-in is being read from a remote device, off the core's turn (R-010, R-058, R-064). |
| `crates/kapel/src/handindiff.rs` | What follows the diff checks of a handed-in commit: pass, one send back to the session, or a red attempt (R-050). |
| `crates/kapel/src/handinjobs.rs` | Hand-in reads run off the core's turn, one at a time per device (R-010, R-058). |
| `crates/kapel/src/harness.rs` | The harness of a local run: workers are sessions of the session host on this device (R-005, R-013). |
| `crates/kapel/src/host.rs` | The session host: one thread runs every hosted session for the synchronous build loop (R-005, R-010). |
| `crates/kapel/src/hostprep.rs` | A session prepared off the turn before its start, one preparation per device at a time (R-010). |
| `crates/kapel/src/hotspotsstart.rs` | The hot spots of a registered existing project, read from its history and recorded (R-111). |
| `crates/kapel/src/idlesessions.rs` | The idle core: closes sessions that wait too long and runs journal passes only when something moved (R-016, R-091). |
| `crates/kapel/src/journaled.rs` | The projects of the journal that `kapel serve` serves again after a restart (R-010, R-060, R-134, R-142). |
| `crates/kapel/src/journalgate.rs` | The turn's look at the journal: a faulted journal stops the turn until it is written again (R-118). |
| `crates/kapel/src/judgechecks.rs` | Judges the steps of a unit gate by what the project already had (R-112). |
| `crates/kapel/src/keyplace.rs` | Project keys placed as files on a Linux or Windows device, the value only on stdin (R-070, R-102). |
| `crates/kapel/src/knownfindingsstart.rs` | One baseline run of the gate checks on the main tip, recorded as known red (R-112). |
| `crates/kapel/src/knownlint.rs` | Judges a red linter by the findings it adds to the known ones (R-112). |
| `crates/kapel/src/knownlint/tests.rs` | The Skeleton step records the linter findings and the gate judges by them. |
| `crates/kapel/src/knownredstart.rs` | The first test run of a registered existing project: its known red and the plan items to fix it (R-112). |
| `crates/kapel/src/latewrites.rs` | Commits what a session wrote to the main checkout after its step, or asks the owner about it. |
| `crates/kapel/src/lib.rs` | Library of the `kapel` program: what the binary drives. |
| `crates/kapel/src/limiterwait.rs` | A busy run limiter is a wait in the list, not no result (R-072, R-064). |
| `crates/kapel/src/linebatch.rs` | The events of the session lines drained in one turn, journaled in one batch (R-010, R-098, R-099). |
| `crates/kapel/src/linewait.rs` | A wait of a line with no device is journaled once per change of its reason (R-068, R-072). |
| `crates/kapel/src/localconfig.rs` | The local machine config of `kapel serve`: its text and the Claude Code pin (R-008, R-053, R-106). |
| `crates/kapel/src/localdevices.rs` | The owner's device commands: connect an ssh device and list the configured ones (R-061, R-073). |
| `crates/kapel/src/localos.rs` | The operating system of this device (R-007, R-061). |
| `crates/kapel/src/localready.rs` | The check of this device at a start without a project: offers its connection or says what is missing (R-062, R-140). |
| `crates/kapel/src/lockstale.rs` | A committed uv.lock that no longer matches its manifests is the owner's to decide: update and commit it, or keep it (R-077). |
| `crates/kapel/src/logline.rs` | The `eprintln` of the `kapel` program: every line for stderr is scrubbed of secret values (R-102). |
| `crates/kapel/src/logstamp.rs` | Puts the UTC time at the start of every line the core writes to its log (R-116). |
| `crates/kapel/src/lostfeed.rs` | What the feed does about a line lost with its device: its sessions are closed, its unit retried (R-063, R-064, R-115). |
| `crates/kapel/src/lostline.rs` | A line lost with its device: its run is closed with no result and its unit orphaned (R-063, R-064, R-115). |
| `crates/kapel/src/main.rs` | Entry point of the `kapel` program: parses the command line and resolves the default paths. |
| `crates/kapel/src/mergejob.rs` | The merge of a queued unit, prepared and checked in its own thread (R-041, R-076, R-077). |
| `crates/kapel/src/mergestack.rs` | The running merges of one project, in queue order: the first one is next to move main (R-074, R-041). |
| `crates/kapel/src/mutantlist.rs` | The list commands of the mutants, run in a clone, and the mutants selected from their lines (R-056). |
| `crates/kapel/src/mutantpick.rs` | The project's setting `mutants` decides which units get mutants at the gate (R-154). |
| `crates/kapel/src/mutantrun.rs` | The mutants of a commit run in a clone, their judgments kept by fingerprint (R-056, R-055). |
| `crates/kapel/src/mutantstore.rs` | The judgment store of the mutants as a JSON file, loaded and replaced whole (R-056, R-055). |
| `crates/kapel/src/newcomer.rs` | The hook of `kapel serve` that has a new project of this device served without a restart (R-142, R-004). |
| `crates/kapel/src/newcomerssh.rs` | The core's side of a project created on an ssh device: its local folder and its pinned driver (R-142). |
| `crates/kapel/src/offturn.rs` | Keyed background jobs for work that must not run in the core's turn (R-010, R-072). |
| `crates/kapel/src/othersystems.rs` | The gate results of the other required systems, recorded as marks of a handed-in commit (R-133, R-068). |
| `crates/kapel/src/ownersession.rs` | The session the owner creates: its checks and its launch on this device (R-004). |
| `crates/kapel/src/ownersessionssh.rs` | The owner session on an ssh device: its folder check and its remote command (R-004, R-005). |
| `crates/kapel/src/ownerstops.rs` | What an owner action stopped and the run must stop too: sessions and queued units (R-134). |
| `crates/kapel/src/pagescreation.rs` | The creation session of a new project: its start, what is refused, and its launch (R-142). |
| `crates/kapel/src/pagescreationssh.rs` | The creation session of a new project on an ssh device: its folder check and its launch over ssh (R-142, R-005). |
| `crates/kapel/src/pagesdevices.rs` | The device cards and machines of the served core, rebuilt from the journal (R-120, R-137). |
| `crates/kapel/src/pagesdocs.rs` | The documents and repository of the served project as the pages show them (R-107, R-127). |
| `crates/kapel/src/pagesfolders.rs` | The folder browser of this device as the pages ask for it: list and create folders (R-142). |
| `crates/kapel/src/pageslive.rs` | The live hook of the pages over the session host: owner answers and closes reach the sessions (R-125, R-139). |
| `crates/kapel/src/pagesoutside.rs` | The sessions started outside Kapel as the pages show them, read from the harness listing (R-009). |
| `crates/kapel/src/pagessshfolders.rs` | The folder browser of an ssh device as the pages ask for it: list and create folders over ssh (R-142). |
| `crates/kapel/src/pagessshfolderswin.rs` | The folder browser of a Windows ssh device: list and create folders with PowerShell (R-142, R-133). |
| `crates/kapel/src/placer.rs` | The pick of the device of a new line: the desk offers, the harness picks (R-063, R-064, R-067, R-115). |
| `crates/kapel/src/planguard.rs` | Tells whether a commit range changes the plan file, which only the center may do (R-031). |
| `crates/kapel/src/planwatch.rs` | Watches the plan file of a served project, so that an edit is read without a restart (R-031, R-098). |
| `crates/kapel/src/poolcheck.rs` | Devices that stay in the pool are checked again on a cadence (R-062). |
| `crates/kapel/src/poolcores.rs` | The free cores of the device pool, which cap the merge window (R-074). |
| `crates/kapel/src/projectfiles.rs` | The files of a project folder as `kapel serve` reads them (R-013, R-106, R-133). |
| `crates/kapel/src/projectkeys.rs` | Project keys named in the local config: which core variable holds each key, never the value. |
| `crates/kapel/src/projecttraits.rs` | What the kinds of the description tell about a project: a user interface and the networked fact (R-157, R-158). |
| `crates/kapel/src/quarantineact.rs` | Unstable tests are quarantined, each with a drafted plan item to fix it (R-150). |
| `crates/kapel/src/queued.rs` | The queued unit one project merges next: the first in plan order (R-041, R-091). |
| `crates/kapel/src/quiet.rs` | A part skips its folds while the journal has not moved since it last finished (R-010). |
| `crates/kapel/src/recheck.rs` | The check a returned device has to pass on itself before it is back in the pool (R-062, R-063). |
| `crates/kapel/src/recover.rs` | Restart recovery: drops the old sessions and finds the running units to give out again (R-010, R-099). |
| `crates/kapel/src/redbisect.rs` | Finds the guilty merge of a red snapshot by bisection over full runs (R-079). |
| `crates/kapel/src/releasejob.rs` | The stable release of a version the owner said yes to runs in a thread of the feed, not in the answer (R-081, R-125). |
| `crates/kapel/src/remoteclone.rs` | A git handle on a remote device: the unit folder and the bare repository outside the agent's reach (R-005, R-015). |
| `crates/kapel/src/remoteconnect.rs` | Connects an ssh device: probe, admission of the project and the card in the journal (R-061, R-062, R-073). |
| `crates/kapel/src/remotedeps.rs` | The shell script that installs the Python dependencies of a project on a remote Linux device (R-077, R-110). |
| `crates/kapel/src/remoteenv.rs` | The environment package of a project on an ssh device, kept in a bare repository there (R-083, R-037, R-061). |
| `crates/kapel/src/remoteenvfit.rs` | Whether an ssh device holds the Python gate environment of a project, and the once-only record of why it cannot (R-064, R-110). |
| `crates/kapel/src/remotefeed.rs` | Reads the hand-in of an executor, from the local unit folder or from a remote one (R-058, R-005). |
| `crates/kapel/src/remotefetch.rs` | The history of an existing repository in a device folder fetched into the core repository (R-142, R-116). |
| `crates/kapel/src/remotefile.rs` | A file written to and removed from an ssh device (R-005, R-061). |
| `crates/kapel/src/remotefiles.rs` | The files of a remote device read over ssh, for the narrow code tools and the read guard (R-093, R-005). |
| `crates/kapel/src/remotefollow.rs` | Brings the main branch of a device folder to a new tip when its checkout is clean (R-142). |
| `crates/kapel/src/remotehandin.rs` | Reads the tip of a remote unit folder in the judge repository (R-058, R-077, R-015). |
| `crates/kapel/src/remoteharness.rs` | The harness of a remote device: workers are sessions that run over ssh (R-005, R-013, R-057). |
| `crates/kapel/src/remotelaunch.rs` | The command line of a remote Claude Code session on Linux and Windows, over ssh (R-005, R-013, R-057, R-133). |
| `crates/kapel/src/remotelists.rs` | The advisory and registry lists of a remote folder's dependencies, kept in the device's project store (R-158, R-077). |
| `crates/kapel/src/remotelock.rs` | The uv lock and requirement list of a project, given to a gate folder of an ssh device before its install (R-077, R-110). |
| `crates/kapel/src/remotemanifests.rs` | The Python manifests of a project folder on an ssh device, read as data into the requirement lists its install takes (R-077, R-110). |
| `crates/kapel/src/remoteprep.rs` | The preparation of a unit folder on an ssh device, repeatable after a break at any step (R-005, R-061). |
| `crates/kapel/src/remotepull.rs` | The project tree of an ssh device pulled into a local folder. |
| `crates/kapel/src/remoteremove.rs` | Look at and removal of the folders of a unit on an ssh device: folder, judge repository, launchers (R-005, R-015, R-077). |
| `crates/kapel/src/remoterun.rs` | The sandbox prefix and the gate of a remote device: prepare, steps, Windows (R-077, R-053, R-064, R-133). |
| `crates/kapel/src/remotesandbox.rs` | The sandbox command in front of a step on a remote Linux device (R-077, R-053). |
| `crates/kapel/src/remoteserve.rs` | The ssh devices of `kapel serve`: the `--device` driver and the wiring of a fleet (R-005, R-060, R-061). |
| `crates/kapel/src/remotestepjournal.rs` | What a gate on an ssh device keeps for the journal: the end of each step, the steps without a runner, why the device is unfit (R-112, R-064). |
| `crates/kapel/src/remotetools.rs` | The shell script that installs the pinned check tools into the project store of a remote Linux device (R-158). |
| `crates/kapel/src/remover.rs` | The unit folder remover: runs the due removals off the turn, journals and retries them (R-015, R-063, R-072, R-077). |
| `crates/kapel/src/reportcheck.rs` | Records a commit named in an executor's final text that differs from the one the program read (R-058). |
| `crates/kapel/src/researchdesk.rs` | The research desk: keeps the open researches and records their reports (R-016). |
| `crates/kapel/src/resume.rs` | The restart state of one feed: orphaned units are given out again (R-010, R-015, R-099). |
| `crates/kapel/src/retellask.rs` | The refusal that keeps a retelling from being asked: a faulty open point, or a no on requirements that have not changed. |
| `crates/kapel/src/retellask/tests.rs` | Tests of the retelling items as the product raises and answers them (R-111, R-026). |
| `crates/kapel/src/retellshown.rs` | Journals the retellings shown to the owner with the views of their requirements (R-111, R-023). |
| `crates/kapel/src/retryfit.rs` | The device of a further try, skipping devices of the pool that are busy now (R-067, R-064). |
| `crates/kapel/src/retryplace.rs` | Where a further try of a run goes, and its gate on another device of the same system (R-064, R-063, R-133). |
| `crates/kapel/src/reviewanswers.rs` | The readable answer of a reviewer, kept in the journal so that a restart does not lose it (R-057, R-099). |
| `crates/kapel/src/reviewevents.rs` | The journal events of a review session, so the registry lists it as closed (R-028). |
| `crates/kapel/src/reviewjournal.rs` | What the journal says about a handed-in commit under review (R-057, R-058). |
| `crates/kapel/src/reviews.rs` | Pending reviews: the gate and the review of a handed-in commit join into the Gated signal (R-050, R-057, R-058). |
| `crates/kapel/src/rollbackjob.rs` | The revert of a guilty merge, made and checked in a fresh clone (R-079, R-041). |
| `crates/kapel/src/rulesortstart.rs` | Sorting of the old text rules of a registered existing project and the plan items for checks and guards (R-114). |
| `crates/kapel/src/runmirror.rs` | The run list mirrored from the run events of the journal (R-065, R-064, R-137). |
| `crates/kapel/src/runneeds.rs` | The kind of a run, read strictly from the closed list, and the needs of a unit (R-065, R-067, R-069). |
| `crates/kapel/src/runorder.rs` | Orders the waiting runs with a rule read from the settings at every call (R-066, R-072). |
| `crates/kapel/src/runparts.rs` | A long suite is split into parts of limited length, as the settings say (R-071, R-065). |
| `crates/kapel/src/runplace.rs` | Placement of a waiting run on a device that fits, or the reason it waits (R-067, R-068, R-064). |
| `crates/kapel/src/runwait.rs` | A wait of a queued run is journaled once with its reason, and the owner is asked for a missing device (R-068, R-072, R-017). |
| `crates/kapel/src/seedfolder.rs` | The folder of a new project gets its files and a repository (R-142, R-023). |
| `crates/kapel/src/serve.rs` | `kapel serve`: the build driver of a project folder (R-010, R-106, R-133). |
| `crates/kapel/src/serving.rs` | The handle through which a running serve loop takes new project drivers and owner stops (R-010, R-060, R-134). |
| `crates/kapel/src/sessionenv.rs` | The program of a local session that starts with the project's prepared dependencies (R-077, R-057). |
| `crates/kapel/src/sessionnotes.rs` | A note of a session's rule is journaled as an event of that session (R-006, R-015, R-093). |
| `crates/kapel/src/sessionnumbers.rs` | One allocator of session numbers for the whole process: no number is given twice (R-060). |
| `crates/kapel/src/sessiontask.rs` | The start of one hosted session: what it is started with and what it shows (R-005, R-010). |
| `crates/kapel/src/silent.rs` | Breaks off the working sessions that went silent past the threshold of their project (R-101). |
| `crates/kapel/src/skeletonignore.rs` | The ignore lines of the stack's build leftovers, added to .gitignore before the Skeleton step commits (R-110). |
| `crates/kapel/src/skeletonknown.rs` | The findings of the checks of an existing project, recorded as known at the Skeleton step (R-112). |
| `crates/kapel/src/skeletonrun.rs` | The runs of the Skeleton step: one command in its own gate, and the skeleton checks of the system (R-145, R-110). |
| `crates/kapel/src/skeletonwire.rs` | Puts the gate derived from the project's skeleton.toml into a loaded project (R-110). |
| `crates/kapel/src/standin.rs` | Cross-platform interpreter that plays a stand-in claude from a script of answers. |
| `crates/kapel/src/stepattempt.rs` | One attempt on a template step, after the program has committed the project folder (R-109, R-110, R-023). |
| `crates/kapel/src/stepkeeper.rs` | The step keeper: records the template steps of creation sessions and sends the next one (R-109, R-124, R-010). |
| `crates/kapel/src/stepmail.rs` | The state of one creation session's template steps and the messages it waits for (R-109, R-124). |
| `crates/kapel/src/stepnotes.rs` | What the creation session is told about the current template step and its evidence (R-023, R-109). |
| `crates/kapel/src/stepoutput.rs` | One gate step run in a clone, with the end of its output (R-050, R-052). |
| `crates/kapel/src/steprun.rs` | One attempt on a creation step, run on its own thread (R-109, R-010). |
| `crates/kapel/src/stop.rs` | `kapel stop`: asks the running core to stop and waits until it is gone (R-116, R-010). |
| `crates/kapel/src/structureheld.rs` | The structure texts that failed their review since the step last passed, and the owner's word on them (R-109, R-124). |
| `crates/kapel/src/structurerun.rs` | The Structure step run again after a new baseline: its event and the notice for the creation session (R-028, R-046). |
| `crates/kapel/src/structurestale.rs` | Which requirements a new baseline changed since the structure was last made (R-028, R-046). |
| `crates/kapel/src/subdesk.rs` | The sub-center desk: starts sub-centers from the queue of scopes, sends them their cases and stops the ended ones (R-016, R-039). |
| `crates/kapel/src/substop.rs` | Stops the idle sub-centers once the usage reading reaches the threshold (R-016, R-039). |
| `crates/kapel/src/subwake.rs` | The wake of a waiting sub-center before its prompt cache expires, or its end for a fresh one (R-091). |
| `crates/kapel/src/suite.rs` | A listed suite as gate steps, one per part within the limit of the settings (R-071). |
| `crates/kapel/src/suitelist.rs` | The test names that the list command of a gate step prints (R-071). |
| `crates/kapel/src/suitetimes.rs` | The times of tests, kept in the units folder and fed by the parts of a listed suite (R-071). |
| `crates/kapel/src/systemprompt.rs` | The prompt of the session that writes a system (R-011, R-136, R-005). |
| `crates/kapel/src/systemsession.rs` | The launch of the session that writes a system: its request, folder and record (R-011, R-136, R-005). |
| `crates/kapel/src/systemsgate.rs` | The gate of a commit on a fleet device of another required system, in a folder of its own (R-133, R-053). |
| `crates/kapel/src/systemturn.rs` | The end of a turn of a system session: the written system is saved, or the session is nudged once (R-011, R-136, R-010). |
| `crates/kapel/src/systemwait.rs` | A handed-in unit waiting for a required system that no fleet device has asks the owner once (R-133, R-068). |
| `crates/kapel/src/testdir.rs` | Test-only temp folder guard that removes the folder when dropped. |
| `crates/kapel/src/toolregate.rs` | After the owner's answer on a missing tool of a unit's gate, the gate runs again on the same commit (R-125). |
| `crates/kapel/src/toolrun.rs` | Runs an install command of a tool through the run limiter in a thread, journaled as started and ended (R-125, R-010). |
| `crates/kapel/src/touched.rs` | The paths a handed-in commit changes, and the system checks that apply to them (R-145). |
| `crates/kapel/src/transcript.rs` | The kept conversations of hosted sessions, held in memory and, with a folder, kept in files (R-125). |
| `crates/kapel/src/tuicore.rs` | The core as `kapel tui` reaches it: connects when it answers and starts it detached (R-125, R-010). |
| `crates/kapel/src/turns.rs` | What the end of an executor's turn means: hand-in, unclear view, one nudge, or give up (R-015, R-019, R-058). |
| `crates/kapel/src/unitdirs.rs` | The unit folders of a local run and the base each one was made from (R-015, R-077). |
| `crates/kapel/src/unitgone.rs` | Which unit folders are due for removal, folded from the journal (R-015, R-077). |
| `crates/kapel/src/unitsexclude.rs` | Keeps the unit folders out of the repository through its own exclude file. |
| `crates/kapel/src/usage.rs` | The usage reading of a local run: of the listed connections, else of the default login or the assumed percent (R-039, R-140). |
| `crates/kapel/src/verdictfile.rs` | The verdict file of a unit, written by the program with the tip fingerprint (R-057). |
| `crates/kapel/src/viewconfirmed.rs` | The recovered view the owner confirmed, what differs from it now and the one question about that (R-111). |
| `crates/kapel/src/viewconfirmed/tests.rs` | Tests of the owner's word on a recovered view that changes after the confirmation (R-111). |
| `crates/kapel/src/viewdesk.rs` | A view retelling call of the center: start it, record its end, ask once more or give up (R-046, R-014). |
| `crates/kapel/src/viewpending.rs` | Which confirmed view change still waits for a baseline of the requirements (R-046, R-028). |
| `crates/kapel/src/viewrebase.rs` | The desk that re-baselines the requirements after a confirmed view change or a committed edit, in a thread of its own (R-046, R-028). |
| `crates/kapel/src/viewtell.rs` | The text that tells the creation sessions to edit the requirements for a confirmed view (R-046, R-028). |
| `crates/kapel/src/wavekeeper.rs` | Records that a wave of the project begins and ends, and which items stay open over waves (R-049, R-043). |
| `crates/kapel/src/windowdevice.rs` | A device of the window form: checked over ssh, written into the local machine config and connected (R-061). |
| `crates/kapel/src/winfiles.rs` | Replaces the JSON and prompt arguments of a Windows session by files for a cmd launcher. |
| `crates/kapel/src/wingate.rs` | The Windows gate settings of the core: read from the local config into every gate sandbox (R-077, R-133). |
| `crates/kapel/src/wire_basereview.rs` | The project reviews of the requirements and of the structure by a reviewer with no tools (R-027, R-028, R-109, R-057). |
| `crates/kapel/src/wire_devices.rs` | The local device joins the event journal as a device_added event (R-098). |
| `crates/kapel/src/wire_guard.rs` | A crashed gate step is recorded; a crashed system check also returns its system's package (R-096, R-117). |
| `crates/kapel/src/wire_health.rs` | The top line of `kapel status` that shows a journal write failure, and the serving loop's retry of it (R-103). |
| `crates/kapel/src/wire_help.rs` | Red system checks count as triggers; "did not help" commands of the owner become marks (R-089, R-097). |
| `crates/kapel/src/wire_projectcli.rs` | Program commands that register a project and record its template steps on the journal of a stopped core (R-108, R-109, R-110). |
| `crates/kapel/src/wire_rebaseline.rs` | A new baseline of changed requirements: form check, fresh review, then the baseline_made event (R-028, R-046). |
| `crates/kapel/src/wire_register.rs` | Registration of a project in the common journal, with the default environment package (R-108). |
| `crates/kapel/src/wire_rollback.rs` | A rollback of a version goes through the merge gate and the queue like a unit (R-082). |
| `crates/kapel/src/wire_rules.rs` | The code rules of the executor: the built-in general ones, then the project's own files (R-095). |
| `crates/kapel/src/wire_secrets.rs` | Finds the secret values of the environment that the journal must never hold (R-102). |
| `crates/kapel/src/wire_settings.rs` | Rebuilds the settings from the journal, so that a recorded change reaches the running loop (R-106). |
| `crates/kapel/src/wire_skeleton.rs` | The Skeleton step: build, linter and tests each run in the gate sandbox on a fresh clone of the main tip (R-110). |
| `crates/kapel/src/wire_steps.rs` | Template step evidence read from the project folder and checked for the journal (R-109, R-023). |
| `crates/kapel/src/wire_toolmiss.rs` | A tool a gate run reported as missing is journaled and told to the owner once per owner answer. |
| `crates/kapel/src/wire_versions.rs` | The head of a green snapshot gets its version number, and the owner's answer on a version is applied (R-080, R-081, R-082). |
| `crates/kapel/src/wire_weakening.rs` | The separate review of weakened tests between the ordinary verdict and the Gated signal (R-054). |
