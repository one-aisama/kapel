#!/bin/bash
#kapel setting: ui_accessibility=check
#kapel step: skeleton
file=.kapel/project.toml
grep -qE '^[[:space:]]*user_interface[[:space:]]*=[[:space:]]*true([[:space:]#]|$)' "$file" 2>/dev/null || exit 0
if ! grep -qE "^[[:space:]]*accessibility_command[[:space:]]*=[[:space:]]*[\"'][[:space:]]*[^\"'[:space:]]" "$file"; then
  echo "finding: .kapel/project.toml | no accessibility_command declared for the user interface (WCAG 2.2)"
  exit 1
fi
