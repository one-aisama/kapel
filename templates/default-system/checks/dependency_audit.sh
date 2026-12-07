#kapel setting: dependency_audit
# Reads Cargo.lock, uv.lock, package-lock.json and requirements*.txt files and refuses dependencies named in the advisory list.
# The list is a file named by KAPEL_ADVISORY_LIST with lines package|version|severity|id (version exact or *).
list="${KAPEL_ADVISORY_LIST:-}"
# Prints "package version line" for each dependency of a file.
dependencies() {
  case "$1" in
    *Cargo.lock)
      awk '{sub(/\r$/, "")} /^name = /{gsub(/"/, "", $3); n=$3; l=NR} /^version = /&&n!=""{gsub(/"/, "", $3); print n, $3, l; n=""}' "$1" ;;
    */package-lock.json)
      # npm writes one member a line, in the indentation of the project: the first line of an entry gives it.
      awk '{sub(/\r$/, ""); match($0, /^[ \t]*/); d=RLENGTH; t=substr($0, d+1)}
        t ~ /^"([^"]*\/)?node_modules\/[^"]+": *\{$/{split(t, q, "\""); n=q[2]; sub(/.*node_modules\//, "", n); v=""; k=0; i=d; m=-1; l=NR; next}
        n!=""&&m<0{m=d}
        n!=""&&d==m&&t~/^"(name|version)":/{split(t, q, "\""); if (q[2]=="name") n=q[4]; else v=q[4]}
        n!=""&&d==m&&t~/^"link": *true/{k=1}
        n!=""&&d==i&&t~/^\}/{if (v!=""&&!k) print n, v, l; n=""}' "$1" ;;
    */uv.lock)
      awk '{sub(/\r$/, "")} /^\[\[package\]\]/{n=""; v=""} /^name = /{gsub(/"/, "", $3); n=$3; l=NR} /^version = /{gsub(/"/, "", $3); v=$3} /^source = ("registry\+|\{ registry = )/&&n!=""&&v!=""{print n, v, l}' "$1" ;;
    *)
      awk -F'==' '{sub(/\r$/, "")} /^[A-Za-z0-9_.-]+==/{v=$2; sub(/[ ;#].*/, "", v); print $1, v, NR}' "$1" ;;
  esac
}
# 69 is the missing-tool exit code: no result.
no_result() {
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: advisory-list" >>"$KAPEL_TOOL_REPORT"
  exit 69
}
if [ -z "$list" ]; then
  while IFS= read -r -d '' file; do
    [ -f "$file" ] || continue
    # The project's own, path and git crates get no list: only registry packages count.
    case "$file" in
      *Cargo.lock) grep -q '^source = "registry+' "$file" ;;
      *) [ -n "$(dependencies "$file")" ] ;;
    esac
    if [ $? = 0 ]; then
      echo 'note: dependency audit not run: no advisory list prepared'
      no_result
    fi
  done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
  exit 0
fi
if [ ! -r "$list" ] || [ -d "$list" ]; then
  echo 'finding: - | advisory list unreadable'
  exit 1
fi
level="${KAPEL_SETTING_DEPENDENCY_AUDIT:-high}"
found=0
report() {
  echo "finding: $1:$2 | $3 $4 is in advisory $5"
  found=1
}
while IFS= read -r -d '' file; do
  [ -f "$file" ] || continue
  while read -r name version line; do
    while IFS='|' read -r pkg ver severity id || [ -n "$pkg" ]; do
      [ "$pkg" = "$name" ] || continue
      [ "$ver" = '*' ] || [ "$ver" = "$version" ] || continue
      case "$level:$severity" in
        any:*|high:high|high:critical) report "$file" "$line" "$name" "$version" "$id" ;;
      esac
    done < <(tr -d '\r' < "$list")
  done < <(dependencies "$file")
done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
exit "$found"
