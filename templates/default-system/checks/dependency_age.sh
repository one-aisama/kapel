#kapel setting: dependency_audit
# Reads the registry-sourced packages of the Cargo.lock, uv.lock, package-lock.json and requirements*.txt files and refuses dependencies missing from the registry list or too new.
# With dependencies and no prepared list the check gives no result. The list is a file named by KAPEL_REGISTRY_LIST with lines package|version|published (seconds since 1970).
# KAPEL_REGISTRY_LIST_KEPT=1 marks an older kept list: a package it lacks cannot be judged.
list="${KAPEL_REGISTRY_LIST:-}"
days="${KAPEL_SETTING_NEW_DEPENDENCY_MIN_AGE_DAYS:-7}"
# Prints "package version line" for each dependency of a file.
dependencies() {
  case "$1" in
    */package-lock.json)
      # npm writes one member a line, in the indentation of the project: the first line of an entry gives it.
      awk '{sub(/\r$/, ""); match($0, /^[ \t]*/); d=RLENGTH; t=substr($0, d+1)}
        t ~ /^"([^"]*\/)?node_modules\/[^"]+": *\{$/{split(t, q, "\""); n=q[2]; sub(/.*node_modules\//, "", n); v=""; k=0; i=d; m=-1; l=NR; next}
        n!=""&&m<0{m=d}
        n!=""&&d==m&&t~/^"(name|version)":/{split(t, q, "\""); if (q[2]=="name") n=q[4]; else v=q[4]}
        n!=""&&d==m&&(t~/^"link": *true/||t~/^"resolved": *"(git|file:)/){k=1}
        n!=""&&d==i&&t~/^\}/{if (v!=""&&!k) print n, v, l; n=""}' "$1" ;;
    *Cargo.lock|*/uv.lock)
      awk '{sub(/\r$/, "")} /^\[\[package\]\]/{n=""; v=""} /^name = /{gsub(/"/, "", $3); n=$3; l=NR} /^version = /{gsub(/"/, "", $3); v=$3} /^source = ("registry\+|\{ registry = )/&&n!=""&&v!=""{print n, v, l}' "$1" ;;
    *)
      awk -F'==' '{sub(/\r$/, "")} /^[A-Za-z0-9_.-]+==/{v=$2; sub(/[ ;#].*/, "", v); print $1, v, NR}' "$1" ;;
  esac
}
# 69 is the missing-tool exit code: no result.
no_result() {
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: registry-list" >>"$KAPEL_TOOL_REPORT"
  exit 69
}
if [ -z "$list" ]; then
  while IFS= read -r -d '' file; do
    if [ -f "$file" ] && [ -n "$(dependencies "$file")" ]; then
      echo 'note: dependency age not checked: no registry list prepared'
      no_result
    fi
  done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
  exit 0
fi
if [ ! -r "$list" ] || [ -d "$list" ]; then
  echo 'finding: - | registry list unreadable'
  exit 1
fi
now=$(date +%s)
found=0
unjudged=0
while IFS= read -r -d '' file; do
  [ -f "$file" ] || continue
  while read -r name version line; do
    if [ -z "$days" ] || [ -n "${days//[0-9]/}" ]; then
      echo "finding: - | the age limit $days is not a whole number of days"
      exit 1
    fi
    published=''
    while IFS='|' read -r pkg ver time || [ -n "$pkg" ]; do
      if [ "$pkg" = "$name" ] && [ "$ver" = "$version" ]; then
        published="$time"
        break
      fi
    done < <(tr -d '\r' < "$list")
    if [ -z "$published" ] && [ "$KAPEL_REGISTRY_LIST_KEPT" = 1 ]; then
      echo "note: $name $version is not in the older kept registry list"
      unjudged=1
    elif [ -z "$published" ]; then
      echo "finding: $file:$line | $name $version is not in the registry list"
      found=1
    elif [ -n "${published//[0-9]/}" ]; then
      echo "finding: $file:$line | $name $version has a publication time that is not a number"
      found=1
    elif [ $(( now - published )) -lt $(( days * 86400 )) ]; then
      echo "finding: $file:$line | $name $version is newer than $days days"
      found=1
    fi
  done < <(dependencies "$file")
done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
[ "$found" = 0 ] && [ "$unjudged" = 1 ] && no_result
exit "$found"
