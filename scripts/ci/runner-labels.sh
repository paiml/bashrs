#!/usr/bin/env bash
# ORDER 146 checker: no job of a pull_request workflow runs on clean-room, every
# reusable sovereign-ci call in one passes runs_on off clean-room, and the named
# release jobs keep clean-room. Exit 0 PASS, 1 FAIL (one line per defect).
set -u
dir="${1:-.github/workflows}"
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
SOV="paiml/.github/.github/workflows/sovereign-ci.yml"

# Per workflow, one record per fact:
#   PR file                 pull_request is a trigger
#   CR file job             a runs-on or runs_on line names clean-room
#   RU file job             the job calls sovereign-ci.yml (default runs_on = clean-room)
#   RO file job             the job passes runs_on with tier2
for f in "$dir"/*.yml; do
  awk -v file="$(basename "$f")" -v sov="$SOV" '
    /^on:/ { on = 1; next }
    /^[a-z]/ { on = 0 }
    on && /^  pull_request:/ { pr = 1 }
    /^jobs:/ { injobs = 1; next }
    injobs && /^  [A-Za-z0-9_-]+:[[:space:]]*$/ { job = $1; sub(/:$/, "", job) }
    injobs && /runs[-_]on:/ && /clean-room/ { print "CR", file, job }
    injobs && /uses:/ && index($0, sov) { print "RU", file, job }
    injobs && /runs_on:/ && /tier2/ { print "RO", file, job }
    END { if (pr) print "PR", file }
  ' "$f" >> "$tmp"
done

fails=0
while read -r kind file job; do
  case "$kind" in
    CR)
      if grep -qxF "PR $file" "$tmp"; then
        echo "FAIL pull_request job on clean-room: $file $job"; fails=$((fails + 1))
      fi ;;
    RU)
      if grep -qxF "PR $file" "$tmp" && ! grep -qxF "RO $file $job" "$tmp"; then
        echo "FAIL pull_request sovereign-ci call without runs_on tier2: $file $job"; fails=$((fails + 1))
      fi ;;
  esac
done < "$tmp"

# Release jobs that must keep clean-room (ORDER 146, file:job).
for pair in release.yml:release binary-release.yml:build binary-release.yml:summary; do
  file="${pair%%:*}"; job="${pair#*:}"
  if ! grep -qxF "CR $file $job" "$tmp"; then
    echo "FAIL release job lost clean-room: $file $job"; fails=$((fails + 1))
  fi
done

if [ "$fails" -ne 0 ]; then exit 1; fi
echo "runner-labels: PASS"
