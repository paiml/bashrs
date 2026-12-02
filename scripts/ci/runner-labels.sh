#!/usr/bin/env bash
# ORDER 146 checker: no job of a pull_request workflow runs on clean-room, and the
# named release jobs keep it. Exit 0 PASS, 1 FAIL (one line per defect).
set -u
dir="${1:-.github/workflows}"
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

# Per workflow: "PR file" when pull_request is a trigger; "CR file job" for each
# job whose runs-on names clean-room.
for f in "$dir"/*.yml; do
  awk -v file="$(basename "$f")" '
    /^on:/ { on = 1; next }
    /^[a-z]/ { on = 0 }
    on && /^  pull_request:/ { pr = 1 }
    /^jobs:/ { injobs = 1; next }
    injobs && /^  [A-Za-z0-9_-]+:[[:space:]]*$/ { job = $1; sub(/:$/, "", job) }
    injobs && /runs-on:/ && /clean-room/ { print "CR", file, job }
    END { if (pr) print "PR", file }
  ' "$f" >> "$tmp"
done

fails=0
while read -r kind file job; do
  [ "$kind" = CR ] || continue
  if grep -qxF "PR $file" "$tmp"; then
    echo "FAIL pull_request job on clean-room: $file $job"; fails=$((fails + 1))
  fi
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
