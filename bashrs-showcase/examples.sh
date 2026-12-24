#!/bin/sh
# Writes src/examples.json from the purify corpus: examples.sh <corpus folder>
# The titles and the order are in examples.tsv.
set -eu
here=$(dirname "$0")
scripts=$(mktemp)
trap 'rm -f "$scripts"' EXIT
yq -o=json '.scripts' "$1/purify_corpus.yaml" > "$scripts"
jq -R -s --slurpfile entries "$scripts" --slurpfile results "$1/purify_corpus_results.json" '
  split("\n") | map(select(length > 0) | split("\t")) | map(. as [$id, $title] |
    { id: $id, title: $title,
      script: ($entries[0][] | select(.id == $id) | .script),
      recorded: ($results[0].written.scripts[] | select(.id == $id) | .bash // null) })
' "$here/examples.tsv" > "$here/src/examples.json"
