# Kapel requirements — first version (draft for review)

What this is: requirements for the "Kapel" system (an organizer of work systems for AI-agent environments; Claude Code first). Written by an agent; only "what", without "how".
How it is checked: form — by the script `tools/req_check.py` (number, four fields, no words from the list of vague words, no code names in "What"; the word list in the script is not complete, so the review by a fresh agent also looks for vague words and for "how" in "What"); content — by a review by a fresh agent (read-only, the question "is it more complex than needed now").
Whose view: the owner's view is agreed in discussions (design notes) and in decisions (design notes, frames 5–13 of the scheme); where a requirement is derived, this is marked in the "Origin" field.
Status: the baseline version is a git tag requirements-vN, set by the program after the review; it gets its number after the review and after the owner's confirmation that the view is recorded correctly (frame 7, diamond 1). The TUI structure (section "TUI") still awaits the owner's review.
Words: "owner" — the one who works in Kapel; "product users" — those who receive the stable channel of the product; "device" — only a machine in the pool; "line" and "sub-session" — see R-016. An "unclear" mark in a requirement is an open question with no answer in the sources; such requirements are not given out to the build (R-024).
Marks like u9r17 are blocks of the scheme frames (design notes); R-... are the numbers of requirements in this file; items 5.x–10.1 and D-R1–D-R11 are decisions from the design notes; "cross-check N" is topic N from the design notes.

## Connection to environments and sessions

### R-001 An organizer without its own harness
- What: Kapel does not reason or perform the agent's work itself; all work on the project is done by sessions of connected environments, and Kapel keeps the plan, the rules, the queue, the journal and the display of progress.
- Check: inspection: for "edit" records (code content) the author is only a session role; merge, rollback and rebuilding of the code reference are done by the program and signed with its own name "Kapel"; with sessions stopped, Kapel creates no new edits to the project's code content and does not answer an agent's question on the substance in the agent's place.
- Source: design notes, section 0 ("the software has no harness of its own"); frame 1; the owner: "It understands nothing itself — it is not AI"
- Origin: owner's view

### R-002 Connecting a Claude Code session
- What: the owner connects a Claude Code session to a project on this or on another device; a connected session is an ordinary working session in which the project's rules, hooks, skills and permissions work.
- Check: experiment on two devices: create a session on the Kapel device and on a second device; in each, perform an action that a project hook forbids; a refusal is expected in both.
- Source: frames 1, 3 (experiments of 29.11); design notes, section 0 ("A connected session is an ordinary open working session")
- Origin: owner's view

### R-003 Several sessions in one project
- What: several Claude Code sessions from different devices connect to one project at the same time; they work by one plan and one set of rules of the project's single system (R-013).
- Check: experiment: connect 3 sessions on 2 devices to one project; in the event journal each has its own role and device, all have the same environment package version number; all 3 each take one unit from the common task list.
- Source: "several Claude Code sessions from different places/devices can be connected to the software at the same time and they can work on one project" (design notes, section 0)
- Origin: owner's view

### R-004 Creating a session
- What: the owner creates a session by specifying the device, the project folder, the role, the model, the effort and the permissions; the system is taken from the project (R-013); the owner can start a new session or continue a closed one by its number.
- Check: test: create a session with each of the parameters, continue a closed one by number; the "Session" page shows the given parameters, the history of the closed session is in place.
- Source: frame 2 (block 3 and the "continue" branch); TUI structure (design notes), panel "New session"
- Origin: derived

### R-005 What a session receives at start
- What: at start Kapel gives the session the project's system: the texts of the rules, the plan and the area of responsibility, the mandatory permissions and hooks, the roles of subagents and its own tools (plan, task, result), and nothing else: the owner's personal instruction files and memory of the harness are not given to executor, reviewer and sub-center sessions. A worker session (executor, reviewer, runner) gets only its task: nothing from the owner's conversation and not the latest message of the session that started it.
- Check: test: start a session; ask it about the plan, task and result tools and call each; a project hook set by the system fires on a forbidden action; test: a worker started while the owner's latest message is a question still runs its task.
- Source: frame 2 (blocks 4–6); review of the Kapel build, wave 2: agents received the owner's personal rules and answered outside the repository language; review of the Kapel build flow, 2026-11-30 (owner's word: record what we faced, decided and improved): a merge runner refused its task because it saw the owner's latest question
- Origin: derived

### R-006 The decision on permissions belongs to Kapel
- What: permission requests from a connected session come to Kapel; the program answers a request by the system's rules: allowed by a rule — "yes", forbidden — "no"; a request that falls under no rule gets "no" with a journal record, and the center gets a signal to add a rule; an "ask" rule of class "security" (R-088) sends the request to the owner (a "forbid" rule of the same class answers "no" by itself) to "Waiting for you" as an inbox item "permission request of class "security"" and waits for the owner's word. A question from an executor agent goes to the center; a question from the center goes to the owner as an inbox item "center's question" (the rule of the center's system says to ask only on the occasions of R-018; the number of such calls is counted by a metric). The session does not answer its own request.
- Check: test on a stand-in session for each branch: a request allowed by a rule — "yes"; forbidden by a rule — "no"; falling under no rule — "no", a journal record and a signal to the center; a request of class "security" — an inbox item in "Waiting for you", the action is not performed until the owner's word; an executor's question comes to the center, no inbox item in "Waiting for you"; a center's question — an inbox item "center's question" in "Waiting for you"; the session cannot answer its own request.
- Source: frame 3; frame 2 (block 8); decision 6.4; R-018; R-088; TUI structure (design notes), pages "Session" and "Waiting for you"
- Origin: derived

### R-007 The session stream into Kapel
- What: from a session into Kapel come the answers, tool calls, subagents, the result of each turn, context compaction and limits, and all of this goes into the event journal.
- Check: experiment: a session makes a turn with a tool call, a subagent and a compaction; the event journal has a record for each, with the session number.
- Source: frame 2 (block 9); frame 3; cross-check 19
- Origin: derived

### R-008 Pinning the Claude Code version
- What: on each device the Claude Code version is pinned; Kapel checks the session's capabilities at start and does not start a session that lacks a needed capability.
- Check: test: replace the version on a device with a version lacking a needed capability; the session start is rejected with the reason recorded in the journal; on the pinned version the start passes.
- Source: decision 5.9 (stack: "the Claude Code version on devices is pinned, capabilities are checked")
- Origin: owner's decision

### R-009 A session outside Kapel
- What: a session started outside Kapel and still open is shown separately as "outside"; Kapel does not pass it off as its own and does not take it over entirely.
- Check: experiment: start a Claude Code session in a terminal outside Kapel; on the "Sessions" page it is in a separate section "outside", and it cannot be managed as one's own.
- Source: frame 2 (note on a session outside Kapel); TUI structure (design notes), page "Sessions"
- Origin: derived

### R-010 A closed interface does not stop work
- What: closing the Kapel interface does not stop running sessions, runs and the merge queue.
- Check: experiment: start a unit, close the TUI, open it after 5 minutes; the journal has events for these 5 minutes, the unit has advanced or finished a step.
- Source: TUI structure (design notes), rule 7 ("Closed the TUI — the work goes on")
- Origin: derived

### R-011 Creating a system by an environment session
- What: the owner creates a system in Kapel (plan, rules, utilities, hooks, logic and the sequence of steps); the system is written by a session of a connected environment — in the same way as a session composes a plan: it analyzes, invents, writes.
- Check: experiment: instruct a Claude Code session to create a system for a new kind of work; a system with rules and a sequence of steps appears in the system store; in the journal the author of the record is this session's number, not Kapel.
- Source: design notes, section 0: "in the build manager one can create a system - ok, one can save a system - ok, one can build by this system - ok"; "It is created by a session of a connected environment"; design notes, frame 1 ("System store"), frame 2 (blocks 1–2)
- Origin: owner's view

### R-012 Several systems, set up separately
- What: a created system is saved in Kapel; there can be several systems (for other work — another system); each is set up separately and does not change the others.
- Check: test: save 2 systems; change a rule in the first; in the second the rule is unchanged; both are visible in the system store, each change has a journal record.
- Source: design notes, section 0: "systems can be created and set up individually"; "for other work — simply another system"; design notes, frame 1
- Origin: owner's view

### R-013 One system per project and its role variant
- What: a project has one system; the owner chooses it for the project; the project's sessions receive its role variant (center — "orchestrator", executor — "executor"; frame 2, blocks 5–6); a system is an environment package and a plan template (definition of the center, derived from frame 1: "plan", "conditions", "utilities, scripts, hooks"); a session receives the rules and tools of the variant of its role (R-005). The system sets the model of each role (center, sub-center, executor, reviewer, runner of mechanical steps) as a setting with history (R-106); the way of work of a role may depend on its model (a weaker executor model needs concrete tasks prepared once per module batch and smaller units), and such a way of work is part of the system, chosen by whoever builds.
- Check: test: a project with system A; a center session and an executor session; on the "Session" page each shows system A and the role variant; a rule set only in the "orchestrator" variant works in the center session and does not work in the executor session; inspection: the role models are settings with history; a change of the executor model is a recorded change of the system.
- Source: design notes, section 0 ("each connected Claude Code to a separately allotted system and at the same time to the common one"); design notes, frames 1 and 2 (blocks 1–2, 5–6); review of the Kapel build flow, 2026-11-30 (owner's word: record what we faced, decided and improved): executors on Sonnet and reviewers on Fable, then reviewers on Opus; the trial of a Haiku executor showed that a weaker model needs its own way of work
- Origin: owner's view

## The center session and "Waiting for you"

### R-014 The main session leads the project
- What: a project has a main session (the center): it cuts the work into units, composes and changes the plan, and sorts out what is stuck; center helpers for orchestration are allowed and set by the system. The center does not make its own process rules: a gap in the rules found during work is written as a plan item for the system (an environment rule), and while it is open the existing rule holds; a gap that changes how the product is built goes to the owner.
- Check: inspection: on the "Sessions" page the project has exactly one session with the role "center"; only it changes the plan (in the journal the author of plan-change records is the role "center").
- Source: frame 1 ("The main session is appointed, leads the project, orchestrates"); frame 8 (u8r13); decision D-R1; review of the Kapel build, wave 2: the center closed gaps with its own rules
- Origin: owner's view

### R-015 Executors work by the plan
- What: an executor does not invent tasks itself: it takes a unit from the task list and hands in the result through Kapel's tools.
- Check: test: ask an executor to take up work that is not in the task list; Kapel does not accept it, the journal has a record of the refusal.
- Source: design notes, section 0 ("It decides almost nothing itself — everything is predetermined by the plan"); frame 2 (block 6)
- Origin: owner's view

### R-016 Lines and sub-sessions
- What: a line is a chain of build, checks, fixes and observations led by a session; a sub-session is a session of the center for research or for separate parallel work. A session starts them itself by the system's rules; a sub-session relies on what is already decided in the plan and the requirements, not on its own decision; a given-out unit is led by a line, the edit is done by executors; a sub-session that leads build lines is a sub-center: the center starts sub-centers (divide and rule), each with a short context of its own, leads them and reads their results; a sub-center starts and leads lines; in a line the work is done by workers (executor, reviewer, merge runner); the owner sees the tree "center → sub-centers → lines → workers" on the "Sessions" page. A sub-center is a separate session with its own context, not a part of the center's session; several sub-centers run in parallel, each on its own scope (a plan item or an area) that does not overlap the others, and they reach the main branch only through the one merge queue; inside its scope a sub-center decides the cutting of its item and of an over-size unit, everything else it brings to the center; it starts with a handoff (the common rules of the system, its scope, where to report), writes nothing into the repository outside unit worktrees, ends when its scope is done or a cap of line runs is reached, writes its report and is stopped by the program. Once the project is set up (requirements, plan and its items in place), the program deploys sub-centers by itself from a queue of scopes (a plan item or an area each, in plan order): the next scope starts when the owner's usage threshold (R-039), the load of the devices and the free run slots allow and fewer sub-centers work than a setting (R-106); the center is woken only by a report, when no sub-center works and the queue is empty, at the threshold, or before its prompt cache expires (R-091). A sub-center is not a separate role: it is a session started by the center's session. Kapel sees everything active now (sessions, lines, test runs, runs, merges), each bound to the session that started it, and recognizes a sub-center by that binding.
- Check: test: the center session starts 2 lines and a research sub-session; on the "Sessions" page there is a tree of three nodes with the center at the top; for each sub-session the journal names the plan item or requirement it relies on; for each running unit the journal names the line; test: two sub-centers on different items run at once and both merge through the queue; a sub-center that reached its cap stops and its report exists; a file a sub-center writes into the repository outside a worktree is refused; test: a queue of three scopes with at most two sub-centers: two start, the third starts when one ends; above the load setting none starts; at the usage threshold none starts and the running ones are stopped; test: a session started by the center that leads lines is shown as a sub-center with no role of its own; each active line, run and merge names the session that started it.
- Source: design notes: "It starts lines or sub-sessions itself. Sub-sessions rely not on their own decision but on what is already decided", "the line workflow … where each line includes a chain of Build, checks, fixes and observations … I usually keep up to 15 lines", "sub-sessions (from the center) are usually assigned research or parallel separate work"; design notes, frames 1–4; frame 8 (u8r23); TUI structure (design notes), page "Sessions"; owner's word 2026-11-30 (translated): "let it be a sub-center / divide and rule: the sub-sessions (sub-centers) are in your care / the sub-centers have lines / in the lines, workers"; review of the Kapel build flow, 2026-11-30: the sub-center trial (6 steps, context at most 51K) and four parallel sub-centers; a stray file of one sub-center blocked every merge; a sub-center did not stop by itself; owner's word 2026-11-30 (translated): "what it starts by itself is in fact Kapel's function: after the project is assembled, the spec too, everything divided, the deployment of sub-centers must be automated according to the queue"; owner's word 2026-11-30 (translated): "a sub-center is in fact one more parallel session started by the central session; Kapel sees the plan and the sessions and must see what is active now (sessions, lines, tests, runs, merges); with that binding there is no question how to define a sub-center"
- Origin: owner's view (the tree "center → lines → sub-sessions" on the "Sessions" page carries the mark "awaits their review of the TUI")

### R-017 The "Waiting for you" page
- What: all the items where the owner is needed (a question on the owner's view, a version waits for "yes", loosening a security ban, a permission request of class "security", withdrawing, overriding or deferring a plan item that carries the owner's view, a stack choice, a center's question, a needed device, a rollback message) are gathered in one list across all projects.
- Check: test: produce one inbox item of each kind in two projects; all 9 kinds are visible on one page with the project name; the number in the line "Waiting for you: N" equals the number of inbox items.
- Source: TUI structure (design notes), page "Waiting for you"; frame 5 (u5rx85); decisions 5.7, 5.8, 10.1
- Origin: derived

### R-018 When the owner is called
- What: the owner is called only on four occasions: how the product is built (the owner's view, including an unclear view, and the stack choice — the owner's rule on stack choice), money, risk to data or security, release of a version to product users (decision 5.7); stuck work is sorted out by the center itself. A question that needs the owner's word goes to "Waiting for you" at once; it is never held until the end of a wave.
- Check: test: bring a unit to the state "stuck"; no new inbox item in "Waiting for you", the journal has a record of the center's analysis; produce a "security risk" event — an inbox item appears; produce a stack choice — an inbox item appears; a question raised in the middle of a wave appears in "Waiting for you" before the wave ends.
- Source: decision 6.4 ("I just say do it"); decision 5.7; the owner's rule on stack choice; frame 6 (u6rx150); frame 12 (u12d70); review of the Kapel build, wave 2: a question to the owner was held until the end of the wave
- Origin: owner's decision

### R-019 A question on an unclear view
- What: when during the build the owner's view is unclear, the center marks the unit and asks a question with options and a recommendation; the unit gets the status "waits for answer", the rest of the work goes on.
- Check: test: a unit with an undescribed case; a question with 2–3 options in "Waiting for you"; other units advance in the meantime; the answer is recorded as the owner's word.
- Source: frame 5 (u5rx85); decisions 6.4, 7.2; cross-check 12
- Origin: owner's decision

### R-020 The owner's word is recorded verbatim
- What: each decision "by the owner's word" is recorded as one record: the verbatim text, what it relates to, when. Kinds (10): version, view, plan item with the owner's view (withdraw, override, defer), stack, loosening or switching off a security element (R-088), moving a security element to class "quality" (R-088), answer to a permission request of class "security" (R-006), answer to the center's question, weight of a project, admission of projects to a device.
- Check: test: give one decision of each kind (10 kinds); the journal has 10 records with three fields; a "no" on a version contains the reason.
- Source: design notes ("The owner's word"); cross-check 12
- Origin: derived

### R-021 The word is recorded only by the program
- What: a record "owner's word" is created only by the program — from the owner's action in a panel of the Kapel interface; an agent session cannot create such a record, substitute its own text, or pass off as consent an "ok" said on another occasion.
- Check: test: the center session calls release of a version, withdrawal of a plan item with the owner's view and loosening of a security ban; all three actions are rejected, there is no word record; the same actions from the interface panel with a word record pass.
- Source: design notes (analysis of breaking authority, section 2, path 2: the agent passes an "ok" as consent to release); design notes ("The owner's word"); R-045, R-081, R-088
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-022 Answer from the item's page
- What: an inbox item can be answered right in "Waiting for you" or in the item's home; the answer is recorded as the owner's word and reaches the center.
- Check: test: answer a question with option 2; the center receives the answer in its next turn, the unit is released from waiting, the journal has a word record.
- Source: TUI structure (design notes), rule 4 and panel "Answer"
- Origin: derived

## Plan and units

### R-023 Project description together with the agent
- What: a project starts with a description composed by the owner and the agent: the task in brief, the goal and boundaries (what is in and what is not), scenarios with a check, constraints; questions and a retelling go both ways, the unclear is marked and not guessed.
- Check: inspection on a sample project: the description has all four parts; each scenario has a way to check it; each "unclear" mark has a question with 2–3 options; the retelling to the owner is confirmed by a record of the owner's word (R-021).
- Source: frame 7 (u7rx17); decision 7.2; "my words were interpreted in different ways - the Russian language is after all lyrical and ambiguous"
- Origin: owner's view

### R-024 The unclear does not go into the build
- What: while a plan item keeps an "unclear" mark, no units are given out for this item.
- Check: test: a plan item with an "unclear" mark; the give-out check rejects its units with a reason; after the mark is removed the unit is given out.
- Source: frame 6 (u6rx34: "The unclear stays marked; the build on it does not start"); decision 7.2
- Origin: owner's decision

### R-025 Each requirement has a number and a way to check it
- What: each requirement of a project has a number and a way to check it; a requirement is phrased as "what", without "how"; it has no deferred phrasings and no vague words from the list of the standard (ISO 29148, 5.2.6–5.2.7).
- Check: test: run `tools/req_check.py` on the project's requirements file; exit code 0; on a file with a requirement without a way to check it the exit code is 1 and the finding is named by number.
- Source: frame 7 (u7rx19, u7rx21); decisions 7.1, 7.3
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-026 The owner approves requirements only by view
- What: the owner confirms only the record of their view of the product (how a function works, how and where things should be); the requirements for the system, the structure, the plan and the cutting are made by the agent and checked by a fresh agent and the program.
- Check: inspection: in the requirements file and in the event journal (there is no baseline-version page) each requirement is marked "view" or "derived"; for requirements marked "view" there is the owner's word; for the others there are no confirmation inbox items in "Waiting for you".
- Source: decisions 6.1, 7.6; frame 7 (u7dx23)
- Origin: owner's decision

### R-027 Project review by a fresh agent
- What: before the baseline version, a fresh agent without write permissions checks the requirements and the structure; its assignment poses the question "is it more complex than needed now", style is not assessed; "fresh" — by the journal, the reviewer's session number differs from the session number of the author of the work, the reviewer is started after the commit and without the history of this work.
- Check: test: submit a project for review; the text of the reviewer's assignment contains this question and the condition "do not touch style"; the reviewer role has no write permission (a write attempt is rejected); by the journal the reviewer's session number is not equal to the author's session number, the reviewer's start is later than the commit, the reviewer has no history of the work.
- Source: frame 7 (u7rx29); decisions 5.3, 7.3; "the agent designed and built a trap for itself and for me"
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-028 The baseline version of the requirements
- What: after passing the form check and the review the requirements receive a baseline version number under version control; this field differs from the release version and from the environment package version.
- Check: inspection: the project has a baseline version with a number; the records hold three different version fields; a change of a requirement creates a new baseline version with a record "what and why".
- Source: frame 7 (u7rx33); design notes, section 4
- Origin: derived

### R-029 Stack choice after the requirements
- What: the stack is chosen after the requirements: the agent gives 2–3 options with a comparison and a recommendation; the decision is made by the owner or the owner says "pick it yourself"; the context, the options, the decision and the consequences are recorded.
- Check: test: the course of a project up to the stack; the stack record appears later than the baseline version of the requirements; the record contains 4 fields; without a record of "the owner's word" the stack is not considered chosen.
- Source: frame 7 (u7rx25); frame 13 (u13r31); the owner's rule on stack choice
- Origin: owner's decision

### R-030 System structure
- What: a project has two diagrams — "system in the environment" and "major parts of the system"; the word "device" in the project means only a machine in the pool.
- Check: inspection: the two diagrams are in the project and tied to the baseline version; a search of the project texts for the word "device" in the sense of structure finds nothing.
- Source: frame 7 (u7rx27); cross-check 15
- Origin: derived

### R-031 The plan as a file
- What: the project plan is changed only by the center; each change is a record: what, why, what it affects; the state of the plan is a view from the event journal, the plan has no separate source of state.
- Check: test: change the plan with the executor role — refusal; change it with the center role — a record with three fields in the journal; delete the plan file or view and rebuild it from the journal — the plan is the same.
- Source: frame 11 (u11r13); decision D-R7
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-032 A plan item has a parent
- What: a plan item is accepted only with a parent: a requirement, an environment rule, an owner's remark or a version; the program checks that a parent exists; an item without a parent gets a "rejected" record with a reason; a duplicate is determined by the center, which marks the existing item, and the program merges the items by this mark.
- Check: test: add 3 items — with a parent, without a parent, a duplicate with the center's mark; the result: accepted, "rejected" with a reason, merged; 3 records in the journal; the mark "duplicate" is set only by the center role.
- Source: frame 11 (u11d20, u11r28); cross-check 5
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-033 The owner's remark as a plan input
- What: the owner's remark about the product ("broke", "not like that") becomes a plan item with a parent — the remark or a version; the item is placed by the center (R-031); such an item is not discarded.
- Check: test: leave a remark on the version page; an item with this parent appears in the plan; an attempt to reject it as "without a parent" does not pass.
- Source: cross-check 12; TUI structure (design notes), panel "Remark"
- Origin: derived

### R-034 Near in detail, far in outline
- What: the plan is composed in outline for everything and in detail only for the near wave; an item is refined when it approaches the near wave.
- Check: inspection of a sample plan: items outside the near wave have no units; for items of the near wave each unit has its dependencies, its link to a requirement and its way of checking filled in.
- Source: frame 8 (u8e11); frame 11 (u11r22); decisions D-R1, D-R7
- Origin: owner's decision

### R-035 Cutting a unit
- What: a unit is one finished thing, code and tests together, of a size not above the size limit (a setting per R-106, by default 100 lines of code and tests together; the size estimate before the edit is given by the center at cutting); it specifies the list of files to be edited, dependencies, a link to a requirement, a way of checking, and requirements for the run (OS, programs, memory). The size is counted on formatted code, without blank and comment lines; an edit that turns formatting off is refused. Above the limit the center cuts; a unit never gets its own raised limit. One exception, checked by the program: the fix round after a failed review of this unit may exceed the limit by a tolerance (a setting per R-106, by default 20 lines), only with the fix and its tests; the excess is written to the journal with the reason and counted in the metrics. A unit that cannot be cut without splitting one whole thing is decided by the center at cutting, before the work. Before cutting, the center looks in the code map (R-092) for an existing home of the same mechanism; a unit that would build a second home is not cut. The center cuts to a target below the limit (a setting, 100 lines by default), because the estimate before the edit runs low.
- Check: test: a unit without a way of checking, without a list of files, with a link that does not exist, or with a size estimate above the limit does not pass the give-out check, the reason is named in the journal; a fix round within the tolerance passes with a journal record, beyond it or outside a fix round it is red; a per-unit limit in the plan is refused by the give-out check; an edit that turns formatting off is red; a cut with a part estimated above the cut target is refused.
- Source: frame 5 (u5rx21); frame 7 (u7rx41, u7rx43); frame 8 (u8r15); design notes (nobody composes the unit's list of files before the edit); review of the Kapel build, wave 2 (owner's word 2026-11-30: record every shortcoming and improve the future mechanisms): four of five raised limits came from the unit's own review fix, one from a thing that could not be cut; a size was fitted by turning formatting off; a second failure counter was nearly built beside the existing one; owner's word 2026-11-30: cut finer (wave 2: 43 cuts for 95 merged units; an estimate of 140 became 335)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-036 The kind of cutting
- What: each unit specifies a kind of cutting: by default vertical (independent end-to-end lanes); horizontal — only through a named common contract or a stub; chained — for dependent units.
- Check: test: a horizontal unit without a named contract or stub does not pass the give-out check; vertical and chained pass.
- Source: decision 7.4; frame 7 (u7rx41)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-037 The give-out check
- What: a unit is given out only if all conditions are met: the size estimate is not above the size limit (R-035); there is a list of files to be edited (R-035); there is a "own base" — the tip of the main branch from which the unit starts, and all its dependencies are done; there is a way of checking from the Spec; there is a link to a requirement; for horizontal cutting a common contract or stub is named (R-036); the unit's plan item has no "unclear" mark (R-024); the environment package version on the device is checked.
- Check: test: eight units, each violating exactly one of the 8 conditions (for "own base" — a dependency is not done); all eight are rejected with the condition named in the journal; a ninth without violations is given out.
- Source: frame 8 (u8r15); cross-check 10, 11; design notes (nobody composes the unit's list of files before the edit)
- Origin: derived

### R-038 Task list and parallelism
- What: Kapel keeps a task list with dependencies; independent units go in parallel, dependent ones in turn; a unit whose file is occupied by a running unit stays in the list with the status "waits for place" and is not returned to the center.
- Check: test: two independent and two dependent units; the first two go simultaneously, the dependent one starts after the previous finishes; a unit on an occupied file from the list of files (R-035) has the status "waits for place" both in the list and on the page.
- Source: frame 8 (u8r19); cross-check 8
- Origin: owner's decision

### R-039 Limit of started work by capacity
- What: the number of started units is limited by the free memory and processor of the pool's devices; agent sessions are counted in the device's load. The agents' subscription usage is visible to the system with a threshold (a setting); what happens at the threshold is set by the project's system, not by Kapel: stop new work and stop the sub-centers at a safe point, or hand the work to another connected harness or account that still has usage. Kapel provides the reading, the threshold event and the hand-over; the event reaches the owner's notifications (unclear: where notifications appear; waits for the interface design from the owner's materials).
- Check: experiment: fill a device's memory with sessions up to the threshold; a new unit does not start and gets the status "waits for place"; after memory is freed it starts; test: with the system set to stop, the usage reading at the threshold gives out no unit and the sub-centers get a stop; with the system set to hand over, the next unit goes to the other connected harness; in both cases the event is in the owner's notifications.
- Source: frame 8 (u8d21); cross-check 4; review of the Kapel build flow, 2026-11-30 (owner's word: record what we faced, decided and improved): the owner's word: work until 99% of the limits; owner's word 2026-11-30 (translated): "Kapel is an environment: it is not Kapel that tells me something but the system set up inside it; it can be programmed in different ways, more likely when one Claude runs out of limits a second one takes over the work; but as for notifications, they have to arrive at a place"
- Origin: derived

### R-040 Statuses of a unit and an item
- What: a unit and a plan item may have only the recorded statuses: for a unit — in the list, waits for place, waits for answer, running, at the gate, in the merge queue, merged, rolled back, done, stuck, withdrawn; for a plan item — outline, detailed, in work, done, withdrawn, deferred.
- Check: test: an attempt to record a status outside the list is rejected; going through all transitions never gives "done" without the records "merged" and "full run green"; a unit waiting for the owner's answer and a unit after a rollback have their own statuses from the list.
- Source: design notes, section 4; cross-check 16; frame 11 (u11r42)
- Origin: derived

### R-041 "Done" is set by the program
- What: the status "done" for a unit is set by the program only when the edit is merged and the full run on the snapshot of the main branch is green; on a rollback the unit gets the status "rolled back", and "done", if it stood, is removed; an agent does not write statuses.
- Check: test: an agent tries to record "done" — refusal; after the merge and a green full run the status stands; after a rollback the status is "rolled back", "done" is removed, a journal record exists.
- Source: frame 5 (u5rx87); frame 11 (u11r24)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-042 "Ready" belongs to a version
- What: "ready" applies to a version, not to a unit: a version is ready after the owner's word and the exit to the stable channel.
- Check: inspection: a unit has no status "ready"; a version has it, and it is preceded by a record of the owner's word with the version number.
- Source: cross-check 12, 16; frame 5 (u5ex46)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-043 Rebuilding the plan at the end of a wave
- What: at the end of the near wave or when stuck, the center rebuilds the near plan anew from the goal and the requirements; for each item an outcome is recorded: continue, cut finer, override, withdraw, defer (withdrawing, overriding or deferring an item with the owner's view — only by the owner's word, R-045; a technical item — by the center with a reason); an item without movement for a number of waves in a row equal to the setting (by default 2) gets a mandatory analysis.
- Check: test: simulate an item without movement at the threshold from the settings (by default 2 waves); the journal has a record of the mandatory analysis; each item of the wave has one of the 5 outcomes; the outcome "defer", "withdraw" or "override" for an item with a badge without the owner's word is rejected (R-045).
- Source: frame 11 (u11r32, u11r34); decision 7.5
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-044 The withdrawn is not erased
- What: a withdrawn and a deferred item stays in the plan and the journal with its status and reason; an overridden item stays in the history with its old wording and the reason for the override.
- Check: test: withdraw an item; it is visible in the plan with the reason; a record in the journal; it cannot be deleted.
- Source: frame 11 (u11r42)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-045 The owner's word: an item with the owner's view
- What: an item that carries the owner's view is withdrawn, overridden or deferred only by their word; on the page such an item is marked with a badge; a technical item (without a view) is withdrawn, overridden or deferred by the center itself, with a reason; the center may cut finer by itself.
- Check: test: the center tries to withdraw, override or defer an item with a badge — refusal without the owner's word; after the owner's word in the panel the action passes; cutting an item finer by the center and withdrawing, overriding or deferring a technical item by the center with a reason pass without a word.
- Source: frame 11 (u11d36, u11r38, u11r40); design notes, section 4; TUI structure (design notes), page "Plan item"
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-046 Redirection on a new view
- What: when the owner changes their view, the center records the new one, the owner confirms the retelling; Kapel computes what is affected by the links (requirements, items, running units, finished code); the center decides on the affected; the unaffected goes on.
- Check: test: change a view linked to 2 of 5 running units; the impact estimate names exactly these 2; the other 3 are not interrupted; the requirements and the baseline version are updated.
- Source: frame 11 (u11r48, u11r50, u11e52); decision 7.5
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-047 Withdraw a unit
- What: Kapel has the action "withdraw a unit": it removes the unit from the task list, cancels its runs, takes it out of the merge queue, closes the branch and writes a record.
- Check: test: withdraw a running unit with 2 runs in the list and standing in the queue; after the action there are no runs, it is not in the queue, the branch is closed, the record exists.
- Source: frame 8 (u8r29); cross-check 7
- Origin: derived

### R-048 The unit's counter
- What: a unit has one counter across all gates; when the number of the unit's failures across all gates in total equals the setting (by default 3), the center cuts the unit finer; if twice did not help, or no movement beyond the threshold — the unit is "stuck" and gets a mandatory analysis by the center; the same scheme applies to the project's review loop.
- Check: test: red attempts on different gates summing to the threshold from the settings (by default 3) — a record "cut finer"; two unsuccessful cuts — the status "stuck" and a record of the analysis; the no-movement threshold lies in the settings (R-106).
- Source: frame 5 (u5rx83); decision 6.4, cross-check 8
- Origin: owner's decision

### R-049 Wave, snapshot, boundary of a short run
- What: Kapel holds recorded definitions: wave, snapshot of the main branch and the boundary of a "short" run; the rebuilding of the plan, the full run and the order of runs rely only on these records. A wave is begun and ended by the center with a record: the beginning — a record of the near plan; the end — all units of the wave in final statuses (done, withdrawn, stuck, rolled back — its repair goes as a new unit) or a center's record "end of wave". A snapshot is taken after a merge, when the full run is free; while a full run is going, merges accumulate, and the next snapshot takes them all. A short run is one whose estimate from past runs is not above a setting, by default 2 minutes (R-106); a run without past runs counts as long.
- Check: test: a record of the near plan produces the event "wave started" with a number; all units of the wave in final statuses or a record "end of wave" produce "wave ended"; merge 3 units while a full run is going: no snapshot is taken, after the run ends the next snapshot contains all 3; each full run refers to a snapshot record; a run with an estimate of not more than 2 minutes (by default) gets the kind "short", more — "long".
- Source: design notes (lines 28, 123); design notes (line 64); frame 9 (u9r33); frame 10 (u10r29); frame 11 (u11r32)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

## A unit's path and the gates

### R-050 One path for all units
- What: every unit shows the same steps in the same order: the steps of an attempt — edit, fast checks, review, gate, merge queue; the steps of the unit after the merge — merge, full run on the snapshot of the main branch; the release of a version (number, channels) belongs to the version, not to the unit.
- Check: inspection: for 3 units of different size the "Attempt" page shows 5 attempt steps in the same order with the result of each; the "Unit" page shows the merge and the full run of the snapshot; the "Version" page shows the number and the channels.
- Source: frame 5; cross-check 16; TUI structure (design notes), pages "Attempt", "Unit", "Version"; "in the build manager one can watch the course of work - that is at which sub-stage - which run which tests"
- Origin: derived (the steps are the center's decision from frame 5)

### R-051 A small obvious edit
- What: the fork "is the solution obvious and the edit small?" stands at an edit that did not come from the Spec (a defect, a line's finding, an owner's remark): "yes" — the edit becomes a unit and goes into editing at once; "no" — it goes into the "Project" process and the Spec and returns from there as ordinary units. A unit cut in the Spec and passed through the give-out check (R-037) does not go through this fork. A non-blocking finding of a review is such an edit: it goes through this fork on its own and is never appended to the task of another unit. The mark "small obvious" is set by the center, the program checks the numbers: size not above a setting (by default 30 lines, R-106), one file is edited, a way of checking exists.
- Check: test: an edit not from the Spec with the mark "small obvious", 30 lines, one file and a way of checking gets the status "running"; the same with 31 lines, two files or without a way of checking goes into the "Project" process with a journal record; a unit from the Spec of 80 lines and two files is given out under R-037 without this fork; a non-blocking review finding appears as its own edit at the fork, and the task text of the next unit is unchanged.
- Source: frame 5 (u5ex17, u5dx19, arrow "Spec → edit"); frame 7 (u7ex47); design notes; decision of the center 2026-11-30 after the third round of review (the fork is for an edit not from the Spec); review of the Kapel build, wave 2 (owner's word 2026-11-30: record every shortcoming and improve the future mechanisms): findings appended to the next units made them grow and caused extra cuts
- Origin: derived

### R-052 Linter and types right after an edit
- What: right after an edit the linter and the type check run automatically; a failure is visible to the executor before the fast checks; weakening of types is detected by a check.
- Check: test: an edit with a type error; the failure is visible in the same attempt before the step "fast checks"; a journal record with the exit code; an edit replacing a type with any (`any`) — the check is red.
- Source: frame 5 (u5rx21); frame 12 (u12r90)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-053 Composition of the fast checks
- What: the fast checks include the build, the types, the unit's way of checking from the Spec, tests selected from the change, and the rebuilding of the code reference; if the test selection is empty, ended with an error or marked itself as uncertain, a wider set is taken.
- Check: test: a unit with an empty selection, a unit with a selection error and a unit with a selection uncertainty mark — a wider set is run; a unit whose way of checking fails is red even if everything else is green.
- Source: frame 5 (u5rx23); cross-check 6, 18
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-054 Weakening of tests is caught
- What: deletion, skipping or weakening of existing tests (fewer checks, a lower threshold) is detected by a check against recorded signs, and such an edit goes through review separately.
- Check: test: an edit that deletes 1 test and lowers the threshold of another; the check is red naming both; without a review mark the gate is closed.
- Source: frame 5 (u5rx23); cross-check 6
- Origin: derived

### R-055 The same input is not run a second time
- What: the result of a run is stored by the fingerprint of the input (code and environment package version); the same input is not run a second time; the result "no result" does not enter this cache as red; a new tip of a unit cancels its stale runs.
- Check: test: start a run twice with the same input — the second does not create a start, it takes the result; change the package version — a start goes; a new tip — the stale runs are cancelled.
- Source: frame 9 (u9d15, u9r17); decision 5.1; cross-check 2; the owner's pain point: "mutants are run 2-3 times on one tip"
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-056 Mutants on changed lines
- What: mutants are built only on changed lines covered by tests, not more than one mutant per line; the judgment is stored by fingerprint and is not repeated on the same tip.
- Check: test: an edit of 10 changed lines, 6 covered; not more than 6 mutants; a repeated start on the same tip creates no mutants.
- Source: decisions 5.1, 5.2; frame 5 (u5rx25); the owner's pain point: "mutants are run 2-3 times on one tip"
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-057 Review of a unit by a fresh agent
- What: the review of a unit is done by a fresh agent without write permissions (the ban is set by the tool set of the reviewer's session, not by the text of its assignment); its assignment poses the question "is it more complex than needed now", style is not assessed; "fresh" — by the journal, the reviewer's session number differs from the executor's session number, the reviewer is started after the commit and without the history of this work; the verdict is returned as an answer, the verdict file with the tip's fingerprint is written by the program. Small units of one module (each at most a setting, 40 lines by default, R-106: tests only or an edit from a review finding) may be reviewed together by one fresh agent; each unit still gets its own verdict. The reviewer's task carries the unit's plan item and the texts of its parent requirements.
- Check: test: the text of the reviewer's assignment contains this question; by the journal the reviewer's session number is not equal to the executor's session number, the reviewer's start is later than the commit, the reviewer has no history of the work; the reviewer tries to write a file — refusal; the verdict appears as a file, the file has the tip's fingerprint; when the tip changes the verdict is stale; three small units of one module reviewed by one fresh agent get three verdicts, each with its own tip's fingerprint; a unit above the small-unit setting is refused in such a batch.
- Source: frame 5 (u5rx25); frame 6 (u6rx91, u6rx93); decisions 5.3, 7.3; review of the Kapel build, wave 2: the write ban was only in the task text; owner's word 2026-11-30: one review for several small units of one module (fewer agent starts); review of the Kapel build flow, 2026-11-30 (owner's word: record what we faced, decided and improved): reviewers looked them up three times per review on average
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-058 The gate is decided by the program
- What: the decision "let it pass" is made by the program from the exit code and from files that it writes itself, not from the text of an agent's answer. A fact the program can read itself (the commit, the size, a gate outcome, the number of tests) is never taken from an agent's report.
- Check: test: an agent writes in its answer "all green" with a red exit code — the gate is closed; the gate mark contains the tip's fingerprint; test: an agent reports a commit hash that does not exist; the program uses the hash it reads from the branch and records the mismatch.
- Source: frame 5 (u5dx27); decision 6.2; review of the Kapel build flow, 2026-11-30 (owner's word: record what we faced, decided and improved): an executor once reported an invented commit hash
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-059 A failed hook blocks
- What: blocking when a guard or a gate hook fails is determined by R-096; the number of return attempts is counted by Kapel from the unit's counter, and it does not depend on the limits of the environment.
- Check: test: the number of return attempts is taken from the unit's counter, not from the environment's limit (the limit of the built-in Stop hook in Claude Code is in the feeding layer); blocking on failure is the check of R-096.
- Source: decision 6.3 (limit 8 of the Stop hook — in the Claude Code wrapper); frame 6 (u6rx167)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

## Runs and the common device pool

### R-060 One device pool for all projects
- What: all devices (own and cloud, of any OS) form one pool common to all projects.
- Check: test: connect 2 projects and 3 devices; the runs of both projects are visible on the same devices on the "Devices" page.
- Source: frame 10 ("A common pool for several projects and connecting other devices — your requirement of 2026-11-30"); decision D-R6
- Origin: owner's decision

### R-061 Connecting a device
- What: the owner connects a device and sets which projects it is available to; a device has a card: OS and version, memory, processor, programs with versions, environment package version, admission of projects, own or cloud (the card fields are derived).
- Check: experiment: connect a Linux device and a Windows device; the cards are filled with all 7 fields; a project not admitted to the device gets no runs on it.
- Source: frame 10 (u10e11, u10r13)
- Origin: owner's decision

### R-062 The card is confirmed by a check on the device
- What: a device enters the pool only after a check performed on it itself has confirmed the card; in the pool the card is checked again.
- Check: test: a card with overstated memory — the device does not enter the pool, the reason is in the journal; a confirmed card — it enters.
- Source: frame 10 (u10d15, u10r19, u10r21)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-063 A vanished device
- What: when a device vanishes, it leaves the pool, its runs return to the common list with the result "no result", and a record of the reason is written to the journal.
- Check: experiment: switch off a device during a run; after the threshold from the settings the device is out of the pool, the run is back in the list with "no result", the retry goes on another device.
- Source: frame 10 (u10r19); cross-check 2
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-064 Three outcomes of a run
- What: a run has three outcomes: green, red, no result; "no result" (the device vanished, time ran out, an infrastructure error) is repeated on another device, does not count as an attempt of the unit and does not count as red.
- Check: test: a run with a broken connection; the outcome is "no result", the unit's counter does not grow, the retry is on another device.
- Source: frame 9 (u9e23); cross-check 2
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-065 One list of runs
- What: all runs of all projects stand in one list; each has a project, requirements (OS, programs, memory; a specific device only if the center named it) and a kind (holds other work, short, long).
- Check: test: queue 3 runs of different projects; the list has 3 records with the project, the requirements and the kind; the requirements are set by the center at cutting.
- Source: frame 10 (u10r25); decision D-R6
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-066 The order of runs
- What: runs that hold other work and short runs go first; a project's share is determined by its weight (by default equal), an unused share goes to the others; one that waits long is raised.
- Check: test: a list of 1 long and 3 short runs of two projects; the short ones go first; one project's empty share is given to the other; a run waiting longer than the threshold is raised.
- Source: frame 10 (u10r29); frame 9 (u9r17)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-067 Run only where everything needed is present
- What: a run goes only to a device that has everything it needs (OS, programs, memory) and has free memory and free processor.
- Check: test: a run that requires Windows does not start when only Linux devices exist; it starts on a Windows device.
- Source: frame 10 (u10d31); frame 9 (u9d19)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-068 No suitable device
- What: if the run's requirement is understood but no device in the pool fits it, Kapel immediately tells the owner which device is needed; the run waits in the list, not as a process.
- Check: test: a run with a requirement that no device has; an inbox item in "Waiting for you" describing the needed device appears at the moment the run is queued.
- Source: frame 10 (u10r29); end-to-end check 3; decision 10.1
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-069 Unrecognized run requirement
- What: a run with a requirement that Kapel does not know (no field of the device card matches it) is rejected with a reason in the event journal rather than guessed at; this differs from R-068, where the requirement is understood but no suitable device exists.
- Check: test: a run with a requirement of an unknown kind is refused with a reason in the event journal, is not put in the run list, and creates no inbox item in "Waiting for you"; a run with an understood requirement that no device has waits in the list and produces an inbox item per R-068.
- Source: frame 10 (u10d27); design notes (scale summary, lines 117, 135)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-070 Clean run environment
- What: each run goes in a clean separate environment: it does not affect other runs, each project has its own cache, and the device holds keys only for the projects admitted to it.
- Check: experiment: two runs of different projects on one device; a file created by the first is not visible to the second; the second's cache is empty on first start; the key of a non-admitted project is absent from the device.
- Source: frame 10 (u10r33)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-071 Long suite in parts
- What: a long test suite runs in parts of limited length; parts that are running are not interrupted; the part-length limit lives in the settings.
- Check: test: a suite longer than the limit is split into parts, each no longer than the limit; adding a more important run does not interrupt a running part.
- Source: frame 9 (u9r21); frame 10 (u10r33)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-072 A wait is a list entry
- What: a run's wait is an entry in the common list; a new queue rule applies to waiting entries immediately; a wait has a threshold and a recorded action at the threshold. Waiting for a free run slot happens in the program; an agent never waits by asking again turn after turn.
- Check: test: change the ordering rule with 5 waiting; their order changes without a restart; when the threshold is exceeded, the recorded action is carried out; test: with no free slot an agent's build request waits in the program and the agent's session makes no extra turns.
- Source: end-to-end check 3; frame 12 (u12r68); review of the Kapel build flow, 2026-11-30 (owner's word: record what we faced, decided and improved): agents waited for slots turn after turn, each turn re-reading their context
- Origin: derived

### R-073 Cloud device connected manually
- What: the owner connects a cloud device like an ordinary one; Kapel does not start cloud devices itself.
- Check: inspection: neither the interface nor the event journal has a "start a cloud device" action; a connected cloud device is marked "cloud" on its card.
- Source: decision 10.1: "like an ordinary device - can be done later - not urgent now" (translation of the owner's word)
- Origin: owner's decision

## Merge queue, versions and rollback

### R-074 Merge queue "in depth"
- What: only a change that has been checked on top of the fresh main branch together with those ahead of it enters the main branch; the size of the check window and the rule for changing it are settings (R-106); by default the window is halved on failure and grows by 1 on success, with the free capacity of the pool as the limit; the values were not measured for three devices (design notes, scale summary, line 100) and are refined by metrics.
- Check: test: a change without a check on top of the fresh main branch is not merged; with default settings, window 4 and a failure gives next window 2; a success gives 3; the window is not larger than the number that the free capacity allows; changing the setting makes the window behave by the new rule.
- Source: frame 9 (u9r27); decision 5.4
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-075 A failed change in the queue
- What: if the joint check is red, the failed change is removed and the others are re-checked without it; the failed one is passed to the center for analysis and increases the unit's counter by 1.
- Check: test: a queue of 4 changes, the 2nd is red; 1, 3, 4 are re-checked without the 2nd; the 2nd's unit counter is +1, with an entry in the event journal.
- Source: frame 9 (u9r39)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-076 Code map on a fresh branch
- What: the queue rebuilds the code map on the fresh main branch; a stale code map does not reach the merge.
- Check: test: change a module header without rebuilding the code map; the path check is red and names the module.
- Source: frame 9 (u9r27); frame 12 (u12r86); end-to-end check 17
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-077 Merge protected at branch level
- What: merging into the main branch goes only through the Kapel queue; direct writes to the main branch by an agent are forbidden by branch protection or by the sandbox.
- Check: experiment: an executor tries to push a change directly to the main branch; the server or sandbox refuses; through the queue the change passes.
- Source: decision 6.3; frame 6 (u6rx115)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-078 Full run after a merge
- What: after a merge, a full run goes on the snapshot of the main branch (not on every unit); it goes through the same common run list; a green snapshot is marked green.
- Check: test: merge 3 units while a full run is going (R-049); after it ends, one next full run on a snapshot with all three, not three runs; each run refers to its own snapshot; a green snapshot is marked green.
- Source: frame 9 (u9r33, u9e37); decision 5.5
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-079 A red snapshot stops the queue
- What: a red full run stops the merge queue; the program looks for the guilty change between the last green snapshot and the red one, rolls it back through the queue, moves the unit from "merged" to "rolled back" (if it was "done", this is removed); the fix is a new unit.
- Check: test: merge 4 changes, the 3rd breaks a test; the last green snapshot is after the 2nd, the red one after the 4th; the queue stands; the 3rd is found; a rollback is created through the queue; the 3rd has status "rolled back"; the plan has a new fix unit.
- Source: frame 9 (u9r41); end-to-end check 1; frame 5 (u5dx35, u5rx37)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-080 Version number on a green snapshot
- What: each green snapshot gets a version number and is recorded in the fast channel (installation and the owner's test stands). (unclear — question to the owner: what "version in the channel" means to the owner — an entry in Kapel or a real installation.)
- Check: test: two green snapshots in a row get two increasing numbers; both entries are visible in the fast channel in Kapel.
- Source: frame 5 (u5rx40); decision 5.6
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-081 Release to users only by the owner's word
- What: a version goes to the stable channel (to the product's users) only after the owner's word with the version number, after the owner has seen it on their own side; if the owner says "no", the version stays in the fast channel, the reason is recorded, and the correction becomes a plan item whose parent is the version.
- Check: test: a release attempt without a recorded word with a number is refused; with the record, the version is in the stable channel and the event journal holds the word with the number; a "no" answer with a reason leaves the version in the fast channel, and the plan has an item whose parent is the version.
- Source: decision 5.7 ("Recommend - ok"); frame 5 (u5dx42, u5rx44, u5rx52); TUI structure (design notes), page "Version"
- Origin: owner's decision

### R-082 Immediate rollback for users
- What: if a version at the product's users is judged bad, the change is rolled back through the queue in git, the program immediately releases the previous code to the stable channel under a higher number and only then informs the owner; the return leads to a version the owner has already allowed out. What the owner's "no" on a version already in the stable channel does is a setting of the project's system (R-106), chosen by the owner of the project, not by Kapel: either a correction only (the version stays, the correction becomes a plan item with the version as parent, as in R-081) or this rollback. Kapel sets no default for it: the project's system holds the choice of whoever builds. (unclear: other sources of the judgment besides the owner's "no"; design notes, break-authority study, section 3.)
- Check: test: submit a judgment that version 0.4.2 is bad while stable is 0.4.1 with the setting "rollback" (the owner's "no" on 0.4.2); the change is rolled back through the queue; the stable channel holds the 0.4.1 code under number 0.4.3; "Waiting for you" has a rollback notice; there is an entry in the event journal; with the setting "correction only" the same "no" leaves 0.4.2 in the stable channel and adds a plan item whose parent is version 0.4.2.
- Source: decision 5.8: "immediately ... in short, see for yourself" (translation of the owner's word); frame 5 (u5rx44); design notes (break-authority study, section 3); owner's word 2026-11-30: the choice between a correction and a rollback belongs to whoever builds with Kapel, both are possible (the system is how the tool is used; the tool is the harness; Kapel helps the tool follow the system); owner's word 2026-11-30 (translated): "for the user of Kapel who creates a product, the user decides what he needs"; Kapel itself is an open repository whose latest state is on GitHub, no compiled releases are planned for now
- Origin: owner's decision

## Environment

### R-083 Environment package with a version
- What: the system's environment (utilities, guards, watchers, counters, rules) is one package with a version; Kapel installs it in the project and on each device and checks the version on the device before giving out work.
- Check: test: the version on a device is 1 lower; a unit is not given out, with reason "package version" in the event journal; after installation it is given out.
- Source: frame 12 (u12r13); decision D-R8; end-to-end check 10; design notes, section 0 (the system is "properly configured utilities, rules, hooks")
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-084 Parts of the system are visible
- What: the owner sees the parts of the system: logic, sequence, utilities, hooks, rules.
- Check: inspection: the "Environment" page has sections: logic and sequence of the system's steps, utilities, guards and hooks, watchers, counters, rules, checks, documentation, code map, package history; in each, an element opens with a description and a storage location.
- Source: "you can see the parts of the system - its logic, sequence, utilities, hooks, rules and others, what the system consists of" (translation of the owner's word)
- Origin: owner's view

### R-085 Where to put a rule
- What: a rule without exceptions is made into a guard; one checkable after the fact is made into a check; one that needs judgment goes into a short text core (not longer than the limit from settings, 200 lines by default, only what cannot be seen in the code) or a skill, or a path-based rule.
- Check: test: a project's rules core longer than the limit from settings (200 lines by default) makes the check red; a rule marked "no exceptions" that is in text form gets the warning "convert to a guard".
- Source: frame 12 (u12d21, u12d27, u12d33, u12r35, u12r39); decision D-R8
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-086 One rule, one place
- What: each rule and each number lives in exactly one place; a check finds duplication and contradiction.
- Check: test: duplicate a rule in two files; the check is red and names both places; a contradicting number makes it red.
- Source: frame 12 (u12r41)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-087 A violated text rule becomes a check
- What: when a text rule is violated (found by review, by the center's analysis, or by the owner), an entry "which rule, where, who" is written to the event journal, and the center puts into the plan an item "convert the rule to a guard or check" whose parent is the rule itself; if it cannot be checked mechanically, the rule is clarified with a record.
- Check: test: record a violation; the event journal has an entry with three fields; the plan has an item whose parent is the rule.
- Source: frame 12 (u12e50, u12r52, u12r54); end-to-end check 5
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-088 Class of a guard, a check and a hook
- What: each guard, each check and each hook that can block or check work has a recorded class, "security" or "quality"; the center sets the class when it creates the rule, but a rule that concerns secrets, data deletion, outbound network or access rights is assigned class "security" by the program itself, and the center cannot set it to "quality"; changing, weakening or switching off an element of class "security", and also changing its class to "quality", is done only by the owner's word. This rule is the home of R-089 and R-096.
- Check: test: creating a guard, check or such a hook without a class is refused; the center sets the class at creation and it is accepted; an attempt by the center to weaken, switch off or move to "quality" an element of class "security" is rejected; the same by the owner's word (R-021) passes.
- Source: frame 12 (u12r60); end-to-end check 9; decision D-R8
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-089 The "did not help" count
- What: each check keeps a "did not help" count (the mark is set by the center with a reason); above the limit from settings (10% by default) the check is fixed: a check of class "quality" is switched off with a record until it is fixed; for class "security", per R-088.
- Check: test: a check of class "quality" has 11 marks in 100 triggers (default limit); the check is switched off with a record.
- Source: frame 12 (u12r60); decision D-R8
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-090 A counter without an action is not created
- What: every counter has its action at the threshold recorded in advance; a counter without a recorded action cannot be created; the center receives the signals, and the owner is called only for the reasons in R-018.
- Check: test: creating a counter without an action is refused; reaching the threshold carries out the recorded action; "Waiting for you" gets no new inbox item unless the reason is from R-018.
- Source: frame 12 (u12r68, u12d70, u12r76)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-091 A repeated answer of the center becomes a script
- What: the build loop (give out the next unit, gate, review, merge, start the dependent unit) is the program's from the start and never goes through the center; the center is called only on decision events (a cut, a failed review, a stuck unit, a question to the owner), each in a fresh session with a short context: the event, the unit, its code, the requirements, earlier decisions. When the center answers one kind of signal with the same recorded action a number of times equal to the setting (3 by default), the answer is made into a script; the source says "time after time", the default number 3 was chosen by the agent (derived). Steps that need no judgment (give-out, merge, the bookkeeping of a cut, waiting) are run by the program, never by a model; a waiting session is woken before the harness's prompt cache expires (a setting) or ended and started fresh, whichever the cost metric shows cheaper.
- Check: inspection: for a signal kind for which the event journal has accumulated a number of identical recorded center actions equal to the setting, there is a plan item "make into a script" whose parent is an environment rule (the counter rule, R-090); test: a wave of 10 units runs from give-out to merge with the center called only on decision events, each center session starts fresh.
- Source: frame 12 (u12r78); review of the Kapel build, wave 2: the center ran the loop as one long conversation, the main use of limits; review of the Kapel build flow, 2026-11-30 (owner's word: record what we faced, decided and improved): model runners of the merge refused their task twice; the center's cache was rewritten after pauses over an hour
- Origin: derived

### R-092 Code map from module headers
- What: the code map (the purpose of each module) is built by a script from module headers; it is not edited by hand; it is rebuilt and checked in the unit's path.
- Check: test: a manual edit of the code map is overwritten by the next build; a module without a header makes the check red.
- Source: frame 12 (u12r84, u12r86)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-093 Narrow code reading by the agent
- What: the agent has narrow code-reading tools, the code map, a file skeleton, a code window, and a combined search, so that it does not read whole files.
- Check: test: a request to find a function by description; the code map, file skeleton, code window and combined search tools exist and answer a given query; the event journal shows calls to these tools; reading a whole file larger than the limit from settings is rejected with a record.
- Source: frame 12 (u12r88)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-094 Code rules keeper
- What: a code rule enters the checks of the rules keeper if the class of error has already been found by checks at least twice and can be checked mechanically.
- Check: test: a code rule with 2 found violations of the same class and a mechanical check is accepted into the keeper; a rule with 1 violation or without a mechanical check is not accepted, and the reason is named.
- Source: decision D-R10; design notes (code-rules summary, "twice and mechanically", decisions record line 596); frame 12
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-095 Code rules for the executor and for the project template
- What: code rules are fed into the executors' system prompt at session start; the general code rules are the basis of the template for a new project; rules that belong only to one existing project are not carried into Kapel's template.
- Check: test: start an executor; its starting prompt contains the text of the project's code rules; create a new project from the template; the rules core has the general code rules and no rules marked as belonging to one existing project only.
- Source: decision D-R10; design notes (code-rules summary, section "Decision", item 1); design notes, section 0 (the existing build system is not carried over)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-096 A failed guard
- What: if a guard (of any class) or a gate hook breaks, it blocks the action instead of letting it through, and Kapel returns the previous version of the environment package; the fix goes as a separate package unit; weakening and switching off a guard of class "security" follow R-088. This rule is the home of R-059 and R-117.
- Check: test: break a guard or a gate hook script; the action is blocked; the package version is returned to the previous one; there is an entry in the event journal.
- Source: frame 12 (u12r23); decision D-R8; end-to-end check 9
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-097 A false trigger of a check
- What: a "did not help" mark goes into Kapel's summary and metrics, not into an alarm and not into "Waiting for you" (the count and thresholds are R-089, R-090).
- Check: test: mark a trigger "did not help"; "Waiting for you" gets no new inbox item, and the count in the metrics grows.
- Source: frame 12 (u12e58, u12r80)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

## Event journal and metrics

### R-098 Everything is recorded
- What: Kapel records in the event journal every project event: actions of sessions, runs, gates, queue, devices, plan, and the owner's word.
- Check: test: take a unit through the whole path; each event of a step (edit, checks, gate, merge, run) has an entry in the journal; the "Journal" page shows them in order.
- Source: "What Kapel records - yes literally everything" (design notes, 2026-11-29; translation of the owner's word)
- Origin: owner's view

### R-099 What is recorded is not lost and not changed
- What: journal entries cannot be changed or deleted; after Kapel is stopped and started, the task lists and run lists, the queue, the counters and the devices' occupancy are the same as before the stop; the journal is one for all of Kapel, a project has no separate one.
- Check: test: an attempt to change or delete an entry from an agent session and from the interface is refused; stop and start Kapel; the state matches the state before the stop.
- Source: end-to-end check 19; design notes (records summary, sections 1 and 7; protecting entries from agent edits is named as desirable); decision D-R11; frame 11 (u11r13)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-100 Event fields
- What: each event has project, unit, attempt, run; who (role, session number, harness with version, model); device; three times (queued, started, finished), set by the program; tip; package version; outcome; cause, a reference to an event.
- Check: test: take a unit through the whole path; in each entry the fields that apply to its kind are filled; the times are written by the program, not by the agent.
- Source: design notes (records summary, section 2); frame 5 (u5rx81)
- Origin: derived

### R-101 Whatever starts has an end
- What: everything started has an end, including "broke off"; for a unit the time of last movement is recorded.
- Check: test: break off a session; after the threshold the event journal has an entry "broke off"; the unit's last-movement time is updated.
- Source: design notes (records summary, section 2)
- Origin: derived

### R-102 Secrets do not enter the journal
- What: secret values do not enter the journal, only references to them.
- Check: test: a run with a secret in the environment; a search for the secret value across the journal, the run logs and the interface display finds 0 occurrences.
- Source: design notes (records summary, section 1); the owner's general security rules
- Origin: derived

### R-103 The journal is not in a temporary folder
- What: the journal lives in a permanent place; a write failure is itself visible to the owner.
- Check: experiment: make the write location unavailable; the interface shows the signal "journal write failure" in the top line; after the temporary folder is cleaned, the entries are still in place.
- Source: design notes (records summary, section 1, D7)
- Origin: derived

### R-104 The course of work is visible by sub-stage
- What: the owner sees, from the event journal, which sub-stage a unit is at, which run is going and which tests.
- Check: inspection: while a unit is in progress the "Attempt" page shows the current step, and the "Run" page shows the tests and the outcome; the data match the journal entries.
- Source: "in Kapel one can watch the course of work - that is, which sub-stage - which run, which tests" (translation of the owner's word)
- Origin: owner's view

### R-105 Set of metrics
- What: Kapel computes from the journal: waiting per unit, waiting of short runs, the share of time the main branch is green (with a third state "not checked"), repeats, the share of failed releases, recovery time, the share of rework, device load, the share of projects, plan volatility (a sharp rise is a signal), items without a parent, plan growth, code map freshness, the number of appeals to the owner, guard triggers, the "did not help" share of checks, rule violations, which rules loaded, the size of the agents' permanent context, the cost of a merged unit in tokens by role (center, sub-center recognized by the session that started it, executor, reviewer, other) with the share of runs that ended without a merge.
- Check: test: a sample journal with known events; 20 metrics are computed and match the reference; each metric has a definition and a list of source events; the green-branch share with an unknown state shows "not checked".
- Source: design notes (records summary, section 6); frames 5 (u5rx91), 9, 10, 11 (u11r74), 12 (u12r102); decision D-R11; review of the Kapel build, wave 2: the use of limits was not visible until the owner asked
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-106 Settings with history
- What: limits, thresholds, windows, part length and weight live in one place with a change history: was, became, who, when, why.
- Check: test: change a threshold; the history has an entry of 5 fields; this number appears nowhere in the project's code and rules outside the setting.
- Source: design notes (records summary, section 3, "Settings"); frame 12 (u12r41)
- Origin: derived

### R-107 The operator's view of a project
- What: the owner sees the project tree, the connected documentation and rules, the connected sessions with their lines, the runs and the tests, as an operator watching the course.
- Check: inspection: from "Project", the sections "Plan", "Sessions" (with lines and sub-sessions, R-016), "Environment" (with documentation and rules, R-084), "Merge", "Versions", "Metrics" open; from "Runs" the common list is visible; all data come from the event journal. (unclear — question to the owner: the TUI structure (design notes) has no separate pages "project tree" and "connected documentation" (design notes, TUI objects, list of what was not found); the owner looks at the project tree and documentation together with the TUI structure.)
- Source: "imagine you are a person/operator, how you watch the process, the course" (design notes, 2026-11-29); "close this pain with runs with tests with plans" (translations of the owner's word)
- Origin: owner's view

## Registering a project

### R-108 A project is registered as the first step
- What: a new and an existing project are registered in Kapel as the first step: the event "project registered" is written to the common journal, and the project card and the default environment package are created.
- Check: test: register a project; the journal has the event "project registered" with the project number; the card and the default package with a version number are visible.
- Source: frame 13 (u13r17, u13r49); end-to-end check 14
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-109 A new project follows a template
- What: a new project follows a template: description, project principles (quality and checks; they become the rules core), requirements, confirmation of the owner's view, baseline version of the requirements (R-028), stack, structure, skeleton, plan.
- Check: inspection: for a sample new project the journal has 9 steps in this order; the step "stack" comes after the baseline version of the requirements (R-029), and the structure is tied to it (R-030); skipping a step is rejected.
- Source: frame 13 (u13r17-u13r43); end-to-end check 14
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-110 Project skeleton
- What: before the first unit the project has a skeleton: a build, a linter and tests for the chosen stack; the path gate works from the first unit.
- Check: test: an empty unit on a new project passes the gate; the build, linter and tests run and give an outcome.
- Source: frame 13 (u13r37)
- Origin: derived

### R-111 An existing project by analysis
- What: an existing project is registered by analysis: metrics by script with no changes (where changes are most frequent, what exists and what passes), safety-net tests at hot spots before any code change, a structure map checked against the code, requirements recovered from the code marked "confirmed / assumed / gap" and linked to the code; then the owner confirms the recovered view by questions and a retelling; then the rules core, the base version of the requirements and the plan.
- Check: test: register a project with history; the card has a list of hot spots; each requirement recovered from the code has one of the 3 marks and a link to the code; the first code change comes only after safety-net tests at its spot; the base version is not created without a record of the owner's word confirming the view.
- Source: frame 13 (u13r51-u13r69); decision D-R9; design notes (onboarding summary, lines 70-71)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-112 Known red
- What: the existing project's current failures and violations are recorded as "known red"; the gate looks only at new failures; fixing known red is done by plan items whose parent is R-112 itself.
- Check: test: a project with 5 failing tests; after registration the gate is green with the same 5; a 6th failure closes the gate; the plan has items for the 5 known ones with parent R-112.
- Source: frame 13 (u13r51, u13r72); end-to-end check 13
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-113 The first change is limited
- What: for an existing project the rules core consists only of what cannot be seen in the code; the first change is limited and does not amount to "describe the whole system".
- Check: inspection: after registration the rules core is not longer than the limit from settings (R-085) and has no project overview; the first plan item touches no more than one part of the project.
- Source: frame 13 (u13r66); decision D-R8
- Origin: derived

### R-114 Laying out an existing project's rules
- What: when an existing project is registered, its text rules are sorted by the R-085 measure: mechanical ones into checks and guards, judgment ones into the short core or a path-based skill; the analysis marks outdated ones, and only the owner's word removes such a rule if it carries their view.
- Check: test: a project with 10 text rules, 3 of them mechanical; after registration 3 are made into checks, the rest are in the core or a skill; an outdated rule that carries the owner's view is not removed without the owner's word.
- Source: decision D-R10; design notes (code-rules summary, section "Decision", item 1); frame 12, frame 13
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

## Failures

### R-115 A device went down
- What: when a device disappears, work continues on other devices per R-063 and R-064: lost runs are repeated, units are not counted as failed.
- Check: experiment: switch off a device during 2 runs; after the threshold both are repeated on another device, the unit's counter did not grow.
- Source: end-to-end checks 2, 3; frame 10 (u10r19)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-116 Kapel went down
- What: while Kapel is not running, the gate is closed and merging stands; after restart, work is restored from the event journal. (unclear — question to the owner: what the session does meanwhile, whether it stops at the first permission request (R-006) or goes on; the experiment with a broken connection has not been done (design notes, experiment record, "Not checked"); to be asked after the experiment with a broken connection.)
- Check: experiment: stop Kapel for 5 minutes during 3 units; the gate is closed, no merges; record the sessions' behavior (stopped or went on) as the result of the experiment; after start the state matches the journal and the units are continued.
- Source: end-to-end check 19; frame 6 (u6rx165); frame 9 (u9r66)
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-117 A guard went down
- What: blocking when a guard fails, recovery and the ban on weakening follow R-096; here only the crash of the guard's process is checked.
- Check: experiment: kill the guard's process in the sandbox; the event journal has an entry about the crash of the guard's process.
- Source: decision 6.3; frame 12 (u12r23); end-to-end check 9
- Origin: derived (technical decision of the center under the owner's rule "technical forks are decided by the center")

### R-118 Journal write failure
- What: a failure to write to the journal stops opening the gate and merging, and is not silently skipped.
- Check: experiment: make the journal unwritable; the gate is closed and the interface shows a signal; after recovery the gate works.
- Source: design notes (records summary, section 1, "A write failure is itself visible"); end-to-end check 19
- Origin: derived

### R-119 A stuck unit
- What: for a unit in state "stuck" (conditions are in R-048), the center must analyze the cause and write the analysis to the event journal.
- Check: test: a unit with no movement longer than the threshold; status "stuck", and the journal has the center's analysis entry with a cause.
- Source: frame 6 (u6rx154); decision 6.4
- Origin: owner's decision

## TUI

The structure and look of the TUI follow the clickable template agreed with the owner on 2026-12-01 (design notes: the template and the owner's remarks on it); the visible texts are Russian and come from locales.

### R-120 Home menu and page hierarchy
- What: the interface starts on a home screen with the menu in this order: Projects, Sessions, Processes, Connect, Systems, Settings, Exit, each with its command (/project, /sessions, /processes, /connect, /system, /settings, /quit), the commands aligned by the slash; Projects opens the list of projects, and a project opens as a card with the tabs State, Sessions, Structure, Jobs, Information, Settings; Connect has the tabs Devices and IDE; Processes shows the machines (busy places, memory, processor), the running jobs and merges of all projects and a journal of finished and failed ones.
- Check: inspection: the home screen shows the 7 items in this order; each opens its page by Enter and by its command; a project opens as a card with the 6 tabs in this order.
- Source: the owner's words 2026-12-01 (translation): "on first start the menu is shown right on the main screen, in this order: Projects, Sessions, Devices, Connect, Systems, Exit"; "this should not be a menu at all, it should be a project card"; "the Devices section is no longer needed, they moved into Connect; instead the active processes must be shown: runs, tests, merges, which machines are busy, how much memory is used"; "settings must be added"
- Origin: owner's decision

### R-121 Keys and windows of one size
- What: Enter opens, Esc goes one level up or closes, the up and down arrows select, the left and right arrows switch tabs and change values, `/` opens the command list, `?` shows the keys of the place; menus, cards and settings open as windows of one fixed size, centered over the work area; the size does not change when tabs switch.
- Check: test: from the home screen to the Structure tab of a project and back with Enter and Esc; switching all tabs of a project card with the left and right arrows keeps the window rectangle the same.
- Source: the owner's words 2026-12-01 (translation): "there is no control with the side arrows to move sideways through the menu"; "the size of the card is always fixed - now the card jumps like a flea when it is switched"
- Origin: owner's decision

### R-122 The state is the rightmost column
- What: in every table and list of the interface the state or value is the rightmost column at the right edge, in the same position on every row; names are on the left; a journal of finished items stands below the active list.
- Check: inspection: in 10 tables of the interface the state column ends in the same position on every row.
- Source: the owner's word 2026-12-01 (translation): "the state in all tables must be the first column from the right edge"
- Origin: owner's decision

### R-123 The top line
- What: the top line shows on the left the place of the current session (device and folder): selecting it opens the session picker; on the right the notifications counter, which opens the notifications, and the context used out of the available one.
- Check: test: a click or the key on the left part opens the session picker; the chosen session becomes the work area and the left part shows its place; a click on the counter opens the notifications.
- Source: the owner's word 2026-12-01 (translation): "on the left - a press - choosing a session; on the right replace approval with notifications - a press - showing the notifications"
- Origin: owner's decision

### R-124 Notifications, neutral names
- What: every item that waits for the owner (a question or a permission request of a session, a version release, a security request) is in one Notifications window and is answered right there; the words of the interface are neutral nouns and never address the owner.
- Check: test: three stand-in items appear in Notifications and each is answered in the window; no visible text of the interface addresses the owner.
- Source: the owner's words 2026-12-01 (translation): "the name 'waiting for you' must be replaced"; "these are stupid names that do not fit a product at all - it is not a dialog, it is a menu"; R-017
- Origin: owner's decision

### R-125 The owner works in the Kapel interface
- What: the owner works with sessions, the plan and the course of work through the Kapel interface, not through the Claude Code interface.
- Check: inspection: each owner action can be done from the TUI without opening a Claude Code terminal; the conversation with a session goes in the work area of the TUI.
- Source: design notes, section 0 ("The user works not in the Claude Code interface but in the Kapel interface")
- Origin: owner's view

### R-126 Sessions by project
- What: the Sessions page groups the active sessions by project: the project's central session with its project and the context used out of the available one, under it its sub-sessions and lines in their hierarchy, each with its own name and no role words; a journal of finished sessions stands below; the Sessions tab of a project card shows the same for one project; selecting a session makes it the work area.
- Check: test: stand-in sessions of two projects are grouped under their central sessions in hierarchy; a finished session is only in the journal; no row shows a role word.
- Source: the owner's words 2026-12-01 (translation): "there is no division by projects"; "the session is shown by hierarchy: the central session of the project and the sub-sessions that belong to it; only active ones are shown; below is a journal of the finished ones"; "there is an understanding of which project the central session belongs to and how much context it uses of what is available"
- Origin: owner's decision

### R-127 The project card
- What: State shows the active sessions, token use by model and the current state of the project; Structure shows the project structure (parts and sub-parts, which never change) with the works waiting or in progress inside their part and each section's state derived from its works, and a journal of finished works (date, name) below; Jobs shows the running and waiting jobs with a journal of done and failed ones below; Information shows the devices and folders of the project, its repository, the models of the central sessions, token and limit use; Settings shows the project's system and its connections with their settings.
- Check: inspection with a sample project: each tab shows the named parts; a finished work leaves the structure tree and appears in the journal below it.
- Source: the owner's words 2026-12-01 (translation) on the card, the plan ("I call it the structure of the project ... the section itself is always static"), the runs, the information and the settings ("in the settings the connected Claude Codes must be named")
- Origin: owner's decision

### R-128 Russian keyboard layout
- What: the interface keys work in the Russian keyboard layout as well.
- Check: test: on 5 pages press the letter keys of that page in the Russian layout; the result is the same as in the Latin layout.
- Source: TUI structure (design notes), section 6 ("Keys work in the Russian layout too")
- Origin: derived

### R-129 A terminal, not a window
- What: the interface is designed for a terminal: one work area and windows of one size over it, no side panes.
- Check: inspection: a page or window shows one list, tree, table, form or conversation; details open in place or one level below, never as a side pane.
- Source: "your map won't do, you tried to stuff the structure of a graphical UI into a terminal / you need to understand the hierarchy for convenient use of a terminal" (translation of the owner's word)
- Origin: owner's view

## Not only Claude Code

### R-130 First version: Claude Code only
- What: in the first version Kapel connects only Claude Code; other harnesses are not connected.
- Check: inspection: the list of connectable harnesses holds only Claude Code.
- Source: "for now I don't need grok or codex, let it be only claude code" (design notes, 2026-11-29; translation of the owner's word)
- Origin: owner's decision

### R-131 An entry says which harness gave it
- What: an entry born inside a harness names the harness wrapper; when the harness cannot give data (loaded rules, size of the permanent context, guard triggers, linter result), the entry holds an explicit "no data", not an empty field.
- Check: test: with a stand-in harness wrapper that does not send the event about loaded rules (the first version connects only Claude Code, R-130), the metric entry "which rules loaded" holds the value "no data".
- Source: design notes (records summary, section 5)
- Origin: derived

### R-132 Rules and the system are not tied to one harness
- What: the content of the system (plan, requirements, rules, checks, journal, metrics) is described so that it does not depend on one harness; only the way of feeding it into a harness differs between harnesses.
- Check: inspection: in the system's storage the plan, requirements, journal and metrics files contain no Claude Code-specific format; such formats lie separately, in the layer that feeds a harness.
- Source: design notes, section 0 ("for another harness it may be a little different because of differences between harnesses"); memory note "Not only Claude Code"
- Origin: owner's view

## Operating systems

### R-133 Kapel works on Linux and Windows
- What: Kapel itself (core, client and the tools it ships) builds, passes its tests and works on Linux and on Windows; code written for one system has its counterpart for the other; the gate checks the same commit on both systems.
- Check: test: the gate of one commit runs on a Linux device and on a Windows device and gives one outcome; a change that breaks the build or a test on Windows gives a red gate.
- Source: the owner's answer "1 yes" to the question "should Kapel itself work on Windows" (2026-12-01; translation of the owner's word)
- Origin: owner's decision

## Life cycle of objects

### R-134 A project is archived, not erased
- What: the owner archives a project; an archived project gets no new give-outs, its open sessions are closed and its runs leave the queue; its plan, journal, versions and settings stay readable; the owner can bring it back, and then it gives out units again. The archive and the return are journaled.
- Check: test: archive a project with a unit in the queue and an open session; no give-out after the archive, the session is closed, the run is out of the queue, the plan and journal read as before; after the return the next unit is given out.
- Source: the owner's agreement 2026-12-01 with the center's proposals for the TUI structure (translation: "in the rest I agree with your proposals"); TUI structure, frame 14, proposal "To archive"; R-044
- Origin: owner's decision

### R-135 The project's system
- What: each project names the system it is built by; the owner switches it in the project settings; the switch is journaled; units given out after the switch follow the new system, units already given out finish under the old one.
- Check: test: switch the system of a project with one unit at work; that unit finishes under the old system's rules; the next give-out follows the new system; the journal has the switch.
- Source: as R-134, proposal "The project's system"; R-012
- Origin: owner's decision

### R-136 Life cycle of a system
- What: a system is created and changed through a session (R-011); it can be copied into a new system for other work, and the copy names its origin; it is archived only when no project outside the archive is built by it, otherwise the archive is refused and the answer names those projects; an archived system stays readable; the system's history lists every change, copy and archive from the journal; elements of class "security" change only by the owner's word (R-088).
- Check: test: archive a system used by one project: refused, the answer names the project; switch the project to another system and archive again: done; copy a system: the copy has the same parts and names its origin; the history lists the change, the copy and the archive.
- Source: as R-134, proposals "Parts", "History", "Copy", "To archive" of a system; the owner's word 2026-12-01 (translation): "a system is an entity that can be created, changed, deleted …"
- Origin: owner's decision

### R-137 A device is withdrawn
- What: the owner withdraws a device; no new run goes to it; queued runs that waited for it go to other devices allowed for their project or wait with the reason "no device"; runs already going finish; the device stays in the history and can be connected again.
- Check: test: two devices, a queue of three runs, one run going on device A; withdraw A: the going run finishes, the queued runs go to B, no new run goes to A; with B also withdrawn the queue waits with "no device".
- Source: as R-134, proposal "Withdraw" of a device; R-065
- Origin: owner's decision

### R-138 An environment is disconnected
- What: the owner disconnects an environment (an IDE); the disconnect is refused while a session of it is open or a role of a project outside the archive uses it, and the answer names them; a disconnected environment keeps its history and can be connected again.
- Check: test: disconnect an environment used by a project role: refused, the answer names the project and role; after the role moves to another environment: done; the history keeps the disconnect.
- Source: as R-134, proposal "Disconnect" of an environment
- Origin: owner's decision

### R-139 Sessions by state
- What: Kapel gives every session its state (needs the owner, working, waiting, finished) with its name, project and age, which the TUI shows grouped by project (R-126); sessions from outside Kapel (R-009) are shown apart; the owner answers an open permission request or question of a session from the list without opening it; opening a session makes it the work area.
- Check: test: stand-in sessions in the four states are grouped in that order with role, name, project and age; an answer given from the list reaches the session as the answer to its open request.
- Source: as R-134, proposal "Sessions — overview by state"; analysis of Grok Build (Agent Dashboard) and Claude Code (Agent view)
- Origin: owner's decision

## Connections

### R-140 Connections: any number of harness logins
- What: the owner connects any number of connections; a connection is one harness (Claude Code now, others later) with one login on one device; a project lists its connections, one of them primary; every session records the connection it runs on.
- Check: test: three Claude Code connections with different logins and one with a second harness are listed; a project with two of them names its primary one; each session event names its connection.
- Source: the owner's words 2026-12-01 (translation): "you set it up as if only one Claude Code or one Codex can be connected - that is wrong, any number of Claude Codes can be connected"; "in the settings the connected Claude Codes must be named"; R-002
- Origin: owner's decision

### R-141 Central sessions follow one another
- What: a project has one central session at a time; when the limit of its connection runs out, a new central session starts on the next connection of the project and continues from the journal and the hand-over of the previous one; earlier central sessions stay in the journal of finished sessions.
- Check: test: with two stand-in connections, the first reports its limit reached; a central session starts on the second, the first is finished, and the journal links the two.
- Source: the owner's words 2026-12-01 (translation): "the center may have several central sessions, not parallel but sequential"; "we have three Claude Codes: one works, its limits end, the next takes over; one project can be worked on sequentially by several Claude Codes, and from each Claude Code one session is the center"
- Origin: owner's decision

### R-142 A new project step by step
- What: a new project is created in this order: name; primary connection (the start happens on it); device, by default the device of the primary connection; folder on that device, typed or chosen in a folder browser that can create a folder; additional connections; additional devices, each with its folder; the system; then the creation session starts in the primary folder.
- Check: test: the steps come in this order; a changed primary connection changes the default device until the device is chosen by hand; the creation session starts in the chosen folder.
- Source: the owner's words 2026-12-01 (translation): "a name is set - the primary IDE is set, the one on which the start will happen - the device becomes the IDE's by default - a folder is chosen or created: typed in or a file browser opens - then additional IDEs are connected - additional devices with choosing or creating folders - the system is chosen"
- Origin: owner's decision

## Norms of a system

### R-143 Norms of a system
- What: a system lists the norms it applies, each with a name, a version, the clauses it covers and, for each clause, the elements that hold it (check, guard, rule) or the mark "text only" or "off"; a clause that the chosen level of a norm asks for and no check or rule holds is listed as a gap; the "Norms" page of a project shows the norms and the settings of the system by group: a group is one row with the number of clauses held by checks and the number switched off; a group opens to its settings, each with its value, "default" or "changed: who, when, why", its norm and clause.
- Check: test: a system with a norm held by one check; the page shows the clause as held by that check; switching the check off changes the mark to "off" and the page shows the reason from the settings history; a clause with no element shows "text only"; the group row counts both.
- Source: owner's words 2026-11-29 and 2026-12-03; R-084, R-013; docs/work-system-standards.md, draft R-NEW-5
- Origin: owner's view

### R-144 Settings declared by a system
- What: a system may declare settings, each with a name, a closed list of values, a number or a list of words, a default with its reason, a group and a class "security" or "quality"; a default may depend on a recorded fact of the project (new or existing; serves a network or stores user data); a project may override a value; every change at the system level or the project level is recorded by R-106 together with the level; a setting of class "quality" is changed by the center only with a reason; a setting of class "security" is changed only by the owner (R-088); one setting changes one value, and there are no strictness levels that change several settings at once.
- Check: test: a system declares a setting with the values off and on and the default on; a project override to off without a reason is refused; with a reason the history holds was, became, who, when, why and the level; a security setting changed by the center is refused and the same change by the owner passes; a value outside the list and an undeclared name are refused.
- Source: R-106, R-088, R-013; owner's word 2026-12-03 on settings; center's decision 2026-12-03 (no strictness presets)
- Origin: owner's view

### R-145 A rule is not a check
- What: an element of the environment package is a rule (text given to agents), a check (a command whose exit code decides) or a guard; a check names the step it runs at (skeleton, the gate of every unit, release) and the units it applies to (all, or those that touch listed paths), reports each finding with a place (file and line, or package name) and may be switched on and off by a setting of the system (R-144); the gate runs no rule; a check of the skeleton step must be green before the first unit (R-110).
- Check: test: the default package holds the general code rules as rules and the gate runs none of them; a check limited to listed paths runs for a unit that touches them and not for another; a check of the release step does not run at the gate of a unit; a red check of the skeleton step keeps that step unpassed; a finding names a file and a line.
- Source: R-083, R-085, R-110; docs/work-system-standards.md, drafts R-NEW-2 and R-NEW-15, and section 8 (the general code rules are stored as checks)
- Origin: derived

### R-146 Signs of a system by language
- What: the signs of skipped, deleted and weakened tests (R-054), the signs of weakened types (R-052), the list of vague words and the list of words that say how and may not stand in "What" (R-025) are data of the project's system, given per language of the stack or of the requirements; the Skeleton step does not pass while a language of the chosen stack has no test signs; a language without type signs is named on the project card as "types not checked".
- Check: test: a project whose system has test signs for a second language; an edit that adds a skip mark to a test and deletes an assertion gives a red gate naming both; a stack language without test signs is refused at the Skeleton step with the language named; a vague word of another requirements language and a word of the stack's library in "What" are findings.
- Source: R-052, R-054, R-025; docs/work-system-standards.md, drafts R-NEW-1 and R-NEW-13
- Origin: derived

### R-147 Reviewer questions from the system
- What: the questions the reviewer of a unit is asked besides the question of R-057 come from the project's system, each switched by a setting (R-144); the reviewer's task carries the texts of the project's code rules of class "security"; each finding of an added question names a rule or a requirement; style is not assessed.
- Check: test: a system with two added questions; the reviewer's task holds both and the texts of the security rules; switching a question off by its setting removes it; a finding of an added question without a rule or a requirement is refused.
- Source: R-057, R-058; docs/work-system-standards.md, draft R-NEW-4
- Origin: derived

### R-148 Topics the requirements cover
- What: a project's system may give a list of topics the requirements must cover; the Requirements step passes only when each topic has at least one requirement that names it or a line "not relevant" with a reason; for an existing project the list is filled at the recovery of requirements (R-111), with the mark "gap" where nothing is known.
- Check: test: a requirements file with neither a requirement nor a "not relevant" line for one topic is refused naming the topic; with the line it passes; with a requirement that names the topic it passes.
- Source: R-109, R-025; docs/work-system-standards.md, draft R-NEW-7
- Origin: derived

### R-149 Requirement to test table
- What: each test that checks a requirement carries the requirement's number in a form the project's system declares; Kapel builds from the code of the main branch a table "requirement to tests", shows the requirements of the baseline version that no test names and computes their share as a metric; the system sets whether the table is off, only reported, or closes the gate; when it closes the gate, a unit whose plan item has a parent requirement checked by a test is red unless it adds or changes a test that names that requirement.
- Check: test: 3 requirements and tests naming two of them; the table lists the tests of two and shows the third as unchecked; the metric is 1 of 3; with the gate value a unit linked to such a requirement without a test naming it is red; with the report value it is green and the table shows the gap.
- Source: R-025, R-037; docs/work-system-standards.md, draft R-NEW-3
- Origin: derived

### R-150 Unstable tests one by one
- What: where the system switches quarantine on, Kapel records which test gave two outcomes on the same input; such a test leaves the gate only together with a plan item to fix it; the number of tests out of the gate is a metric and is shown on the project page.
- Check: test: a test that passes and fails on the same commit is marked unstable by name; it is out of the gate and a plan item to fix it exists; taking a test out of the gate without a plan item is refused; with quarantine off no test leaves the gate.
- Source: R-064, R-044; docs/work-system-standards.md, draft R-NEW-9
- Origin: derived

### R-151 Kind of change, version number and history
- What: a unit carries a kind of change (fix, feature, breaking) and, when users see the change, a line for the list of changes with its group; the project's system sets how the number of a green snapshot (R-080) grows: the patch part only, or the major, minor or patch part by the highest kind among its units; when the system asks for it, a list of changes per version is built from these lines; the system gives a template of trailer lines of the merge commit that name the unit, its plan item, its requirements and its kind of change.
- Check: test: with growth by kind, a snapshot of a fix and a feature after 1.2.3 gets 1.3.0, and with a breaking unit 2.0.0; the list of changes has both lines in their groups; with patch growth the snapshot gets 1.2.4; the merge commit of a unit linked to two requirements has trailer lines naming the unit, the item, both requirements and the kind.
- Source: R-080; docs/work-system-standards.md, drafts R-NEW-11 and R-NEW-14
- Origin: derived

### R-152 What a released version keeps
- What: a check of the release step (R-145) may give files; a version released to a channel for which the system asks for them keeps those files, the hashes of the released files and a record of how it was built (commit, environment package version, commands); when the setting is off, the release goes without them and the project card says so.
- Check: test: release a version with a release check that gives a file; the version page has the file, the hashes and the build record, and the hash of a released file matches; with the setting off the version has none of them and the card says so.
- Source: R-081, R-083; docs/work-system-standards.md, draft R-NEW-12
- Origin: derived

### R-153 Delivery metrics with their definitions
- What: the metrics (R-105) add the time from the first commit of a unit to the release of its version in each channel, the number of releases per period, the number of tests out of the gate and the share of requirements that no test names; each metric states the definition it is computed by, and a metric that carries the name of an outside definition follows that definition or carries a different name.
- Check: test: a sample journal with 2 units released at known times; the time to release and the number of releases match the reference; every metric shows its definition.
- Source: R-105; docs/work-system-standards.md, drafts R-NEW-6, R-NEW-3 and R-NEW-9
- Origin: derived

### R-154 Mutants at the gate
- What: the project's system sets which units get mutants on changed lines (R-056): none, the units that touch paths the project names as sensitive, or all; the list of paths is recorded at the Structure step; a surviving mutant is a finding of the gate with its line.
- Check: test: a unit on a named path with a test that does not check the result: a surviving mutant closes the gate naming the line; the same unit outside the named paths gets no mutant run; with the value none no unit gets one.
- Source: R-056, R-053; docs/work-system-standards.md, draft R-NEW-8
- Origin: derived

## The default system

### R-155 The default system
- What: Kapel ships with one system, the default system: a project registered without a named system gets its system and its default environment package (R-108) from it, and the owner may switch to another (R-135); it lists the norms of the table of the default system, each held by a check, a guard or a rule, or marked "text only"; its settings stand in five groups (requirements, quality of tests, security, release, observability); its general code rules (R-095) are rules, not checks; its settings of class "security" are changed only by the owner and the others by the center with a reason.
- Check: test: register a project with no system named; its card shows the default system and the package version; the "Norms" page lists every norm of the table with its mark and the five groups; every general code rule of the package is of the kind rule.
- Source: owner's word 2026-12-03 (the default system built with Kapel carries compliance with the standards); R-108, R-095, R-143; docs/work-system-standards.md, section 8
- Origin: owner's decision

### R-156 Default system: requirements norms
- What: the default system has in the group requirements, all of class "quality": the nine product quality characteristics of ISO/IEC 25010:2023 as topics of the Requirements step (R-148), setting req_characteristics (off, on), on for a new project, shown as gaps for an existing one; lists of vague words and of words that say how, for English and Russian and per stack, after ISO/IEC/IEEE 29148:2018, 5.2.7, setting req_wording_language, by default the language of the project's requirements; the requirement to test table (R-149) after ISO/IEC/IEEE 29148:2018, 6.5.2, setting req_traceability (off, report, gate), by default gate for a new project and report for an existing one.
- Check: test: a new project on the default system with a requirements file that has neither a performance requirement nor a "not relevant" line is refused naming the characteristic; its traceability value is gate; for an existing project it is report and a missing characteristic is shown as a gap.
- Source: ISO/IEC 25010:2023, clause 1; ISO/IEC/IEEE 29148:2018, 5.2.7 and 6.5.2; docs/work-system-standards.md, drafts R-NEW-3, R-NEW-7, R-NEW-13
- Origin: derived (draft approved by the center's decision of 2026-12-03 on the owner's word that all proposals are taken)

### R-157 Default system: test quality norms
- What: the default system has in the group quality of tests, all of class "quality": signs of weakened tests and types (R-146) for Rust, TypeScript and Python, setting weakening_check (off, on), on; mutants on changed lines (R-154), setting mutants (none, sensitive_paths, all), sensitive_paths, the paths being those of authentication, cryptography and permissions named by the rule sec-sensitive; quarantine of unstable tests (R-150), setting flaky_quarantine (off, on), on; the reviewer question whether the tests cover the boundary values and the invalid inputs of the requirement, after ISO/IEC/IEEE 29119-4:2021, 5.2.1 and 5.2.3, setting review_tests_question (off, on), on; for a project with a user interface a check of its accessibility after WCAG 2.2, setting ui_accessibility (off, text, check), check.
- Check: test: a Python unit that adds a skip mark to a test is red at the gate; the reviewer's task holds the question on boundary values and invalid inputs; the five settings show the defaults named above; a project without a user interface gets no accessibility check.
- Source: R-052, R-054; Petrovic et al., Practical Mutation Testing at Scale; Software Engineering at Google, chapter 23; ISO/IEC/IEEE 29119-4:2021; WCAG 2.2; docs/work-system-standards.md, drafts R-NEW-1, R-NEW-4, R-NEW-8, R-NEW-9
- Origin: derived (draft approved by the center's decision of 2026-12-03 on the owner's word that all proposals are taken)

### R-158 Default system: security norms
- What: the default system has in the group security: an audit of dependencies for known vulnerabilities in the skeleton and the gate of every unit, which also refuses a new dependency that is missing from its registry or was published more recently than a limit in the settings, after NIST SP 800-218, PW.4.4 and RV.1.2, setting dependency_audit (off, high, any), high, class security; a search for secrets in the change, after PW.5.1 and the rule sec-secrets, setting secret_search (off, on), on, class security; the reviewer questions whether a security rule is broken and whether the change holds behaviour the task does not name, after PW.7.2, setting review_security_questions (off, on), on, class security; an OWASP ASVS 5.0.0 level chosen at the Principles step, with the security code rules linked to its requirements and the unheld ones listed as gaps, setting asvs_level (none, 1, 2, 3), 1 for a project that serves a network or stores user data and none otherwise, class security; a static security analysis of the code at the gate, after PW.7.2, setting static_analysis (off, on), on, class security; a requirements topic and rules on personal data, after the GDPR principles and ISO/IEC 27701, setting personal_data (none, on), on for a project that holds data of people, class security; for a product that calls language models, rules and a reviewer question after the OWASP list for such applications, setting llm_app (off, on), off, class security; a check of dependency licences against a list of allowed licences, setting licence_check (off, report, gate), report, class quality; in every project the rule for build agents that text from dependencies, tasks and pages is data and not instructions.
- Check: test: a unit that adds a dependency with a known vulnerability from a test advisory list is red naming the package; a unit that adds a line with a test secret is red naming the file and line, and the value is absent from the journal (R-102); the center switching secret_search off is refused; by the owner it passes and the card shows it off with the reason; a web project without a chosen level gets level 1 and its gaps are visible.
- Source: NIST SP 800-218; OWASP ASVS 5.0.0; R-088, R-102; docs/work-system-standards.md, drafts R-NEW-2, R-NEW-4, R-NEW-10, and section 8
- Origin: derived (draft approved by the center's decision of 2026-12-03 on the owner's word that all proposals are taken)

### R-159 Default system: release norms
- What: the default system has in the group release, all of class "quality": the version number grows by the kind of change after Semantic Versioning 2.0.0, items 6-8, setting version_rule (patch_only, semver), semver; a list of changes grouped as in Keep a Changelog 1.1.0, setting changelog (off, on), on; trailer lines of the merge commit after the footers of Conventional Commits 1.0.0, setting commit_trailers (off, on), on; a component list in a standard format, hashes and a build record of a release, after NIST SP 800-218, PS.2.1, PS.3.1 and PS.3.2 and SLSA 1.2 Build L1, setting release_files (off, stable, all), stable; a committed lock file of dependencies and a build that follows it strictly, setting locked_build (off, on), on.
- Check: test: on a new project of the default system a snapshot with a feature unit raises the minor part; its merge commit has the trailer lines; a release to the stable channel has the component list, hashes and build record; a build that would change the lock file is red; the five settings show the defaults named above.
- Source: Semantic Versioning 2.0.0; Keep a Changelog 1.1.0; Conventional Commits 1.0.0; NIST SP 800-218; SLSA 1.2; docs/work-system-standards.md, drafts R-NEW-11, R-NEW-12, R-NEW-14
- Origin: derived (draft approved by the center's decision of 2026-12-03 on the owner's word that all proposals are taken)

### R-160 Default system: observability norms
- What: the default system has in the group observability the setting telemetry_skeleton (off, on), off, class "quality"; when on, the system has rules and a check of the skeleton step that a sample run of the built program writes traces, metrics and logs by the OpenTelemetry semantic conventions.
- Check: test: with the setting on, a skeleton without telemetry output fails the check; with it off the check is absent.
- Source: OpenTelemetry semantic conventions; rules api-logging and err-context; docs/work-system-standards.md, draft R-NEW-15
- Origin: derived (draft approved by the center's decision of 2026-12-03 on the owner's word that all proposals are taken)

### R-161 Default system: profile and templates
- What: the norms list of the default system names for each of the five DORA delivery metrics the Kapel metric that corresponds to it or says how it differs; the system gives a template of a decision record with its place in a project, and a sample requirement on performance with the test that checks it.
- Check: inspection: the "Norms" page of a new project shows for each DORA metric the Kapel metric or the difference; the project has the template of a decision record and the sample performance requirement.
- Source: dora.dev, five metrics; R-105, R-030; docs/work-system-standards.md, draft R-NEW-6 and section 8
- Origin: derived (draft approved by the center's decision of 2026-12-03 on the owner's word that all proposals are taken)

## Not in the first version

- Cloud integration: Kapel does not start cloud devices itself; the owner connects them as ordinary ones (R-073). Decision 10.1: "like an ordinary device - can be done later - not urgent now"; automatic start later, if the journal shows regular queue waiting while the owner's own machines are busy.
- Harnesses other than Claude Code (Codex, Grok Build and others): the owner's word 2026-11-29: "for now I don't need grok or codex, let it be only claude code" (design notes, section 7). The general product idea of several harnesses is in the design notes, section 0.
- Heavy interface (a graphical window): decision 5.9, "heavy interface - later"; the first version is a TUI.
- Feature-flag registry: in the source it is "desirable, not required" (design notes, records summary); if flags are introduced, a flag has a plan item for its removal, a check looks for outdated flags, and a flag without such an item fails the check (design notes, release summary, line 47, decision 5.6).
- Handing the terminal to the real Claude Code screen for a session "from outside" (`claude attach`): possible only for background sessions and tied to one harness (design notes, stack summary; TUI structure (design notes)); in the first version a session "from outside" is only shown separately (R-009).
- Subscription limit use per session and unit, confirmation of a clean environment and the journal retention period are "desirable, not required" (design notes, records summary).

**Candidates for "later" - the owner decides (they are in the first version for now)**

The review asked the question "is this more complex than needed right now". Moving these requirements is not done without the owner's word; the reviewer's conclusion is that the first version works without them (design notes, line 224, "First the core without an interface"):
- registering an existing project (R-111 analysis, R-112 known red, R-113 first change, R-114 rules layout): the owner has a word about it (design notes, line 140), so only by their decision;
- shares of projects by weight and raising long-waiting runs (R-066);
- a clean separate environment for each run (R-070): the method is not chosen, there are no measurements for three devices;
- a repeated answer of the center becomes a script (R-091);
- our own code-reading tools (R-093).
