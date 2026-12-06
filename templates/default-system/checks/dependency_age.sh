#kapel setting: dependency_audit
# Reads the registry-sourced packages of the Cargo.lock and requirements*.txt files and refuses dependencies missing from the registry list or too new.
# Without a prepared list the check is skipped with a note. The list is a file named by KAPEL_REGISTRY_LIST with lines package|version|published (seconds since 1970).
list="${KAPEL_REGISTRY_LIST:-}"
days="${KAPEL_SETTING_NEW_DEPENDENCY_MIN_AGE_DAYS:-7}"
if [ -z "$list" ]; then
  echo 'note: dependency age not checked: no registry list prepared'
  exit 0
fi
if [ ! -r "$list" ] || [ -d "$list" ]; then
  echo 'finding: - | registry list unreadable'
  exit 1
fi
now=$(date +%s)
found=0
# Prints "package version line" for each dependency of a file.
dependencies() {
  case "$1" in
    *Cargo.lock)
      awk '{sub(/\r$/, "")} /^\[\[package\]\]/{n=""; v=""} /^name = /{gsub(/"/, "", $3); n=$3; l=NR} /^version = /{gsub(/"/, "", $3); v=$3} /^source = "registry\+/&&n!=""&&v!=""{print n, v, l}' "$1" ;;
    *)
      awk -F'==' '{sub(/\r$/, "")} /^[A-Za-z0-9_.-]+==/{v=$2; sub(/[ ;#].*/, "", v); print $1, v, NR}' "$1" ;;
  esac
}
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
    if [ -z "$published" ]; then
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
done < <(find . \( -name Cargo.lock -o -name 'requirements*.txt' \) -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
exit "$found"
