#!/usr/bin/env bash
# Runner-label checker: no job of a pull_request workflow runs on clean-room (by any
# label set that can match it), every reusable sovereign-ci call in one passes
# runs_on off clean-room, and the named release jobs keep clean-room.
#
# SCOPE (line-pattern scan, not a YAML parse; no Python allowed in this repo). An ALLOWLIST:
#   - runs-on / runs_on is read only in these forms:
#       a plain scalar on one line (self-hosted, X64), or one ${{ expression }};
#       a quoted scalar on one line ("clean-room", or the JSON list '["self-hosted","tier2"]');
#       a single-line flow list [..] that closes on the same line;
#       a block list of `- item` lines (items are labels or expressions).
#   - every other form FAILS closed, on any job: block scalars, a flow list that does not close
#     on its line, a { } mapping, an anchor, alias or tag, an empty value with no list items.
#   - labels are compared case-insensitively (lowercased before every check).
#   - job keys under jobs: are unquoted (^[A-Za-z0-9_-]+:$); anything else at the job indent FAILS.
#   - a pull_request or pull_request_target word anywhere in the on: block (quoted or not, in a
#     key, list item or flow list) makes the file a PR file. Over-flagging is safe.
#   - a value, key or indent the scan cannot read FAILS; it is never passed over.
# NOT checked: a callee workflow's own runs-on (reusable workflows), a runs-on set only through a
# matrix, multi-document files, and keys written with escapes (an escape in on: FAILS).
# Comment lines are ignored. Exit 0 PASS, 1 FAIL (one line per defect, naming file and job).
set -u
dir="${1:-.github/workflows}"
SOV="paiml/.github/.github/workflows/sovereign-ci.yml"
tmp="$(mktemp)"; dup="$(mktemp)"; prf="$(mktemp)"; cr="$(mktemp)"; ro="$(mktemp)"; ruf="$(mktemp)"
trap 'rm -f "$tmp" "$dup" "$prf" "$cr" "$ro" "$ruf"' EXIT
shopt -s nullglob

# Per workflow, tab-separated records (fields never empty; job is NOJOB when no job applies):
#   PR file                    a trigger word pull_request / pull_request_target in the on: block
#   LB file job key labels     a runs-on / runs_on value, labels lowercased and space-separated
#   BAD file job message       a form the allowlist refuses, or a key the scan cannot read
#   RU file job               the job calls sovereign-ci.yml (default runs_on = clean-room)
for f in "$dir"/*.yml "$dir"/*.yaml; do
  awk -v file="$(basename "$f")" -v sov="$SOV" '
    BEGIN { OFS = "\t"; on = 0; injobs = 0; jind = -1; job = "NOJOB"; rb = 0; pr = 0 }

    function strip(s) { sub(/^[ \t]+/, "", s); sub(/[ \t]+$/, "", s); return s }
    # unq: drop one pair of matching surrounding quotes
    function unq(s,   q) {
      if (length(s) < 2) return s
      q = substr(s, 1, 1)
      if ((q == "\"" || q == "\047") && substr(s, length(s), 1) == q) return substr(s, 2, length(s) - 2)
      return s
    }
    # is_expr: one ${{ ... }} expression with no commas, quotes, brackets or braces inside
    function is_expr(t,   inner) {
      if (length(t) < 6 || substr(t, 1, 3) != "${{" || substr(t, length(t) - 1) != "}}") return 0
      inner = substr(t, 4, length(t) - 5)
      return inner ~ /^[ A-Za-z0-9_.()-]*$/
    }
    function is_label(t) { return t ~ /^[A-Za-z0-9_.-]+$/ || is_expr(t) }
    # items: comma-separated labels, quotes allowed; sets badv on any other item
    function items(s,   n, parts, i, t, out) {
      out = ""; n = split(s, parts, ",")
      for (i = 1; i <= n; i++) {
        t = unq(strip(parts[i]))
        if (t == "") continue
        if (!is_label(t)) { badv = 1; return "" }
        out = out " " t
      }
      return strip(out)
    }
    # parse_value: v is a non-empty, stripped runs-on value. Sets lab (lowercased) or why.
    function parse_value(v,   q, inner, s) {
      lab = ""; why = ""; badv = 0
      if (index(v, "\\") > 0) { why = "backslash escape"; return 0 }
      if (v ~ /^\[.*\]$/) {
        inner = substr(v, 2, length(v) - 2)
        if (inner ~ /[][]/) { why = "nested flow sequence"; return 0 }
        s = items(inner)
      } else {
        q = substr(v, 1, 1)
        if ((q == "\"" || q == "\047") && length(v) >= 2 && substr(v, length(v), 1) == q) {
          inner = substr(v, 2, length(v) - 2)
          if (index(inner, q) > 0) { why = "quote inside a quoted scalar"; return 0 }
          if (substr(inner, 1, 1) == "[" && substr(inner, length(inner), 1) == "]")
            inner = substr(inner, 2, length(inner) - 2)
          s = items(inner)
        } else if (is_label(v)) {
          s = v
        } else {
          why = "form not in the allowlist"; return 0
        }
      }
      if (badv) { why = "item is not a label or expression"; return 0 }
      lab = tolower(s); return 1
    }
    # keyof: the key of a `key:` line with quotes removed, or "" when the line is not a key
    function keyof(s,   k) {
      if (!match(s, /^["\047]?[A-Za-z0-9_.-]+["\047]?[ \t]*:/)) return ""
      k = substr(s, 1, RLENGTH); sub(/[ \t]*:$/, "", k); gsub(/["\047]/, "", k)
      return k
    }
    function bad(msg) { print "BAD", file, job, msg }
    function finish_block() {
      if (rn == 0) bad("runs-on collects no labels (empty value, no list items), line " rline)
      else print "LB", file, job, rname, strip(rl)
      rb = 0
    }

    {
      line = $0
      sub(/^[ \t]*#.*$/, "", line)     # full-line comment
      sub(/[ \t]+#.*$/, "", line)      # trailing comment
      if (line ~ /^[ \t]*$/) next
      if (line ~ /^ *\t/) { bad("tab in indentation, line " NR); next }
      ind = match(line, /[^ ]/) - 1

      if (rb) {
        if (ind >= rind && line ~ /^ *-( |$)/) {          # a block item
          it = line; sub(/^ *-/, "", it); it = unq(strip(it))
          if (!is_label(it)) { bad("runs-on block item is not a label or expression, line " NR); rb = 0; next }
          rl = rl " " tolower(it); rn++
          next
        }
        if (ind > rind) { bad("runs-on block has a line that is not a - item, line " NR); rb = 0; next }
        finish_block()                                     # the block ends on this line
      }

      # top-level keys set the section; a column-0 "- " item or a closing bracket keeps it
      if (ind == 0 && line !~ /^-/) {
        k = keyof(line)
        if (k != "") { on = (k == "on"); injobs = (k == "jobs"); jind = -1 }
      }
      if (on && tolower(line) ~ /pull_request/) pr = 1
      if (on && index(line, "\\") > 0) print "BAD", file, "on:", "backslash in the on: block, line " NR

      if (!injobs || ind == 0) next
      if (jind < 0) jind = ind
      if (ind < jind) { bad("line " NR " is indented less than the job keys"); next }
      if (ind == jind) {                                   # a job key
        if (line ~ /^ *[A-Za-z0-9_-]+: *$/) { job = line; sub(/^ */, "", job); sub(/: *$/, "", job) }
        else { job = "NOJOB"; bad("job key is not an unquoted key ^[A-Za-z0-9_-]+:$, line " NR) }
        next
      }

      kl = line; sub(/^ *(- +)?/, "", kl)
      if (kl ~ /^["\047]/ && match(kl, /^["\047][^"\047]*["\047] *:/)) { bad("quoted key, line " NR); next }
      if (index(line, sov) > 0 && line ~ /uses:/) print "RU", file, job
      if (match(kl, /^[A-Za-z_-][A-Za-z0-9_-]*:/)) {
        name = tolower(substr(kl, 1, RLENGTH - 1))
        if (name == "runs-on" || name == "runs_on") {
          v = strip(substr(kl, RLENGTH + 1))
          if (v == "") { rb = 1; rind = ind; rname = name; rl = ""; rn = 0; rline = NR }
          else if (parse_value(v)) print "LB", file, job, name, lab
          else bad("runs-on value refused (" why "), line " NR)
        }
      }
    }
    END {
      if (rb) finish_block()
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
    }' "$f" >> "$dup"
done

fails=0
fail() { echo "FAIL $1"; fails=$((fails + 1)); }

while read -r kind file key first second; do
  [ "$kind" = DUP ] || continue
  fail "repeated key $key in a with: block: $file lines $first and $second"
done < "$dup"

# Pass 1: which files are pull_request workflows (read before any label is judged).
while IFS=$'\t' read -r kind file _; do
  [ "$kind" = PR ] && echo "$file" >> "$prf"
done < "$tmp"
ispr() { grep -qxF -- "$1" "$prf"; }

# Pass 2: each runs-on / runs_on record, and each refused form.
while IFS=$'\t' read -r kind file job key labels; do
  case "$kind" in
    BAD) fail "$file $job: $key" ;;
    LB)
      if [ -z "$job" ] || [ "$job" = NOJOB ]; then fail "runs-on outside a job: $file"; continue; fi
      labels="${labels,,}"; padded=" $labels "
      if [[ "$padded" == *" clean-room "* ]]; then
        echo "CR $file $job" >> "$cr"
        if ispr "$file"; then fail "pull_request job on clean-room: $file $job"; fi
      fi
      if ispr "$file"; then
        if [[ "$labels" == *'${{'* ]]; then
          fail "pull_request job runs-on is an expression (cannot be checked): $file $job"
        fi
        if [ -z "$labels" ]; then fail "pull_request job runs-on collects no labels: $file $job"; fi
      fi
      if [ "$key" = runs_on ] && [[ "$padded" == *" tier2 "* ]]; then echo "RO $file $job" >> "$ro"; fi
      # A PR job whose runs-on names only generic self-hosted labels can be matched by clean-room
      # runners (GitHub matches the runner label subset), so it has no pool label that excludes it.
      if [ "$key" = runs-on ] && ispr "$file" && [ -n "$labels" ]; then
        read -ra arr <<< "$labels"
        generic=1
        for t in "${arr[@]}"; do
          case "$t" in self-hosted|x64|arm64|linux) ;; *) generic=0 ;; esac
        done
        if [ "$generic" = 1 ]; then
          fail "pull_request job runs on generic self-hosted labels only (clean-room matches): $file $job"
        fi
      fi
      ;;
    RU) echo "$file $job" >> "$ruf" ;;
  esac
done < "$tmp"

# Pass 3: every sovereign-ci call on a PR must pass runs_on tier2 (the RO records above).
while read -r file job; do
  [ -n "$file" ] || continue
  if ispr "$file" && ! grep -qxF "RO $file $job" "$ro"; then
    fail "pull_request sovereign-ci call without runs_on tier2: $file $job"
  fi
done < "$ruf"

# Release jobs that must keep clean-room (file:job).
for pair in release.yml:release binary-release.yml:build binary-release.yml:summary; do
  file="${pair%%:*}"; job="${pair#*:}"
  if ! grep -qxF "CR $file $job" "$cr"; then
    fail "release job lost clean-room: $file $job"
  fi
done

if [ "$fails" -ne 0 ]; then exit 1; fi
echo "runner-labels: PASS"
