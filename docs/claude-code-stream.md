# Driving Claude Code through its stream

Notes from an experiment (2026-11-30): a Rust program runs a Claude Code session on another machine over SSH, speaking the two-way JSON stream protocol directly, without the official SDK. Only facts verified by the experiment are listed; the end lists what was not verified.

Verified on Claude Code 2.1.332 (a Linux device) and 2.1.330 (a Windows device), both reached over SSH. The protocol formats were taken from the open-source Python SDK for Claude Code.

## Launch

The program starts `claude` (locally, or through SSH and a small launcher script on the remote device) and uses the process's stdin and stdout as the session stream. Arguments:

```
--output-format stream-json --verbose --input-format stream-json
--model haiku
--permission-prompt-tool stdio --permission-mode default
--setting-sources=
```

- `--permission-prompt-tool stdio` makes permission questions arrive in the stream instead of being decided by local settings.
- `--setting-sources=` (empty) keeps the device's own settings from allowing tools silently, so every tool call reaches the program.
- `--model haiku` is accepted; `system/init` reported `claude-haiku-5-5`. Other models are chosen the same way.
- No API key is passed. The session uses the device's own Claude Code login.
- On Windows the launcher was a `.cmd` file run through `cmd`; only simple arguments were tried.

## Message order

1. The program sends a `control_request` with `subtype: initialize`. It may register hooks: `{"hooks":{"PreToolUse":[{"matcher":"Bash","hookCallbackIds":["hook_0"]}]}}`.
2. The program sends the first user message: `{"type":"user","message":{"role":"user","content":"..."}}`.
3. Claude Code sends `system/init`. It carries the session id, model, version, working directory and a `capabilities` list. The list had 23 names on the Linux device, including `interrupt_receipt_v1`, `interrupt_cancel_queued_v1`, `msg_lifecycle_v1`, `sdk_mcp_tools_list_changed` and `mcp_call_check_permissions_v1`. A program can compare this list with what it needs and refuse to start when a name is missing. On the Windows device only the beginning of the list was compared by eye; a full match was not checked.
4. Turns follow: `assistant` messages, `user` messages with tool results, and a closing `result` message (for example `stop_reason: end_turn`).

A new `system/init` message arrives on every turn, not once per session.

## Permission requests

Before a tool runs, Claude Code sends a `control_request` with `subtype: can_use_tool` (tool name, input, request id). The program answers with a `control_response` carrying the same request id:

- allow: `{"behavior":"allow","updatedInput":<the original input>}` - the command ran on the remote device;
- deny: `{"behavior":"deny","message":"<reason>"}` - the tool result came back as an error with that reason, the model reported the command was denied, and no file was created.

## Hooks

A hook registered in `initialize` arrives as a `control_request` with `subtype: hook_callback` (callback id, hook input with `hook_event_name` and `tool_name`). The program answered `{"continue":true}`. The hook request comes before the permission request for the same tool call.

Live check (2026-12-01, Claude Code 2.1.332, model haiku, `--permission-prompt-tool stdio`, `--setting-sources=`): a `PreToolUse` hook registered for `Write|Edit|Bash` and answered with `{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"..."}}` stopped the call before any permission request, and no file appeared: a Write call, a Bash `echo > file` call, and a Write call under `--permission-mode acceptEdits` (a pre-approved write). The control case (the hook answered `{"continue":true}`, the permission request answered allow) created the file. So a hook deny is a hard stop that also covers shell commands and pre-approved writes.

The hook input of a `PreToolUse` callback (live, 2026-12-01) has the keys `cwd`, `effort`, `hook_event_name`, `permission_mode`, `prompt_id`, `session_id`, `tool_input`, `tool_name`, `tool_use_id`, `transcript_path`; for Write, `tool_input` has `file_path` and `content`.

## Bash sandbox

Live check (2026-12-01, Claude Code 2.1.332, Linux, bubblewrap 0.9.0, socat 1.8.0): with `--settings '{"sandbox":{"enabled":true,"failIfUnavailable":true,"allowUnsandboxedCommands":false,"autoAllowBashIfSandboxed":true}}'` a Bash command writing to the home folder failed with "Read-only file system" while a write in the working directory succeeded. Without `socat` the session refused to start ("sandbox required but unavailable … socat not installed"). By the Claude Code settings reference, sandboxed commands may write only to the working directory, the per-user temp directory and added directories; the sandbox exists on Linux, macOS and WSL2, not on native Windows. `--settings` applies even with `--setting-sources=`.

Further live checks (2026-12-01): `sandbox.filesystem.denyWrite` with the working directory makes a Bash write there fail ("Read-only file system") while a directory given with `--add-dir` stays writable under the sandbox. With `autoAllowBashIfSandboxed: true` a sandboxed Bash call sends no `can_use_tool` request at all; with `false` the request arrives as usual, so the program's permission rules still apply.

A directory given with `--add-dir` that lies inside a `denyWrite` directory is not writable either (live, 2026-12-01): deny-write covers everything below it. The probe output of `socat -V` (socat 1.8) has the version on a line starting "socat version", not on the first line (seen on a real binary).

## Messages between sessions

Seen 2026-12-01 (Claude Code 2.1.332) and in its documentation: by default a message from another session is held for the owner's approval when the two sessions are in different permission-mode classes (bypass versus prompting: auto, acceptEdits, dontAsk count as prompting); a background session has nobody to approve, so the message expires undelivered. `crossSessionInbound: "accept"` delivers without approval, but a project or local value applies only when it is stricter than the user settings or the `--settings` flag, so it must come from the user settings or from `--settings` at launch. A session's name changes when it is restarted (resumed), so a name is not a stable address.

## Interrupt

The program sends a `control_request` with `subtype: interrupt`. Claude Code answers with a `control_response` (`{"still_queued":[]}`), the running tool result says the user did not proceed, the stream contains the marker "Request interrupted by user for tool use", a `system/task_notification` with status `stopped` follows, and the turn ends with a `result` (`stop_reason: tool_use`). The session stays alive: the next user message got a normal answer. The long-running command was gone from the process list on both devices afterwards.

## Resume

A new process started with `--resume=<session id>` keeps the same session id in `system/init` and remembers the earlier conversation (a question about the first turn was answered correctly).

## Testing long commands

A plain `sleep 60` is blocked by Claude Code itself before it runs ("standalone sleep" is refused), so an interrupt test using it has nothing to interrupt. Use a long command that is not a bare sleep, for example `python3 -c 'import time; time.sleep(60)'` (on Windows: `ping -n 60 127.0.0.1`).

## Not verified

- Changing a tool input from a hook. (A hook deny is verified: see Hooks. Whether a hook allow lets a call skip the permission request is not verified.)
- A question from the model to the user (`AskUserQuestion`), `set_permission_mode`, `--include-partial-messages`, `control_cancel_request`, `can_use_tool` with `updatedPermissions`.
- An SSH drop in the middle of a turn (does the remote `claude` stay alive or die), buffering of a large stream, several sessions over one SSH connection.
- Running without `--setting-sources=` (device settings and permissions may allow tools without asking the program).
- A full character-by-character comparison of the capability list between the two Claude Code versions.
- Complex quoted arguments through `cmd` on Windows; only simple arguments were tried.

## Answering a question (AskUserQuestion)

Live check (2026-12-01, Claude Code 2.1.333, model haiku, `--permission-prompt-tool stdio`, `--setting-sources=`): the question arrives as `can_use_tool` with `tool_name: AskUserQuestion` and the input `{"questions":[{"question","header","options":[{"label","description"}],"multiSelect"}]}`. The program answered `{"behavior":"allow","updatedInput":{"questions":<the same questions>,"answers":{"<question text>":"blue"}}}`. The tool result came back as `The user answered: "Which colour do you prefer?"="blue". …` and the model's final text was `CHOSEN=blue`. The answer value is a label of an option or the owner's own text; for a multi-select question an array of labels (or labels joined with ", ").

## Live check of the whole loop (kapel serve)

2026-12-01, Claude Code 2.1.333, model haiku for executor and reviewer, a Linux device with bwrap and socat, kapel built from main 442d047: `kapel serve --project <sample> --journal <dir>/journal.jsonl --socket <dir>/core.sock` on a sample Python repository (calc.py, unittest; requirements R-001 add, R-002 sub; plan item P-1 with U-1 and U-2, U-2 depending on U-1). Both units went give-out → executor session → hand-in commit → gate in the sandbox (green) → reviewer session (accepted) → merge → done, U-2 after U-1, in about 12 minutes; main of the sample has both commits and its tests pass. The journal had 105 events: 4 sessions, 14 tool calls, each through the write-guard hook, 11 permission requests, 2 gate results, 2 review verdicts, 2 merges; no refusal, give-up, failed review or blocked merge. `kapel status` showed both units done; `kapel stop` stopped the core. Not covered by this run: permission_answered after a rule's answer (not journaled yet), a red gate or a failed review, several projects, restart.

## Tool server inside the program

Live check (Claude Code 2.1.335): the launch flags `--mcp-config '{"mcpServers":{"kapel":{"type":"sdk","name":"kapel"}}}' --strict-mcp-config` declare a tool server that lives inside the program.

- The CLI then sends a `control_request` with `subtype: mcp_message` (`server_name`, `message`). The messages are JSON-RPC: `initialize`, `notifications/initialized`, `tools/list`, `tools/call`.
- The program answers with a success `control_response` whose response body is `{"mcp_response":<JSON-RPC reply>}`. `notifications/initialized` has no id; it is answered with a result object anyway.
- A tool appears as `mcp__kapel__<name>`, still asks `can_use_tool`, and is listed as deferred (the model loads it itself).

Other facts of the same run:

- A `PreToolUse` hook callback registered for `Read` fires before a Read in the working folder, although no `can_use_tool` is sent for it.
- Command hooks given in `--settings` run although `--setting-sources=` is empty; exit code 2 blocks the call.
- `--settings '{"autoMemoryEnabled":false}'` with `--setting-sources=` gave no memory or personal instruction files.
- `--append-system-prompt` and `--agents` (JSON: name -> `{description, prompt}`) were honoured.
