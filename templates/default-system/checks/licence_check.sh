#kapel setting: licence_check
# Judges the licence of each Rust and npm dependency against the allowed SPDX identifiers.
# The list is .kapel/allowed-licences.txt, one identifier per line, or the permissive ones below.
mode=${KAPEL_SETTING_LICENCE_CHECK:-report}
[ "$mode" != off ] || exit 0
if [ -f .kapel/allowed-licences.txt ]; then
  allowed=$(tr -d ' \t\r' <.kapel/allowed-licences.txt)
else
  allowed=$(printf '%s\n' MIT MIT-0 Apache-2.0 BSD-2-Clause BSD-3-Clause 0BSD ISC Zlib BSL-1.0 CC0-1.0 Unlicense Unicode-3.0 Unicode-DFS-2016)
fi
found=0
missing=0
# Notes a stack whose licences cannot be read: the arguments are the note and the name of what is missing.
blind() {
  echo "note: $1, the licences were not checked"
  [ "$mode" = gate ] || return 0
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: $2" >>"$KAPEL_TOOL_REPORT"
  missing=1
}
# Recursive descent over the words of one expression: AND binds tighter than OR; each level leaves 1 or 0 in r.
either() {
  both
  local v=$r
  while [ "${word[pos]}" = OR ]; do
    pos=$((pos + 1))
    both
    v=$((v || r))
  done
  r=$v
}
both() {
  one
  local v=$r
  while [ "${word[pos]}" = AND ]; do
    pos=$((pos + 1))
    one
    v=$((v && r))
  done
  r=$v
}
one() {
  local t=${word[pos]}
  pos=$((pos + 1))
  r=0
  case $t in
    '(')
      either
      [ "${word[pos]}" = ')' ] || bad=1
      pos=$((pos + 1))
      ;;
    '' | ')' | AND | OR | WITH) bad=1 ;;
    *)
      # A trailing + allows later versions and an exception only adds permissions, so the named licence decides.
      grep -qxF -e "$t" -e "${t%+}" <<<"$allowed" && r=1
      [ "${word[pos]}" != WITH ] || pos=$((pos + 2))
      ;;
  esac
}
# The arguments are the lock file, the package name, its version and its licence expression.
judge() {
  local prefix='note:' text=${4//\// OR }
  [ "$mode" != gate ] || prefix="finding: $1 |"
  if [ -z "$4" ]; then
    echo "$prefix $2 $3 has no licence"
    found=1
    return
  fi
  text=${text//(/ ( }
  text=${text//)/ ) }
  read -ra word <<<"$text"
  pos=0
  bad=0
  either
  if [ "$r" -eq 0 ] || [ "$bad" -ne 0 ] || [ "$pos" -ne "${#word[@]}" ]; then
    echo "$prefix $2 $3 has the licence $4, which is not allowed"
    found=1
  fi
}
rust_stack() {
  local json code packages name version id licence
  json=$(cargo metadata --offline --format-version 1 2>/dev/null)
  code=$?
  packages=$(printf '%s' "$json" | grep -oE '\{"name":"[^"]*","version":"[^"]*","id":"[^"]*","license":(null|"[^"]*")')
  # Every workspace has a package of its own, so none read means the output was not understood.
  if [ "$code" -ne 0 ] || [ -z "$packages" ]; then
    blind 'cargo metadata gave no package list' cargo-metadata
    return
  fi
  while IFS='"' read -r _ _ _ name _ _ _ version _ _ _ id _ _ _ licence _; do
    [[ $id != path+* ]] || continue
    judge Cargo.lock "$name" "$version" "$licence"
  done <<<"$packages"
}
npm_stack() {
  local name version licence
  # Only lock files of version 2 or 3, written line by line, list the node_modules entries.
  if ! grep -qE '^[[:space:]]*"lockfileVersion": *[23]' package-lock.json; then
    blind 'package-lock.json has no list of node_modules entries' npm-licence-data
    return
  fi
  # The fields of an entry stand at the indentation of its first line; a link points to a folder of the project.
  while IFS='|' read -r name version licence; do
    judge package-lock.json "$name" "$version" "$licence"
  done < <(awk '
    function value() { split($0, q, "\""); return q[4] }
    function flush() { if (name != "" && !link) print name "|" version "|" licence; name = "" }
    { sub(/\r$/, ""); match($0, /^[ \t]*/); depth = RLENGTH }
    name != "" && !inner { inner = depth }
    name != "" && depth < inner { flush() }
    /^[ \t]*"([^"]*\/)?node_modules\/[^"]*": *\{/ {
      split($0, q, "\""); name = q[2]; sub(/.*node_modules\//, "", name)
      version = licence = ""; link = inner = 0
      if ($0 ~ /\{\},?$/) flush()
      next
    }
    name != "" && depth == inner && /^[ \t]*"version":/ { version = value() }
    name != "" && depth == inner && /^[ \t]*"license":/ { licence = value() }
    name != "" && depth == inner && /^[ \t]*"link": *true/ { link = 1 }
  ' package-lock.json)
}
[ -f Cargo.toml ] && rust_stack
[ -f package-lock.json ] && npm_stack
if [ -f requirements.txt ] || [ -f pyproject.toml ]; then
  blind 'the locked files of Python do not name licences' python-licence-data
fi
[ "$mode" = gate ] || exit 0
[ "$found" -eq 0 ] || exit 1
# 69 is the missing-tool exit code.
[ "$missing" -eq 0 ] || exit 69
exit 0
