# Prints one path:line:change per proposed mutant of the Rust folder it runs in.
# The folder is the one the script runs in; paths are relative to it.
# Needs cargo-mutants; when it is missing the script notes it, reports the tool and exits 69.
if ! list=$(cargo mutants --list 2>/dev/null); then
  echo "note: cargo-mutants is missing, no mutants were proposed"
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: cargo-mutants" >>"$KAPEL_TOOL_REPORT"
  # 69 is the missing-tool exit code.
  exit 69
fi
# cargo mutants prints path:line:column: change; the column is dropped.
printf '%s\n' "$list" | sed -nE 's/^([^: ]+):([0-9]+):([0-9]+:)? (.+)$/\1:\2:\4/p'
