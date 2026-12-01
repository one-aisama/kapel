# Center's decisions on the requirements (2026-11-30)

The requirements were written the way Kapel is meant to work (frame 7): an agent writes, a script `tools/req_check.py` checks the form, and a fresh agent reviews. The review went three rounds, which is the limit. After the third round the analysis was done by the center. Technical forks are decided by the center, under the owner's rule "technical forks are decided by the center". Questions of the owner's view are left to the owner with the mark "unclear — question to the owner".

## After the second round (applied in the third)

- **D1. R-006, session permissions.** The program answers by the system's rules:
  - allowed: "yes";
  - forbidden: "no";
  - no rule fits: "no" with a journal entry, and a signal to the center to add a rule;
  - an "ask" rule of class "security": an inbox item for the owner.
  
  An executor's question goes to the center. The center's question goes to the owner as an inbox item "center's question". The session does not answer its own request.
- **D2. R-017:** added the inbox item kinds "permission request of class "security"" and "center's question".
- **D3. R-049:**
  - a snapshot is taken after a merge, when the full run is free; merges that arrive during a run accumulate;
  - a wave is started and ended by the center with a record;
  - a short run is one that by past runs takes no more than 2 minutes; this number is a setting.
- **D4. R-037:** "own base" is the tip of the main branch from which a unit starts, with all its dependencies done. The give-out conditions are listed in full.
- **D5. R-040:** plan item statuses: rough, detailed, in progress, done, dropped, postponed.
- **D6. R-045:** dropping, overriding or postponing a plan item that carries the owner's view is done only by their word. A technical item is changed by the center with a reason.
- **D7. R-013:** a project has one system, and the variant is given out by role, "orchestrator" or "executor". The system is an environment package plus a plan template. This is the center's definition.
- **D8. R-051:** the mark "small obvious" is set by the center; the program checks the numbers: up to 30 lines, one file, a way of checking exists.
- **D9. R-088:** the class of a guard or check, "security" or "quality", is set by the center. Changing "security" to "quality" is possible only by the owner's word.
- **D10:**
  - R-091: the parent of a "make into a script" item is an environment rule;
  - R-112: the parent of items fixing known red is R-112 itself.
- **D11. R-105:** added the metric "share of "did not help"".
- **D12. R-018, reasons to call the owner:**
  - how the product is built, including unclear view and stack;
  - money;
  - risk to data or security;
  - release to users (5.7).
- **D13. R-048:** failures are counted as a sum across all gates, without the word "in a row".
- **D14. R-053:** if the test selection is empty, ended with an error, or marked itself unsure, a wider set is taken.
- **D15-D20.** Small items:
  - origin marks;
  - rules have one home;
  - a "fresh" reviewer is checked by the journal;
  - numbers replaced by references to settings;
  - the owner's quotes are verbatim;
  - "owner" and "users" are kept apart.
- **D21. Questions to the owner:**
  - R-080: what "version in the channel" means;
  - R-107: the project tree and documentation;
  - R-082: who declares a version bad;
  - R-116: until there is experience with a broken connection.
- **D22.** The base version is the git tag `requirements-vN`.

## After the third round (the center, by itself)

- **R-051.** The fork "obvious and small?" applies only to a change that did not come from the Spec: a defect, a line's finding, an owner's remark. A unit cut in the Spec does not go through it. This is frame 5, the arrow "Spec -> change".
- **R-078.** The check is aligned with R-049: three merges during a full run give one next run on a snapshot.
- **R-037.** The eighth give-out condition is that the plan item has no "unclear" mark (R-024).
- **R-013.** The definition of the system is marked as the center's definition.
- **R-020.** The list of kinds of the owner's word is complete, 10 in all.
- **R-006 and R-088:**
  - a "forbid" rule of class "security" answers "no" by itself; only an "ask" rule goes to the owner;
  - a rule about secrets, data deletion, outbound network or access rights is assigned by the program itself to class "security", and the center cannot set it to "quality". This closes the risk that the center bypasses the owner.
- **R-049.** A rolled-back unit counts as final for a wave. A run with no past runs counts as long.
- **R-004 and TUI.** The system is not chosen when a session is created; it is taken from the project, as a role variant.

The base version of the requirements is the tag `requirements-v1`.

## Wave 3 build (2026-12-01, the center)

- R-133 added (owner's decision): Kapel itself works on Linux and on Windows. Measured on main before the work: the binary did not build on Windows (a Unix-only socket); without it 24 of 787 tests failed (a shell stand-in of the harness, path rules of the write guard). The gate checks Windows as well once that work is merged.
- Windows client channel (R-133): one local-socket layer, a Unix socket on Unix and its Windows counterpart, reachable only by the current user; no TCP port.
- R-109: the template order puts the baseline version of the requirements (R-028) right after the confirmation of the owner's view, before the stack; so R-029 (the stack after the baseline) and R-030 (the diagrams tied to the baseline) agree with it.
- R-035, unit size: only added lines of code and test files count; removed lines do not; blank lines and comment-only lines by the file's language do not (`//` and `/* */` for C-like languages, `#` for Python, shell, Ruby).
- Journal first: an event is written before the in-memory state changes; when the write fails, nothing changes.
- R-091: the build loop is a library in kapel-wire, above kapel-core; the binary calls it.
- Metric events (R-105, R-131): `check_marked` {check, reason} is one "did not help" mark; new kind `check_triggered` {check}; a `guard_trigger` with `data.check` also counts as a trigger; the "did not help" share of a check is its marks over its triggers (R-089), a check with no triggers shows "no data". `rule_violated` {rule}; `rules_loaded` {rules}, the session from `who.session`; `session_started` {context_chars}, the role from `who.role`. `data.no_data` lists the fields the harness could not give, and the metric shows "no data", never zero; `who.env` names the harness wrapper. A session with no `rules_loaded` event at all shows "no data". `run_returned` closes the run's open span; producers write the run number in `data.run` as decimal text.
- R-077: Kapel restricts agents and the queue; the owner may write the main branch.
- R-011, R-012: a system with only rules and steps is valid; a guard or a check is not required.
- R-026: only records of the owner's view need the owner's word; a confirmation is tied to the record's text, and a changed text needs a new confirmation.
- R-033: only the owner's word may withdraw or defer a remark item.
- R-025: the list of vague words is the one of `tools/req_check.py`, extensible by the caller.
- R-108: the project card holds number, name, kind and environment package version; the caller supplies the package.
- R-131, loaded rules (U-389): a session is known only through `session_started`; a harness that sends neither `session_started` nor `rules_loaded` does not appear in loaded rules; a session whose only `rules_loaded` is malformed shows "no data"; any such session makes "never loaded" give no answer.
- R-095, code rules (U-412, U-413): a rule carries the scope mark general or project_only, with no default (a missing or unknown mark fails to load, so it is never treated as general); the executor's starting prompt section holds all rules of the project's set in the given order, verbatim, under "## Code rules of the project" with "### <id>" per rule, and an empty set gives no section; the set refuses a blank id or text, a duplicate id and an id with a control character.
- R-133, the gate over systems (U-408..U-411): a system is a device OS; the list of required systems has no built-in default and is set by the project's system (for Kapel itself: Linux and Windows); an empty or repeated list is refused. A red result from any system makes the gate red; per system, any red is red, else any green is green, else no result; overall, red beats no result, and required systems without a result are listed as not checked. Only results with the judged fingerprint (commit and environment version) count; results are kept per system, so a Linux result is never reused for Windows.
- R-055 with R-133: a green and a red result on the same system and the same fingerprint give red (one tip, one outcome); the case is also recorded as unstable.
- R-052, R-054 (kapel-code): the signs of a weakened type and of a weakened test are data of the project; the defaults are TypeScript `any` and integer lower bounds in Rust assert calls; other languages and forms are added as data, not as code.
- R-051 in practice: a review note that points to a wrong result or to a missing test becomes its own small unit; a note about wording or documentation does not.
- R-085 (rules core): the length of a rules core is its physical lines, blank lines included, summed over all its parts; a core equal to the limit is green. kapel-env takes the limit as a parameter; the setting with its default of 200 lives in the settings (R-106). The text forms are the core, a skill and a path-based rule; a guard and a check never get the warning "convert to a guard".
- Element text: an empty or whitespace-only text is refused at creation, at a change and at package validation alike.
- R-088 amended: a hook that can block or check work gets a class like a guard and the same protection; otherwise a security guard could be switched off through a hook without the owner's word.
- Replay of system changes (U-444, U-445): removing a security element (renaming its id counts) needs the owner's word in the event; a change of kind or topic is refused even with the owner's word; an added element must pass creation and be switched on; an event without the owner's word is the center's, and an empty or malformed one is refused.
- Blank element text (U-469): blank means empty after trimming Unicode white space (a non-breaking space counts); a non-blank text is stored untrimmed; at package validation the order per element is duplicate id, class rule, blank text.
- R-029, R-023 (kapel-project): the owner's word on the stack counts as consent unless it is a no; the confirmation of the owner's view needs an explicit yes.
- R-133 in this build: the Windows check runs after the merge, on a fresh snapshot of main (lint, types and all tests); a red result wakes the center, which adds a fix unit; merges do not wait for it.
- R-106, list settings (U-442, U-443): a list setting has its own change record and history next to the number settings; an empty list or a blank item is refused, so an empty "was" means "not set before"; the order of items is part of the value; the settings do not check the items, the consumer does (required systems: kapel-gate). The rules core limit setting is rules_core_limit, default 200 (R-085).
- R-088 for hooks (U-472..U-478): every hook has a class and a topic, both required, with no default; a forcing topic with class quality is refused (the program does not rewrite it); a blank hook body is refused. For a security hook, any change of body, description, location, moment or action, switching it off, moving it to quality and removing it need the owner's word; the center may switch it on or raise a quality hook to security; a hook's topic does not change in place. A hook added through a change must be switched on. Live changes and replay use the same rules; the owner's word is recorded in the change event.
- A new system may not start with a security guard or hook switched off without the owner's word (the same as switching it off later); a replayed reorder of hooks, which live edits cannot make, is flagged.
- Rules core of a new project (R-095, R-085, U-479..U-481): the core is the non-blank principles in order, verbatim, then a blank line, then the general code rules as the executor's rules section renders them; the limit counts every physical line of that text, and a core at the limit passes; the limit is the setting rules_core_limit, and an unreadable setting counts as 0 (refused). The check is at the Principles step: over the limit the step is refused with the count and the limit, nothing advances; the core text is kept in the step's journal event. A stored core is checked again when the rules or the limit change.
- R-046 (U-428): the owner's yes to a new view is tied to the text of the retelling, as a confirmation is tied to its record's text (R-026): a changed retelling needs a new yes.
- Build of Kapel: crates/*/src/lib.rs merge by union (.gitattributes), so two lines of one crate that add modules at once do not conflict on the module list; the full check after the merge catches a wrong result.
- R-046 (U-514): the owner's yes to a new view targets "<record id>@<SHA-256 of the retelling as stored>"; a whitespace change needs a new yes; a yes on the bare id or on an older retelling is refused. The same text rule applies to the retelling of a project description (R-023): the yes is tied to its text, not to its number.
- R-042: moving a version to the stable channel writes a journal event (kind version_released: project, version), written where the release is applied (kapel-wire); "ready" needs the owner's yes on that version earlier in the journal, compared by journal position, not only by time. A confirmation is judged from the latest word on the target in the journal, so a later "no" wins.
- Code map and code tools (kapel-code, U-449..U-462, U-509..U-511): the map is written atomically (a temp file in its folder, then rename); a missing crates/ folder gives an empty map, other read errors stay errors; the map walk does not follow symbolic links (the bootstrap tool may differ; the product rule is this one). A test inside macro_rules is keyed by its macro and variable; cfg_attr is followed 32 levels deep, beyond that a remaining ignore counts as a skip (it errs toward reporting). The rules keeper accepts the identical rule again and refuses a different rule under a taken name.
- New systems and hook order (U-507, U-508): a new system starts with its security guards, checks and hooks switched on unless the owner's word is recorded in its creation event (quality ones may start off); hooks kept through a change keep their relative order and added hooks come after them, so a reorder or an insertion in the middle is refused, even with the owner's word. A blank owner's word reference (empty after trimming) is refused like an empty one.
- Re-check of a stored rules core (R-085, U-512, U-513, U-537): the Principles step keeps the principles next to the core text; the re-check rebuilds the core from the stored principles and the current code rules and checks it against the current limit (red with count and limit), writes nothing and never rewrites the stored core; before the Principles step it gives nothing, and with missing or blank principles it fails, never green. It runs when the code rules or the limit change (wiring: the settings change and the rules change call it).
- Owner's word in code (U-542): an owner's word actor is built only through the checked constructor (a newtype with a private field); whether the reference points to a real owner-word record is checked by the wiring against the journal (R-021).
- General code rules of the template (R-095, U-543, U-544): templates/code-rules.json, a JSON array of {id, scope, text}, one line per rule, 40 rules, all general, loaded by kapel-env as the built-in set; condensed in English from the owner's production code rules, keeping only what holds for any project (API, database, UI and web rules apply where a project has that surface; the source's numbers are kept); nothing names a project, a machine or a person (a test checks it). The rules section is 121 lines, so the principles of a new project get at most 78 lines under the default limit of 200.
- Session starts (P-026, U-482..U-555): a session with write roots (executor, reviewer, sub-center) starts only with the permission modes Default or Plan, never AcceptEdits or Bypass, so every write passes the write guard; write roots: the executor its session folder, the reviewer none, a sub-center the worktrees given at its start, the center unrestricted. "Given out" means Running in the plan. The executor's prompt is its unit (id, title, what, files, check) plus the code rules section; the reviewer's prompt is its review task. A refused start never uses a run of the line cap. Events: session_start_rejected, result_handed_in, result_refused; session_init carries the harness session id.
- R-009: a session is "outside" while it is open and its harness id is not one of Kapel's (no id counts as outside); Kapel cannot operate it.
- The core server polls its clients with non-blocking reads; a transient accept error (aborted, reset, interrupted) does not stop it.
- The write guard must also stop writes by shell commands and pre-approved writes: a hook that denies before the tool runs is needed (open; it needs a live check that a hook answer can deny).
- Owner's word in system changes (R-021, U-538..U-540): the reference is "J-<seq>" of an owner_word event of the owner, of a security kind (security ban or class change), verdict yes, about the citing event's project and the system; one word covers one change.
- Skeleton gate (R-110, U-552): a project registered as new gets no unit before its skeleton step is journaled; the loop answers "awaiting skeleton" and records nothing more.
- Journal: settings changes (value and list) are journaled whole and replayed per project; rule violations are journaled with the role of who found them; a version moving to stable writes version_released first, and a declined release writes version_declined (every state change is in the journal).
- Steps of the build loop that write several events write them as one all-or-nothing batch; a check that can refuse a start runs before the session is launched.
- Default code rules of a new project (R-095, U-559..U-561): with no set passed, the template uses the built-in general rules; a caller may pass its own set, whose project-only rules still never enter the core; a broken built-in set fails the step, never an empty set. The journal records which set the core was built from (built-in or own), so a re-check uses the same choice.
- Gate and merge wiring (P-018, P-022, P-024; U-523..U-571): a required system without a result leaves the unit at the gate with "no result"; a red result on any system or any code check sends it to rework. Per-system results are journaled before they are stored. The code checks are applied on top of the systems result when the commit is settled and can only make it worse. A deleted or weakened test needs a separate review mark by a fresh reviewer (latest wins); the ordinary review verdict does not count for it. The program reads the unit's diff from git itself (merge-base to tip, renames off, so a moved test counts as deleted). The merge admits a unit only through the fresh code map check.
- Hard write guard (R-057, live check 2026-12-01): sessions with write roots get a PreToolUse hook on Write, Edit, MultiEdit, NotebookEdit and Bash; a guard objection is answered with a hook deny (a hard stop, also for shell commands and pre-approved writes); with no objection the hook answers continue, not allow, so the permission rules still apply. For Bash the guard denies a command that names a path outside the session's write roots (absolute, home-relative or escaping with ..).
- Which rules set built the core (U-587..U-589, U-600, U-601): the Principles step journals rules_source, built-in or an own set named by its owner (a stable name, so a re-check follows the set's current content); an absent key in an old journal reads as built-in, a broken one is unreadable and never taken as built-in; a re-check follows the journaled choice and does not fall back to built-in.
- The core runs the build loop (R-010, R-091; U-562..U-592): the core owns the schedule (a tick under the core lock, at start and then every 2 seconds); kapel-core does not depend on kapel-wire, the binary gives it the step. A turn without a usage reading does nothing; signals are answered in order, then the next give-out; an error does not stop the rest of the turn; a give-out that started nothing is not repeated while the journal and the reading are unchanged. `kapel start` runs the core as its own detached process (its log beside the journal); a client never owns the core. A `kapel stop` command stops it cleanly and records the clean stop (R-116); the detached core on Windows does not inherit the caller's standard handles.
- Bash writes (R-057, live check 2026-12-01): on Linux and macOS a session with write roots runs with the Claude Code Bash sandbox switched on (failIfUnavailable, no unsandboxed retry), so a shell command can write only to its working directory, the temp directory and added directories; that is the hard boundary for Bash there, and the lexical Bash check is not applied (a reviewer may read any absolute path). Native Windows has no such sandbox: there the lexical Bash check stays. The Write, Edit, MultiEdit and NotebookEdit tools are always guarded by the PreToolUse hook by path. A device that runs sessions on Linux needs bubblewrap and socat (its card lists them).
- Sandboxed sessions (R-057, live checks 2026-12-01): a session whose working directory is not one of its write roots (a reviewer; a sub-center whose folder is outside its roots) also gets `sandbox.filesystem.denyWrite` with that directory, so Bash cannot write there; write roots are passed with `--add-dir` and stay writable; `autoAllowBashIfSandboxed` is false, so every Bash call still comes to Kapel as a permission request and the project's rules apply. Path checks follow the OS of the session's device, not the OS Kapel runs on. The device card lists the programs a device needs to run sessions (on Linux: bubblewrap and socat).
- Working folder of a restricted session (R-057, live check 2026-12-01: deny-write covers added directories nested below it): the working folder is either a write root (or inside one) or a separate folder of the session that contains no write root; a start whose working folder contains a write root is refused with the reason, so a sub-center whose worktrees lie under the project folder starts in a folder of its own and gets the worktrees as added directories. Device programs (U-637, U-638): card keys are command names (bwrap, socat); a session on Linux needs both, Windows and macOS nothing extra; fit_session refuses a device without them. Path rules follow the device OS: Linux and macOS compare exactly by '/', Windows ignores ASCII case; a root not absolute for that OS matches nothing.
- Journal batches (U-572..U-585): every line of a batch but the last carries "more": true; reading and tail repair drop an unfinished batch; after a failed write the journal refuses appends until it is reopened. A launch of a session is never inside a batch: its checks run before it, run_queued is written alone before it, the events after it form one batch; a session_launching record is written before the launch, so a session whose later write failed is still known (reconciled on the next start).
- Starts and hand-in (U-576..U-626): a refusal before launch queues no run and leaves the unit Stuck; a line's session_created names its unit (a reviewer's does not); a hand-in takes the assigned unit from the journal, only from an executor session, and the same commit twice is refused (a typed refusal); a failed reviewer or sub-center launch journals session_start_rejected; a sub-center scope is {owner, items, areas, line cap, worktree roots}, free again when its session ends. version_declined = {project, version, reason}; releases replay all or nothing.
