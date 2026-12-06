#kapel setting: static_analysis
# Finds the stacks of the folder it runs in by their files and runs a static security analysis for each.
# Rust is analysed with clippy; the other stacks have no analyser yet.
found=0
# Prints a finding for each stack that has no analyser; the argument is the stack name.
other_stack() {
  echo "finding: - | no analyser for $1"
  found=1
}
rust_stack() {
  local out
  out=$(cargo clippy --locked --offline --all-targets --message-format short -- -D clippy::correctness -D clippy::suspicious 2>&1)
  local code=$?
  printf '%s\n' "$out" | sed -nE 's/^([^:[:space:]]+):([0-9]+):[0-9]+: (.*)$/finding: \1:\2 | \3/p'
  [ "$code" -eq 0 ] || found=1
}
[ -f Cargo.toml ] && rust_stack
if [ -f pyproject.toml ] || [ -f requirements.txt ]; then other_stack python; fi
[ -f package.json ] && other_stack javascript
exit "$found"
