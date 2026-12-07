#!/bin/bash
#kapel setting: ui_accessibility=check
#kapel when: user_interface
#kapel step: gate
# Runs the accessibility command (WCAG 2.2) that .kapel/project.toml declares for the user interface.
# The exit code of the command is the exit code of the check.
file=.kapel/project.toml
command=$(grep -m 1 -E '^[[:space:]]*accessibility_command[[:space:]]*=' "$file" 2>/dev/null |
  sed -E 's/^[^=]*=[[:space:]]*//; s/[[:space:]]+$//; s/^"(.*)"$/\1/; s/\\"/"/g')
if [ -z "$command" ]; then
  echo "finding: .kapel/project.toml | no accessibility_command declared for the user interface (WCAG 2.2)"
  exit 1
fi
bash -o pipefail -c "$command"
