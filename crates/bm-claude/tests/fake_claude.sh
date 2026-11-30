#!/bin/sh
# Stand-in for claude. Prints an init line (session_id is its own pid), then echoes each input line.
# Argument "ctl": after the first input line, ask can_use_tool (q1).
# Argument "hook": like "ctl", then also hook_callback (q2).
# Argument "closed": read the first input line, close own input, ask can_use_tool (q1), stay alive.
# Argument "args": after init, print a line with the own arguments (checks --resume).
# Argument "wrap": echo each input line inside {"type":"echo","line":<line>} (parsed as Other, so the whole line is compared).
# Argument "noise": a non-JSON line, an empty line, a valid line, stderr lines (one not UTF-8, then a good one), then bytes that are not UTF-8.
# Argument "exit": exit right after init. Argument "hang": after input closes, stay alive (same pid).
echo "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"$$\",\"model\":\"fake\",\"capabilities\":[]}"
if [ "$1" = noise ]; then
  echo 'not json'; echo ''; echo '{"type":"system","subtype":"after"}'; echo boom >&2; printf '\377\n' >&2; echo after-bad >&2; printf '\377\n'; exit 0
fi
[ "$1" = exit ] && exit 0
[ "$1" = args ] && echo "{\"type\":\"system\",\"subtype\":\"args\",\"args\":\"$*\"}"
if [ "$1" = closed ]; then
  IFS= read -r line
  exec 0<&-
  echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}'
  exec sleep 60
fi
while IFS= read -r line; do
  if [ "$1" = wrap ]; then printf '{"type":"echo","line":%s}\n' "$line"; else printf '%s\n' "$line"; fi
  if { [ "$1" = ctl ] || [ "$1" = hook ]; } && [ -z "$sent" ]; then
    sent=1
    echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}'
    [ "$1" = hook ] && echo '{"type":"control_request","request_id":"q2","request":{"subtype":"hook_callback","callback_id":"hook_0","input":{}}}'
  fi
done
[ "$1" = hang ] && exec sleep 60
