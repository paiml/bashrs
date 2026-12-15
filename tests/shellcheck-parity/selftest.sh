#!/usr/bin/env bash
# Planted falsifier: a wrong recorded expectation must make the replay fail; the true one must pass.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "${T:?}"' EXIT
R="$HERE/replay.sh"
SC_EXPECTED="$HERE/expected.tsv" bash "$R" >/dev/null 2>&1 || { echo "FAIL selftest: replay does not pass on the recorded expectations"; exit 1; }
echo "ok   replay passes on the recorded expectations"
# plant: bump one recorded count (SC2086 in unquoted-var.sh) from its true value to a wrong one
awk -F'\t' 'BEGIN{OFS="\t"} $1=="unquoted-var.sh" && $2=="SC2086" {$3=$3+1} {print}' "$HERE/expected.tsv" >"$T/planted.tsv"
out="$(SC_EXPECTED="$T/planted.tsv" bash "$R" 2>&1)"; rc=$?
if [ "$rc" -ne 0 ] && grep -q 'FAIL replay' <<<"$out"; then echo "ok   planted wrong expectation FAILS the replay"; else echo "FAIL selftest: planted expectation was not caught"; exit 1; fi
# plant: a rule recorded as absent that the live run finds
awk -F'\t' '$2!="SC2034"' "$HERE/expected.tsv" >"$T/dropped.tsv"
out="$(SC_EXPECTED="$T/dropped.tsv" bash "$R" 2>&1)"; rc=$?
if [ "$rc" -ne 0 ]; then echo "ok   a dropped expectation FAILS the replay"; else echo "FAIL selftest: dropped expectation was not caught"; exit 1; fi
# RA-4 step 1: a drifted shellcheck is named as the tool's change, not a bashrs regression
mkdir -p "$T/stub"; printf '#!/bin/sh\necho "ShellCheck - stub"\necho "version: 0.9.0"\n' >"$T/stub/shellcheck"; chmod +x "$T/stub/shellcheck"
out="$(PATH="$T/stub:$PATH" bash "$R" 2>&1)"; rc=$?
if [ "$rc" -eq 2 ] && grep -qF 'shellcheck changed: 0.9.0 vs pinned 0.8.0' <<<"$out"; then echo "ok   version drift prints 'shellcheck changed' and exits 2"; else echo "FAIL selftest: drift line not printed or exit not 2"; exit 1; fi
# RA-3: the replay prints the known-diffs count before its verdict line (the real file lists the three bashrs diffs)
out="$(bash "$R" 2>&1)"
if grep -qx 'known-diffs: 3' <<<"$out" && grep -qx 'PASS replay' <<<"$out"; then echo "ok   known-diffs count prints 3 before PASS"; else echo "FAIL selftest: known-diffs count of 3 not printed"; exit 1; fi
: >"$T/known0.tsv"
out="$(SC_KNOWN="$T/known0.tsv" bash "$R" 2>&1)"
if grep -qx 'known-diffs: 0' <<<"$out"; then echo "ok   empty known-diffs file prints 0"; else echo "FAIL selftest: empty known-diffs file did not print 0"; exit 1; fi
# #1104: bashrs. A stub that prints nothing for unquoted-var.sh must fail the bashrs comparison
REAL_BASHRS="${BASHRS:-bashrs}"
mkdir -p "$T/bstub"; printf '#!/bin/sh\ncase "$*" in *unquoted-var.sh*) exit 0;; esac\nexec "%s" "$@"\n' "$REAL_BASHRS" >"$T/bstub/bashrs"; chmod +x "$T/bstub/bashrs"
out="$(BASHRS="$T/bstub/bashrs" bash "$R" 2>&1)"; rc=$?
if [ "$rc" -ne 0 ] && grep -qxF 'bashrs SC2086 matched 1/2' <<<"$out" && grep -qx 'FAIL replay' <<<"$out"; then echo "ok   bashrs stub that prints nothing for unquoted-var.sh FAILS the bashrs comparison"; else echo "FAIL selftest: bashrs planted drop was not caught"; exit 1; fi
# #1104: a known-diffs row that no longer differs is stale and fails the replay
cp "$HERE/known-diffs.tsv" "$T/stale.tsv"; printf 'backticks.sh\tSC2006\t#635\tplanted stale row\n' >>"$T/stale.tsv"
sed 's/^known-diffs: [0-9]*$/known-diffs: 4/' "$HERE/README.md" >"$T/readme-stale.md"
out="$(SC_KNOWN="$T/stale.tsv" SC_README="$T/readme-stale.md" bash "$R" 2>&1)"; rc=$?
if [ "$rc" -ne 0 ] && grep -qxF 'bashrs stale known-diff (no longer differs): backticks.sh SC2006' <<<"$out"; then echo "ok   a stale known-diffs row FAILS the replay"; else echo "FAIL selftest: stale known-diffs row not caught"; exit 1; fi
# RA-3 step 2: a known-diffs issue column that is not #N is a bad row and fails the replay
printf 'file\tSCcode\tissue\nunquoted-var.sh\tSC2086\tnone\n' >"$T/knownbad.tsv"
out="$(SC_KNOWN="$T/knownbad.tsv" bash "$R" 2>&1)"; rc=$?
if [ "$rc" -ne 0 ] && grep -qxF 'known-diffs: bad issue column: unquoted-var.sh SC2086 none' <<<"$out" && grep -qx 'FAIL replay' <<<"$out"; then echo "ok   a known-diffs row with a non-#N issue fails the replay"; else echo "FAIL selftest: bad issue column not caught"; exit 1; fi
# RA-3 step 3: the README known-diffs line must equal the run count; a planted wrong count must fail the replay
sed 's/^known-diffs: [0-9]*$/known-diffs: 1/' "$HERE/README.md" >"$T/readme-planted.md"
out="$(SC_README="$T/readme-planted.md" bash "$R" 2>&1)"; rc=$?
if [ "$rc" -ne 0 ] && grep -q 'README known-diffs' <<<"$out"; then echo "ok   a README count that differs from the run FAILS the replay"; else echo "FAIL selftest: planted README count was not caught"; exit 1; fi
echo "PASS selftest"
