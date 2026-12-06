#!/usr/bin/env bash
# GATE-TRUTH-001 A gate-level test: the gate job calls scripts/gate-verdict.sh with the
# failing lane's log and the PR file list. Each planted case must print exactly one
# verdict line and the exit code must follow it.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
verdict="$here/gate-verdict.sh"
work="$(mktemp -d)"
cleanup() {
  if [ -n "${work:-}" ] && [ "$work" != "/" ] && [ -d "$work" ]; then
    rm -rf "${work:?}"
  fi
}
trap cleanup EXIT
fails=0

printf 'scripts/lib.rs\nsrc/main.rs\n' > "$work/diff.txt"
printf 'error[E0308]: mismatched types\n --> scripts/lib.rs:12:5\n  |\n' > "$work/log-defect.txt"
printf 'thread main panicked at other/x.rs:3:1:\nboom\n' > "$work/log-outside.txt"
: > "$work/log-empty.txt"

check() { # $1 name, $2 want line, $3 want exit, $4 ci, $5 gt, $6 draft, $7 log
  local out rc n
  out="$(bash "$verdict" --ci "$4" --gt "$5" --draft "$6" --log "$7" --diff "$work/diff.txt" 2>/dev/null)"; rc=$?
  n="$(printf '%s\n' "$out" | grep -c .)"
  if [ "$out" = "$2" ] && [ "$rc" = "$3" ] && [ "$n" = 1 ]; then
    echo "ok   $1: $out (exit $rc)"
  else
    echo "FAIL $1: want [$2] exit $3, got [$out] exit $rc, $n lines"; fails=$((fails + 1))
  fi
}

check ci-green-passes "PASS" 0 success success false "$work/log-empty.txt"
check red-ci-names-diff-defect "DEFECT scripts/lib.rs:12" 1 failure success false "$work/log-defect.txt"
check red-ci-outside-diff-infra "INFRA" 1 failure success false "$work/log-outside.txt"
check red-ci-no-log-infra "INFRA" 1 failure success false "$work/log-empty.txt"
check draft-skip-passes "PASS" 0 skipped success true "$work/log-empty.txt"
check gate-truth-red-infra "INFRA" 1 success failure false "$work/log-empty.txt"
check cancelled-ci-infra "INFRA" 1 cancelled success false "$work/log-empty.txt"

check_dp() { # $1 name, $2 want line, $3 want exit, $4 ci, $5 gt, $6 dp1_dp5, $7 draft, $8 log
  local out rc n
  out="$(bash "$verdict" --ci "$4" --gt "$5" --dp1-dp5 "$6" --draft "$7" --log "$8" --diff "$work/diff.txt" 2>/dev/null)"; rc=$?
  n="$(printf '%s\n' "$out" | grep -c .)"
  if [ "$out" = "$2" ] && [ "$rc" = "$3" ] && [ "$n" = 1 ]; then
    echo "ok   $1: $out (exit $rc)"
  else
    echo "FAIL $1: want [$2] exit $3, got [$out] exit $rc, $n lines"; fails=$((fails + 1))
  fi
}

check_dp dp1-dp5-green-passes "PASS" 0 success success success false "$work/log-empty.txt"
check_dp dp1-dp5-red-names-diff-defect "DEFECT scripts/lib.rs:12" 1 success success failure false "$work/log-defect.txt"
check_dp dp1-dp5-red-no-log-infra "INFRA" 1 success success failure false "$work/log-empty.txt"
check_dp dp1-dp5-skipped-non-draft-infra "INFRA" 1 success success skipped false "$work/log-empty.txt"
check_dp dp1-dp5-cancelled-infra "INFRA" 1 success success cancelled false "$work/log-empty.txt"
check_dp dp1-dp5-empty-infra "INFRA" 1 success success "" false "$work/log-empty.txt"
check_dp draft-skip-dp1-dp5-skip-passes "PASS" 0 skipped success skipped true "$work/log-empty.txt"
check_dp draft-skip-dp1-dp5-red-infra "INFRA" 1 skipped success failure true "$work/log-empty.txt"

# The gate job's verdict step (ci.yml) runs scripts/gate-verdict-step.sh under errexit
# (bash -e {0} on Linux runners); the wrapper sets -eo pipefail itself. A red verdict exits 1 and must not stop the step before the
# verdict is kept for the INFRA re-run artifact and the step summary.
step="$here/gate-verdict-step.sh"
run="$work/runner"; mkdir -p "$run"
summary="$work/summary.md"
step_check() { # $1 name, $2 want line, $3 want exit, $4 ci, $5 gt, $6 draft, $7 log
  local out rc kept
  : > "$summary"
  out="$(bash -eo pipefail "$step" --ci "$4" --gt "$5" --draft "$6" --log "$7" --diff "$work/diff.txt" --out "$run" --summary "$summary" 2>/dev/null)"; rc=$?
  kept="$(cat "$run/gate-verdict.txt" 2>/dev/null)"
  if [ "$out" = "$2" ] && [ "$rc" = "$3" ] && [ "$kept" = "$2" ] && grep -qxF "$2" "$summary"; then
    echo "ok   step-$1: $out kept, exit $rc"
  else
    echo "FAIL step-$1: want [$2] exit $3, got [$out] exit $rc, kept [$kept]"; fails=$((fails + 1))
  fi
  rm -f "$run/gate-verdict.txt"
}

step_check_dp() { # $1 name, $2 want line, $3 want exit, $4 ci, $5 gt, $6 dp1_dp5, $7 draft, $8 log
  local out rc kept
  : > "$summary"
  out="$(bash -eo pipefail "$step" --ci "$4" --gt "$5" --dp1-dp5 "$6" --draft "$7" --log "$8" --diff "$work/diff.txt" --out "$run" --summary "$summary" 2>/dev/null)"; rc=$?
  kept="$(cat "$run/gate-verdict.txt" 2>/dev/null)"
  if [ "$out" = "$2" ] && [ "$rc" = "$3" ] && [ "$kept" = "$2" ] && grep -qxF "$2" "$summary"; then
    echo "ok   step-$1: $out kept, exit $rc"
  else
    echo "FAIL step-$1: want [$2] exit $3, got [$out] exit $rc, kept [$kept]"; fails=$((fails + 1))
  fi
  rm -f "$run/gate-verdict.txt"
}

step_check defect-kept "DEFECT scripts/lib.rs:12" 1 failure success false "$work/log-defect.txt"
step_check infra-kept "INFRA" 1 failure success false "$work/log-outside.txt"
step_check pass-kept "PASS" 0 success success false "$work/log-empty.txt"
step_check_dp dp1-dp5-red-kept "DEFECT scripts/lib.rs:12" 1 success success failure false "$work/log-defect.txt"
step_check_dp dp1-dp5-skipped-kept "INFRA" 1 success success skipped false "$work/log-empty.txt"

if [ "$fails" -ne 0 ]; then echo "gate-verdict-test: $fails FAILED"; exit 1; fi
echo "gate-verdict-test: all states PASS"
