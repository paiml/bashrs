#!/usr/bin/env bash
# Runner-label checker: no job of a pull_request workflow runs on clean-room (by any
# label set that can match it), every reusable sovereign-ci call in one passes
# runs_on off clean-room, and the named release jobs keep clean-room.
#
# SCOPE (line-pattern scan, not a YAML parse; no Python allowed in this repo):
#   - reads top-level *.yml and *.yaml in the directory (no recursion)
#   - trigger: `on:` / `"on":` / `'on':`, scalar, flow [..] or block list/map form; the
#     block list may sit at column 0 (`on:` then `- push` at column 0 is read)
#   - PR trigger: pull_request OR pull_request_target (both run on pull requests)
#   - jobs: the job names are the keys at the first indent under `jobs:`, any width
#   - runs-on / runs_on: literal scalar, flow sequence, or block sequence whose `- ` items sit
#     at the key's own indent or deeper; a PR job whose runs-on collects no labels FAILS
#     (unknown = fail closed), and so does a ${{ }} expression on a PR job (cannot be checked)
#   - sovereign-ci call: a `uses:` line naming sovereign-ci.yml under `jobs:`
#   - repeated keys inside one with: block (GitHub refuses the workflow)
#   NOT checked: YAML anchors/aliases, multi-document files, keys written with
#   escapes, a callee workflow's own runs-on (reusable workflows), and any job
#   whose runs-on is set only through a matrix or an include.
# Comment lines are ignored. Exit 0 PASS, 1 FAIL (one line per defect).
set -u
dir="${1:-.github/workflows}"
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
SOV="paiml/.github/.github/workflows/sovereign-ci.yml"
shopt -s nullglob

# Per workflow, one record per fact:
#   PR file                       a trigger is pull_request (scalar, flow, list or block form)
#   LB file job key labels        a runs-on / runs_on value, labels normalised to one space-separated list
#                                 (flow and block sequences both read; key is runs-on or runs_on)
#   RU file job                   the job calls sovereign-ci.yml (default runs_on = clean-room)
for f in "$dir"/*.yml "$dir"/*.yaml; do
  awk -v file="$(basename "$f")" -v sov="$SOV" '
    function norm(s) {
      gsub(/[][",\047]/, " ", s); gsub(/[ \t]+/, " ", s)
      sub(/^ /, "", s); sub(/ $/, "", s); return s
    }
    function emit(k, labels) { print "LB", file, job, k, norm(labels) }
    BEGIN { on = 0; rb = 0; injobs = 0; pr = 0 }
    {
      line = $0
      sub(/^[ \t]*#.*$/, "", line)     # full-line comment
      sub(/[ \t]+#.*$/, "", line)      # trailing comment
      if (line ~ /^[ \t]*$/) next
      ind = match(line, /[^ ]/) - 1
      if (rb) {
        if (line ~ /^[ \t]*-[ \t]/ && ind >= rind) {
          sub(/^[ \t]*-[ \t]*/, "", line); blabels = blabels " " line; next
        }
        emit(rkey, blabels); rb = 0
      }
      if (line ~ /^[\042\047]?on[\042\047]?:/) {
        on = 1; rest = line; sub(/^[\042\047]?on[\042\047]?:/, "", rest)
        if (rest ~ /(^|[^a-z_])pull_request(_target)?([^a-z_]|$)/) pr = 1
        next
      }
      # a column-0 key ends on: (jobs: included); a column-0 "- " item stays inside the on: list
      if (line ~ /^[^ \t-]/) { on = 0; injobs = 0 }
      if (on && line ~ /^[ \t]*-?[ \t]*pull_request(_target)?[ \t]*(:|$)/) pr = 1
      if (line ~ /^jobs:/) { injobs = 1; jind = -1; next }
      if (injobs && line ~ /^[ \t]+[A-Za-z0-9_-]+:[ \t]*$/) {
        if (jind < 0) jind = ind
        if (ind == jind) { job = line; sub(/^[ \t]+/, "", job); sub(/:[ \t]*$/, "", job) }
      }
      if (injobs && line ~ /^[ \t]+runs[-_]on:/) {
        k = (line ~ /runs_on:/) ? "runs_on" : "runs-on"
        v = line; sub(/^[ \t]+runs[-_]on:/, "", v)
        if (v ~ /^[ \t]*$/) { rb = 1; rind = ind; rkey = k; blabels = "" }
        else emit(k, v)
      }
      if (injobs && index(line, sov) && line ~ /uses:/) print "RU", file, job
    }
    END {
      if (rb) emit(rkey, blabels)
      if (pr) print "PR", file
    }
  ' "$f" >> "$tmp"
  # DUP file key first second: a key repeated inside one with: mapping. GitHub refuses such a
  # workflow, so it runs no jobs; the head shows no checks at all.
  awk -v file="$(basename "$f")" '
    BEGIN { inwith = 0; wind = 0; cind = -1 }
    {
      line = $0
      sub(/^[ \t]*#.*$/, "", line)
      sub(/[ \t]+#.*$/, "", line)
      if (line ~ /^[ \t]*$/) next
      ind = match(line, /[^ ]/) - 1
      if (inwith && ind <= wind) { inwith = 0; split("", seen) }
      if (!inwith && line ~ /^[ \t]*with:[ \t]*$/) {
        inwith = 1; wind = ind; cind = -1; split("", seen); next
      }
      if (inwith) {
        if (cind < 0 && ind > wind) cind = ind
        if (ind == cind && line ~ /^[ \t]*[A-Za-z0-9_-]+:/) {
          k = line; sub(/^[ \t]*/, "", k); sub(/:.*$/, "", k)
          if (k in seen) printf "DUP %s %s %d %d\n", file, k, seen[k], NR
          else seen[k] = NR
        }
      }
    }' "$f" >> "$tmp"
done

fails=0
fail() { echo "FAIL $1"; fails=$((fails + 1)); }
cr="$(mktemp)"; ro="$(mktemp)"
trap 'rm -f "$tmp" "$cr" "$ro"' EXIT

while read -r kind file key first second; do
  [ "$kind" = DUP ] || continue
  fail "repeated key $key in a with: block: $file lines $first and $second"
done < "$tmp"

while read -r kind file job key labels; do
  [ "$kind" = LB ] || continue
  padded=" $labels "
  if [[ "$padded" == *" clean-room "* ]]; then
    echo "CR $file $job" >> "$cr"
    if grep -qxF "PR $file" "$tmp"; then
      fail "pull_request job on clean-room: $file $job"
    fi
  fi
  if [[ "$labels" == *'${{'* ]] && grep -qxF "PR $file" "$tmp"; then
    fail "pull_request job runs-on is an expression (cannot be checked): $file $job"
  fi
  # A PR job whose runs-on collects no labels (empty scalar, or a block whose items were not read)
  # is unknown, so it fails closed.
  if [ -z "$labels" ] && grep -qxF "PR $file" "$tmp"; then
    fail "pull_request job runs-on collects no labels: $file $job"
  fi
  if [ "$key" = runs_on ] && [[ "$padded" == *" tier2 "* ]]; then
    echo "RO $file $job" >> "$ro"
  fi
  # A PR job whose runs-on names only generic self-hosted labels can be matched by clean-room
  # runners (GitHub matches the runner label subset), so it has no pool label that excludes it.
  if [ "$key" = runs-on ] && grep -qxF "PR $file" "$tmp" && [ -n "$labels" ]; then
    generic=1
    for t in $labels; do
      case "${t,,}" in self-hosted|x64|arm64|linux) ;; *) generic=0 ;; esac
    done
    if [ "$generic" = 1 ]; then
      fail "pull_request job runs on generic self-hosted labels only (clean-room matches): $file $job"
    fi
  fi
done < "$tmp"

while read -r kind file job; do
  [ "$kind" = RU ] || continue
  if grep -qxF "PR $file" "$tmp" && ! grep -qxF "RO $file $job" "$ro"; then
    fail "pull_request sovereign-ci call without runs_on tier2: $file $job"
  fi
done < "$tmp"

# Release jobs that must keep clean-room (file:job).
for pair in release.yml:release binary-release.yml:build binary-release.yml:summary; do
  file="${pair%%:*}"; job="${pair#*:}"
  if ! grep -qxF "CR $file $job" "$cr"; then
    fail "release job lost clean-room: $file $job"
  fi
done

if [ "$fails" -ne 0 ]; then exit 1; fi
echo "runner-labels: PASS"
