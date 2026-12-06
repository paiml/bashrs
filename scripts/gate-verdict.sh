#!/usr/bin/env bash
# GATE-TRUTH-001 A: the gate job's single verdict. Prints exactly one line:
#   PASS                 ci and required guards succeeded, or a draft PR skipped them
#   DEFECT <path:line>   a required lane failed and its log names a file:line inside the PR diff
#   INFRA                anything else (gate-truth fixtures red, lane skipped, cancelled, no location)
# Exit 0 only for PASS. Usage:
#   gate-verdict.sh --ci <result> --gt <result> [--dp1-dp5 <result>] --draft <true|false> --log <file> --diff <file>
set -u
here="$(cd "$(dirname "$0")" && pwd)"
ci="" gt="" dp1_dp5="success" draft="false" log="" diff=""
while [ $# -gt 0 ]; do
  case "$1" in
    --ci) ci="$2"; shift 2 ;;
    --gt) gt="$2"; shift 2 ;;
    --dp1-dp5) dp1_dp5="$2"; shift 2 ;;
    --draft) draft="$2"; shift 2 ;;
    --log) log="$2"; shift 2 ;;
    --diff) diff="$2"; shift 2 ;;
    *) echo "INFRA"; echo "gate-verdict: unknown argument $1" >&2; exit 1 ;;
  esac
done

if [ "$gt" != "success" ]; then
  echo "INFRA"; echo "gate-verdict: gate-truth fixtures not green" >&2; exit 1
fi
if [ "$ci" = "skipped" ] && [ "$draft" = "true" ] && { [ "$dp1_dp5" = "skipped" ] || [ "$dp1_dp5" = "success" ]; }; then
  echo "PASS"; exit 0
fi

lane="$ci"
if [ "$dp1_dp5" = "failure" ]; then
  lane="failure"
elif [ "$lane" = "success" ] && [ "$dp1_dp5" != "success" ]; then
  lane="$dp1_dp5"
fi

verdict="$(bash "$here/gate-truth.sh" --lane "$lane" --log "$log" --diff "$diff")"
echo "$verdict"
case "$verdict" in
  PASS) exit 0 ;;
  *) exit 1 ;;
esac
