#!/usr/bin/env bash
# ORDER 146 done test: PR-event jobs never run on clean-room, every PR call to the
# reusable sovereign-ci.yml passes runs_on off clean-room, and the named release
# jobs keep clean-room. Planted fixtures must go red both ways; the real tree green.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
checker="$here/runner-labels.sh"
root="$(cd "$here/../.." && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
fails=0

fixture_good() { # $1 = dir
  mkdir -p "$1"
  cat > "$1/pr.yml" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: [self-hosted, tier2]
    steps:
      - run: echo ok
  ci:
    uses: paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392
    with:
      repo: fixture
      runs_on: '["self-hosted","tier2"]'
Y
  cat > "$1/release.yml" <<'Y'
on:
  push:
    tags: ['v*']
jobs:
  release:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: publish-tag "$TAG"
Y
  cat > "$1/binary-release.yml" <<'Y'
on:
  workflow_call:
jobs:
  build:
    runs-on: [self-hosted, clean-room, "${{ matrix.arch }}"]
    steps:
      - run: upload-assets "$TAG"
  summary:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: echo done
Y
}

check() { # $1 name, $2 want exit (0 pass, 1 fail), $3 dir
  local out rc
  out="$(bash "$checker" "$3" 2>&1)"; rc=$?
  if { [ "$2" = 0 ] && [ "$rc" = 0 ]; } || { [ "$2" = 1 ] && [ "$rc" = 1 ]; }; then
    echo "ok   $1: exit $rc"
  else
    echo "FAIL $1: want exit $2, got $rc: $out"; fails=$((fails + 1))
  fi
}

fixture_good "$work/good"
check good-passes 0 "$work/good"

fixture_good "$work/pr-on-clean"
sed -i 's/runs-on: \[self-hosted, tier2\]/runs-on: [self-hosted, clean-room, X64]/' "$work/pr-on-clean/pr.yml"
check pr-job-on-clean-room-fails 1 "$work/pr-on-clean"

fixture_good "$work/caller-no-runs-on"
sed -i '/runs_on:/d' "$work/caller-no-runs-on/pr.yml"
check pr-sovereign-ci-without-runs-on-fails 1 "$work/caller-no-runs-on"

fixture_good "$work/caller-on-clean"
sed -i "s/runs_on: '\[\"self-hosted\",\"tier2\"\]'/runs_on: '[\"self-hosted\",\"clean-room\"]'/" "$work/caller-on-clean/pr.yml"
check pr-sovereign-ci-on-clean-room-fails 1 "$work/caller-on-clean"

fixture_good "$work/release-lost"
sed -i '0,/runs-on: \[self-hosted, clean-room, X64\]/s//runs-on: [self-hosted, tier2]/' "$work/release-lost/release.yml"
check release-job-lost-clean-room-fails 1 "$work/release-lost"

check real-tree-passes 0 "$root/.github/workflows"

if [ "$fails" -ne 0 ]; then echo "runner-labels-test: $fails FAILED"; exit 1; fi
echo "runner-labels-test: all states PASS"
