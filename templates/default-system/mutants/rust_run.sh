# Judges the one mutant named by KAPEL_MUTANT_PATH, KAPEL_MUTANT_LINE and KAPEL_MUTANT_CHANGE.
# Exits non-zero when the tests caught it (killed) and 0 when it survived.
# Needs cargo-mutants; when it is missing the script notes it, reports the tool and exits 69.
if ! cargo mutants --version >/dev/null 2>&1; then
  echo "note: cargo-mutants is missing, the mutant was not judged"
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: cargo-mutants" >>"$KAPEL_TOOL_REPORT"
  # 69 is the missing-tool exit code.
  exit 69
fi
# cargo mutants cannot limit to a line, so the mutant is picked by its listed name path:line:column: change.
esc() { printf '%s' "$1" | sed 's/[][\.*^$+?(){}|/]/\\&/g'; }
name="^$(esc "$KAPEL_MUTANT_PATH"):$(esc "$KAPEL_MUTANT_LINE"):[0-9]+: $(esc "$KAPEL_MUTANT_CHANGE")\$"
cargo mutants --file "$KAPEL_MUTANT_PATH" --re "$name" >&2
case $? in
  # All mutants were caught: killed.
  0) exit 1 ;;
  # A mutant was missed: it survived.
  2) exit 0 ;;
  # Anything else is no verdict; it must not look like a survivor.
  *) exit 1 ;;
esac
