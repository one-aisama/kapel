#kapel setting: licence_check
# Judges the licence of each Rust dependency against the allowed SPDX identifiers.
# The list is .kapel/allowed-licences.txt, one identifier per line, or the permissive ones below.
mode=${KAPEL_SETTING_LICENCE_CHECK:-report}
[ "$mode" != off ] && [ -f Cargo.toml ] || exit 0
if [ -f .kapel/allowed-licences.txt ]; then
  allowed=$(tr -d ' \t\r' <.kapel/allowed-licences.txt)
else
  allowed=$(printf '%s\n' MIT MIT-0 Apache-2.0 BSD-2-Clause BSD-3-Clause 0BSD ISC Zlib BSL-1.0 CC0-1.0 Unlicense Unicode-3.0 Unicode-DFS-2016)
fi
json=$(cargo metadata --offline --format-version 1 2>/dev/null)
code=$?
packages=$(printf '%s' "$json" | grep -oE '\{"name":"[^"]*","version":"[^"]*","id":"[^"]*","license":(null|"[^"]*")')
# Every workspace has a package of its own, so none read means the output was not understood.
if [ "$code" -ne 0 ] || [ -z "$packages" ]; then
  echo 'note: cargo metadata gave no package list, the licences were not checked'
  [ "$mode" = gate ] || exit 0
  [ -z "$KAPEL_TOOL_REPORT" ] || echo 'missing-tool: cargo-metadata' >>"$KAPEL_TOOL_REPORT"
  exit 69
fi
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
prefix='note:'
[ "$mode" != gate ] || prefix='finding: Cargo.lock |'
found=0
while IFS='"' read -r _ _ _ name _ _ _ version _ _ _ id _ _ _ licence _; do
  [[ $id != path+* ]] || continue
  if [ -z "$licence" ]; then
    echo "$prefix $name $version has no licence"
    found=1
    continue
  fi
  text=${licence//\// OR }
  text=${text//(/ ( }
  text=${text//)/ ) }
  read -ra word <<<"$text"
  pos=0
  bad=0
  either
  if [ "$r" -eq 0 ] || [ "$bad" -ne 0 ] || [ "$pos" -ne "${#word[@]}" ]; then
    echo "$prefix $name $version has the licence $licence, which is not allowed"
    found=1
  fi
done <<<"$packages"
[ "$mode" = gate ] || exit 0
exit "$found"
