#!/usr/bin/env bash
# GATE-TRUTH-001 A: the gate job's verdict step. Runs the aggregator, keeps its one line for
# the INFRA re-run artifact and the step summary, then exits with the verdict's code. A red
# verdict exits 1 by design; errexit and pipefail (the GitHub default) must not end the step
# before the verdict is kept, so the exit code is captured, not propagated early.
# Usage: gate-verdict-step.sh --ci <r> --gt <r> [--dp1-dp5 <r>] --draft <b> --log <f> --diff <f> --out <dir> --summary <file>
set -eo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
ci="" gt="" dp1_dp5="success" draft="false" log="" diff="" out="" summary=""
while [ $# -gt 0 ]; do
  case "$1" in
    --ci) ci="$2"; shift 2 ;;
    --gt) gt="$2"; shift 2 ;;
    --dp1-dp5) dp1_dp5="$2"; shift 2 ;;
    --draft) draft="$2"; shift 2 ;;
    --log) log="$2"; shift 2 ;;
    --diff) diff="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    --summary) summary="$2"; shift 2 ;;
    *) echo "gate-verdict-step: unknown argument $1" >&2; exit 1 ;;
  esac
done
if [ -z "$out" ] || [ -z "$summary" ]; then
  echo "gate-verdict-step: --out and --summary are required" >&2; exit 1
fi

rc=0
verdict="$(bash "$here/gate-verdict.sh" --ci "$ci" --gt "$gt" --dp1-dp5 "$dp1_dp5" --draft "$draft" --log "$log" --diff "$diff")" || rc=$?
printf '%s\n' "$verdict" > "$out/gate-verdict.txt"
printf '%s\n' "$verdict" >> "$summary"
printf '%s\n' "$verdict"
exit "$rc"
