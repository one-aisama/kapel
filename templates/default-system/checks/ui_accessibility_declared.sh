#!/bin/bash
#kapel setting: ui_accessibility=check
#kapel step: skeleton
file=.kapel/project.toml
grep -qE '^[[:space:]]*user_interface[[:space:]]*=[[:space:]]*true([[:space:]#]|$)' "$file" 2>/dev/null || exit 0
line=$(grep -m 1 -E '^[[:space:]]*accessibility_command[[:space:]]*=' "$file" 2>/dev/null)
value=${line#*=}
basic='^[[:space:]]*"(([^"\\]|\\["\\])*)"[[:space:]]*(#.*)?$'
literal="^[[:space:]]*'([^']*)'[[:space:]]*(#.*)?\$"
command=
if [[ $value =~ $basic ]]; then
  command=$(printf '%s' "${BASH_REMATCH[1]}" | sed -E 's/\\(["\\])/\1/g')
elif [[ $value =~ $literal ]]; then
  command=${BASH_REMATCH[1]}
fi
if [[ ! $command =~ [^[:space:]] ]]; then
  echo "finding: .kapel/project.toml | no readable accessibility_command for the user interface (WCAG 2.2): write it on one line as \"command\" (escapes \\\" and \\\\ only) or 'command'"
  exit 1
fi
