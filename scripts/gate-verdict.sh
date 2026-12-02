#!/usr/bin/env bash
# GATE-TRUTH-001 A: the gate job's single verdict. Prints exactly one line:
#   PASS                 ci succeeded, or a draft PR skipped ci
#   DEFECT <path:line>   ci failed and its log names a file:line inside the PR diff
#   INFRA                anything else (gate-truth fixtures red, lane skipped, cancelled, no location)
# Exit 0 only for PASS. Usage:
#   gate-verdict.sh --ci <result> --gt <result> --draft <true|false> --log <file> --diff <file>
set -u
here="$(cd "$(dirname "$0")" && pwd)"
ci="" gt="" draft="false" log="" diff=""
while [ $# -gt 0 ]; do
  case "$1" in
    --ci) ci="$2"; shift 2 ;;
    --gt) gt="$2"; shift 2 ;;
    --draft) draft="$2"; shift 2 ;;
    --log) log="$2"; shift 2 ;;
    --diff) diff="$2"; shift 2 ;;
    *) echo "INFRA"; echo "gate-verdict: unknown argument $1" >&2; exit 1 ;;
  esac
done

if [ "$gt" != "success" ]; then
  echo "INFRA"; echo "gate-verdict: gate-truth fixtures not green" >&2; exit 1
fi
if [ "$ci" = "skipped" ] && [ "$draft" = "true" ]; then
  echo "PASS"; exit 0
fi

verdict="$(bash "$here/gate-truth.sh" --lane "$ci" --log "$log" --diff "$diff")"
echo "$verdict"
case "$verdict" in
  PASS) exit 0 ;;
  *) exit 1 ;;
esac
