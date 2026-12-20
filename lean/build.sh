#!/usr/bin/env bash
# build.sh -- the Lean build of ProvableContracts as the discharge gate sees it (CE-9, bashrs#1240).
#
# `pv discharge run lean` runs this with the lean dir as cwd and reads its exit code:
#   0  `lake build` succeeded and printed no warning for our own tree
#   1  the build failed, or a `warning:` names ProvableContracts.lean or a file under ProvableContracts/
#   2  decline (not a verdict): `lake` is not on PATH
# No Mathlib, no network, no Python: the tree is core Lean only. `.lake/` is build output (git-ignored).
set -uo pipefail
cd "$(dirname "$0")" || exit 1
command -v lake >/dev/null 2>&1 || { echo "decline: lake not on PATH -- not a verdict"; exit 2; }
log="$(mktemp "${TMPDIR:-/tmp}/lean-build.XXXXXX")"
trap 'rm -f "$log"' EXIT
lake build >"$log" 2>&1
rc=$?
cat "$log"
warn="$(grep -cE '^warning: (\./)*(ProvableContracts/|ProvableContracts\.lean)' "$log")"
if [ "$rc" -ne 0 ]; then
  echo "RED   lake build exited $rc"
  exit 1
fi
if [ "$warn" -ne 0 ]; then
  echo "RED   $warn warning(s) in ProvableContracts/"
  exit 1
fi
echo "ok    lake build rc=0, 0 warning(s) in ProvableContracts/"
