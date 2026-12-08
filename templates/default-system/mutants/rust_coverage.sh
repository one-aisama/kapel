# Prints one path:line per covered line of the Rust folder it runs in; paths are relative to it.
# Reads the lcov output of cargo llvm-cov: lines with a hit count above 0 are covered.
# Needs cargo-llvm-cov; when it is missing the script notes it, reports the tool and exits 69.
if ! lcov=$(cargo llvm-cov --lcov 2>/dev/null); then
  echo "note: cargo-llvm-cov is missing, no coverage was measured"
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: cargo-llvm-cov" >>"$KAPEL_TOOL_REPORT"
  # 69 is the missing-tool exit code.
  exit 69
fi
printf '%s\n' "$lcov" | awk -F'[:,]' -v root="$(pwd)/" '
  $1 == "SF" { file = $2; if (index(file, root) == 1) file = substr(file, length(root) + 1) }
  $1 == "DA" && $3 + 0 > 0 { print file ":" $2 }'
