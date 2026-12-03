#!/usr/bin/env bash
# Runner-label rule done test: pull-request jobs never run on clean-room, every PR call to the
# reusable sovereign-ci.yml passes runs_on off clean-room, and the named release
# jobs keep clean-room. Planted fixtures must go red both ways; the real tree green.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
checker="$here/runner-labels.sh"
root="$(cd "$here/../.." && pwd)"
work="$(mktemp -d)"
trap '[ -n "$work" ] && [ "$work" != / ] && rm -rf "${work:?}"' EXIT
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

check_msg() { # $1 name, $2 want exit, $3 dir, $4 text the output must contain
  local out rc
  out="$(bash "$checker" "$3" 2>&1)"; rc=$?
  if [ "$rc" = "$2" ] && printf '%s\n' "$out" | grep -qF -- "$4"; then
    echo "ok   $1: exit $rc, names \"$4\""
  else
    echo "FAIL $1: want exit $2 naming \"$4\", got $rc: $out"; fails=$((fails + 1))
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

# Review findings on this PR: each gets a
# planted fixture that must go red, then the checker is fixed until all pass.
fixture_good "$work/yaml-ext-pr-on-clean"
cat > "$work/yaml-ext-pr-on-clean/pr.yaml" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: echo ok
Y
mv "$work/yaml-ext-pr-on-clean/pr.yml" "$work/yaml-ext-pr-on-clean/pr.yml.bak"
check yaml-workflow-pr-on-clean-room-fails 1 "$work/yaml-ext-pr-on-clean"

for form in inline-scalar inline-flow list-form list-col0 target-scalar target-flow target-list; do
  fixture_good "$work/on-$form"
  case "$form" in
    inline-scalar) on_block='on: pull_request' ;;
    inline-flow) on_block='on: [push, pull_request]' ;;
    list-form) on_block=$'on:\n  - push\n  - pull_request' ;;
    list-col0) on_block=$'on:\n- push\n- pull_request' ;;
    target-scalar) on_block='on: pull_request_target' ;;
    target-flow) on_block='on: [push, pull_request_target]' ;;
    target-list) on_block=$'on:\n  - pull_request_target' ;;
  esac
  { printf '%s\n' "$on_block"
    cat <<'Y'
jobs:
  test:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: echo ok
Y
  } > "$work/on-$form/pr.yml"
  check on-$form-pr-on-clean-room-fails 1 "$work/on-$form"
done

fixture_good "$work/bare-self-hosted"
sed -i 's/runs-on: \[self-hosted, tier2\]/runs-on: self-hosted/' "$work/bare-self-hosted/pr.yml"
check pr-job-bare-self-hosted-fails 1 "$work/bare-self-hosted"

fixture_good "$work/x64-only"
sed -i 's/runs-on: \[self-hosted, tier2\]/runs-on: [self-hosted, X64]/' "$work/x64-only/pr.yml"
check pr-job-self-hosted-x64-only-fails 1 "$work/x64-only"

fixture_good "$work/block-clean"
sed -i 's/    runs-on: \[self-hosted, tier2\]/    runs-on:\n      - self-hosted\n      - clean-room/' "$work/block-clean/pr.yml"
check pr-job-block-runs-on-clean-room-fails 1 "$work/block-clean"

fixture_good "$work/comment-masks-caller"
sed -i '/runs_on:/d' "$work/comment-masks-caller/pr.yml"
printf '%s\n' "      # runs_on: '[\"self-hosted\",\"tier2\"]'" >> "$work/comment-masks-caller/pr.yml"
check commented-runs-on-does-not-satisfy-caller-fails 1 "$work/comment-masks-caller"

fixture_good "$work/comment-masks-release"
sed -i '0,/runs-on: \[self-hosted, clean-room, X64\]/s//runs-on: [self-hosted, tier2]\n    # runs-on: [self-hosted, clean-room, X64]/' "$work/comment-masks-release/release.yml"
check commented-clean-room-does-not-keep-release-fails 1 "$work/comment-masks-release"

fixture_good "$work/comment-on-pr-passes"
sed -i 's/    runs-on: \[self-hosted, tier2\]/    runs-on: [self-hosted, tier2]\n    # runs-on: [self-hosted, clean-room, X64]/' "$work/comment-on-pr-passes/pr.yml"
check commented-clean-room-on-pr-passes 0 "$work/comment-on-pr-passes"

# A repeated key in one with: mapping does not load, so the workflow runs nothing. The message
# names the file and both line numbers. pr.yml: caller's runs_on is line 12, the repeat is line 13.
fixture_good "$work/with-key-repeated"
printf '%s\n' "      runs_on: '[\"self-hosted\",\"tier2\"]'" >> "$work/with-key-repeated/pr.yml"
check_msg with-key-repeated-refused 1 "$work/with-key-repeated" "pr.yml lines 12 and 13"

# Review FAIL on this PR: quoted "on": / 'on': keys still set the pull_request trigger.
qn=0
for qkey in '"on":' "'on':"; do
  qn=$((qn + 1))
  d="$work/quoted-on-$qn"
  fixture_good "$d"
  { printf '%s\n' "$qkey" "  pull_request:"
    cat <<'Y'
jobs:
  test:
    runs-on: [self-hosted, clean-room, X64]
    steps:
      - run: echo ok
Y
  } > "$d/pr.yml"
  check quoted-on-key-pr-on-clean-room-fails 1 "$d"
done

# Review FAIL on this PR: a job indented other than 2 spaces must still be named and checked.
d="$work/indent4-clean"
fixture_good "$d"
cat > "$d/pr.yml" <<'Y'
on:
  pull_request:
jobs:
    build:
        runs-on: [self-hosted, clean-room, X64]
        steps:
            - run: echo ok
Y
check_msg indent4-job-on-clean-room-fails 1 "$d" "pull_request job on clean-room: pr.yml build"

d="$work/indent4-tier2"
fixture_good "$d"
cat > "$d/pr.yml" <<'Y'
on:
  pull_request:
jobs:
    build:
        runs-on: [self-hosted, tier2]
        steps:
            - run: echo ok
Y
check indent4-job-on-tier2-passes 0 "$d"

# Review FAIL on this PR: a runs-on expression on a PR job cannot be checked, so it fails.
d="$work/expr-runs-on"
fixture_good "$d"
cat > "$d/pr.yml" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: ${{ inputs.runner }}
    steps:
      - run: echo ok
Y
check pr-job-expression-runs-on-fails 1 "$d"

# Review FAIL (lane 842-9d8af2e4): a block-list runs-on at the key's own indent is valid YAML
# and its labels must be collected, so a clean-room item fails the PR job.
fixture_good "$work/block-same-indent-clean"
sed -i 's/    runs-on: \[self-hosted, tier2\]/    runs-on:\n    - self-hosted\n    - clean-room/' "$work/block-same-indent-clean/pr.yml"
check_msg block-same-indent-runs-on-clean-room-fails 1 "$work/block-same-indent-clean" "pull_request job on clean-room: pr.yml test"

fixture_good "$work/block-same-indent-tier2"
sed -i 's/    runs-on: \[self-hosted, tier2\]/    runs-on:\n    - self-hosted\n    - tier2/' "$work/block-same-indent-tier2/pr.yml"
check block-same-indent-runs-on-tier2-passes 0 "$work/block-same-indent-tier2"

# A runs-on block that collects no labels on a PR job is unknown, so it fails closed.
fixture_good "$work/block-no-labels"
sed -i 's/    runs-on: \[self-hosted, tier2\]/    runs-on:/' "$work/block-no-labels/pr.yml"
check_msg block-runs-on-without-labels-fails 1 "$work/block-no-labels" "runs-on collects no labels"

# Review FAIL (lane 842-9d8af2e4): pull_request_target runs on PRs, so it is a PR trigger.
fixture_good "$work/pr-target-on-clean"
sed -i 's/^  pull_request:$/  pull_request_target:/; s/runs-on: \[self-hosted, tier2\]/runs-on: [self-hosted, clean-room, X64]/' "$work/pr-target-on-clean/pr.yml"
check pull-request-target-on-clean-room-fails 1 "$work/pr-target-on-clean"

# Lane 842-b21176c1 FAIL (new bypass classes). The class rule: labels are case-insensitive, runs-on
# is accepted only in the allowlisted forms, job keys are unquoted, and any PR trigger word in the
# on: block is a PR. Each planted PR workflow below must FAIL (or PASS where marked) on the checker.
planted_pr() { fixture_good "$1"; cat > "$1/pr.yml"; } # $1 dir; the PR workflow on stdin

d="$work/caps-clean-room-runs-on"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: [self-hosted, Clean-Room, X64]
    steps:
      - run: echo ok
Y
check caps-clean-room-runs-on-pr-fails 1 "$d"

d="$work/caps-tier2-caller"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  ci:
    uses: paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392
    with:
      runs_on: '["self-hosted","TIER2"]'
Y
check caps-tier2-caller-passes 0 "$d"

d="$work/caps-clean-room-caller-json"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  ci:
    uses: paiml/.github/.github/workflows/sovereign-ci.yml@581d492c7f92481c02963129eea8946df5c0f392
    with:
      runs_on: '["self-hosted","tier2","CLEAN-ROOM"]'
Y
check caps-clean-room-in-sovereign-json-fails 1 "$d"

d="$work/generic-caps"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: [Self-Hosted, X64]
    steps:
      - run: echo ok
Y
check caps-generic-labels-only-fails 1 "$d"

d="$work/block-scalar"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: >-
      self-hosted clean-room
    steps:
      - run: echo ok
Y
check runs-on-block-scalar-refused-fails 1 "$d"

d="$work/multiline-flow"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: [self-hosted, tier2,
      clean-room]
    steps:
      - run: echo ok
Y
check runs-on-multiline-flow-refused-fails 1 "$d"

d="$work/flow-map-group"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: {group: clean-room}
    steps:
      - run: echo ok
Y
check runs-on-flow-map-group-refused-fails 1 "$d"

d="$work/flow-map-labels"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: {labels: clean-room}
    steps:
      - run: echo ok
Y
check runs-on-flow-map-labels-refused-fails 1 "$d"

d="$work/alias-runs-on"; planted_pr "$d" <<'Y'
defaults: &pool [self-hosted, clean-room]
on:
  pull_request:
jobs:
  test:
    runs-on: *pool
    steps:
      - run: echo ok
Y
check runs-on-alias-refused-fails 1 "$d"

d="$work/tag-runs-on"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: !!seq [self-hosted, tier2]
    steps:
      - run: echo ok
Y
check runs-on-tag-refused-fails 1 "$d"

d="$work/anchor-runs-on"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    runs-on: &pool [self-hosted, tier2]
    steps:
      - run: echo ok
Y
check runs-on-anchor-refused-fails 1 "$d"

d="$work/quoted-runs-on-key"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
  test:
    "runs-on": [self-hosted, clean-room, X64]
    steps:
      - run: echo ok
Y
check quoted-runs-on-key-fails 1 "$d"

qj=0
for qk in '"test":' "'test':"; do
  qj=$((qj + 1)); d="$work/quoted-job-$qj"; planted_pr "$d" <<Y
on:
  pull_request:
jobs:
  $qk
    runs-on: [clean-room, tier2]
    steps:
      - run: echo ok
Y
  check quoted-job-key-fails 1 "$d"
done

d="$work/empty-job-field"; planted_pr "$d" <<'Y'
on:
  pull_request:
jobs:
    runs-on: [clean-room, tier2]
    steps:
      - run: echo ok
Y
check job-key-missing-fields-fail 1 "$d"

d="$work/quoted-jobs-key"; planted_pr "$d" <<'Y'
on:
  pull_request:
"jobs":
  test:
    runs-on: [self-hosted, clean-room]
    steps:
      - run: echo ok
Y
check quoted-jobs-key-fails 1 "$d"

d="$work/quoted-pr-key"; planted_pr "$d" <<'Y'
on:
  "pull_request":
jobs:
  test:
    runs-on: [self-hosted, clean-room]
    steps:
      - run: echo ok
Y
check quoted-pull-request-key-fails 1 "$d"

d="$work/quoted-pr-item"; planted_pr "$d" <<'Y'
on:
  - push
  - "pull_request"
jobs:
  test:
    runs-on: [self-hosted, clean-room]
    steps:
      - run: echo ok
Y
check quoted-pull-request-list-item-fails 1 "$d"

d="$work/multiline-on"; planted_pr "$d" <<'Y'
on: [
  push,
  pull_request,
]
jobs:
  test:
    runs-on: [self-hosted, clean-room]
    steps:
      - run: echo ok
Y
check multiline-flow-on-pull-request-fails 1 "$d"

check real-tree-passes 0 "$root/.github/workflows"

if [ "$fails" -ne 0 ]; then echo "runner-labels-test: $fails FAILED"; exit 1; fi
echo "runner-labels-test: all states PASS"
