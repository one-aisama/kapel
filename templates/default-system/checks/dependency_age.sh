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
# True when a manifest declares a third-party dependency; path and workspace ones are the project's own.
declares() {
  case "$1" in
    */package.json)
      tr -d '\r\n' < "$1" | grep -oE '"(d|devD|optionalD|peerD)ependencies"[[:space:]]*:[[:space:]]*\{[^}]*\}' |
        sed 's/^[^{]*{//' | grep -oE ':[[:space:]]*"[^"]*"' | grep -qvE '"(file|link|workspace):' ;;
    *)
      awk '{sub(/\r$/, "")} /^[ \t]*(#|$)/{next}
        a{if ($0~/["\047]/) f=1; if ($0~/\]/) a=0; next}
        /^[ \t]*\[/{if (one&&!own) f=1; s=$0; sub(/#.*/, "", s); gsub(/[][ \t]/, "", s); own=0
          one=(s~/(^|\.)(dev-|build-)?dependencies\.[^.]+$/); many=(s~/(^|\.)(dev-|build-)?dependencies$/); next}
        {mine=($0~/(^|[{,. \t])path[ \t]*=/ || $0~/workspace[ \t]*=[ \t]*true/)}
        one&&mine{own=1}
        many&&!mine&&$0!~/^[ \t]*python[ \t]*=/{f=1}
        s=="project"&&/^[ \t]*dynamic[ \t]*=.*["\047]dependencies/{f=1}
        (s=="project"&&/^[ \t]*dependencies[ \t]*=/) || (s=="tool.uv"&&/^[ \t]*dev-dependencies[ \t]*=/) || ((s=="project.optional-dependencies"||s=="dependency-groups")&&/=[ \t]*\[/){
          v=$0; sub(/^[^=]*=/, "", v); if (v~/["\047]/) f=1; if (v!~/\]/) a=1}
        END{exit !(f || (one&&!own))}' "$1" ;;
  esac
}
# With no file to judge the check gives no result, unless the manifests declare nothing to lock.
nothing_to_analyse() {
  echo 'note: nothing to analyse: no Cargo.lock, uv.lock, package-lock.json or requirements*.txt'
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: nothing-to-analyse" >>"$KAPEL_TOOL_REPORT"
  exit 69
}
if [ -z "$(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -type f -not -path '*/target/*' -not -path '*/.git/*')" ]; then
  manifests=0
  while IFS= read -r -d '' file; do
    declares "$file" && nothing_to_analyse
    manifests=$((manifests + 1))
  done < <(find . \( -name Cargo.toml -o -name pyproject.toml -o -name package.json \) -type f -not -path '*/target/*' -not -path '*/.git/*' -not -path '*/node_modules/*' -print0)
  [ "$manifests" -gt 0 ] || nothing_to_analyse
  echo "note: 0 packages checked: no third-party dependency in $manifests manifest(s)"
  exit 0
fi
if [ -z "$list" ]; then
  while IFS= read -r -d '' file; do
    if [ -f "$file" ] && [ -n "$(dependencies "$file")" ]; then
      echo 'note: dependency age not checked: no registry list prepared'
      no_result
    fi
  done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
  echo 'note: 0 packages checked'
  exit 0
fi
if [ ! -r "$list" ] || [ -d "$list" ]; then
  echo 'finding: - | registry list unreadable'
  exit 1
fi
now=$(date +%s)
found=0
unjudged=0
checked=0
while IFS= read -r -d '' file; do
  [ -f "$file" ] || continue
  while read -r name version line; do
    if [ -z "$days" ] || [ -n "${days//[0-9]/}" ]; then
      echo "finding: - | the age limit $days is not a whole number of days"
      exit 1
    fi
    checked=$((checked + 1))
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
[ "$found" = 1 ] || echo "note: $checked packages checked"
exit "$found"
