#!/bin/sh
# Fetch the real-world shell scripts named in a wild-bash manifest (GH-1224).
#
# usage: scripts/fetch-wild-bash.sh <manifest.tsv> <out-dir>
#
# The manifest (bashrs-oracle/data/wild-bash-manifest.tsv) lists scripts BY
# REFERENCE: no third-party text is committed. Tab-separated columns:
#   repo URL, commit SHA (40 hex), path, SPDX licence, SHA-256 of the file.
# Blank lines and lines starting with '#' are skipped.
#
# Each file is downloaded from raw.githubusercontent.com at the pinned commit
# to <out-dir>/<owner>/<repo>/<path>, hashed, and moved into place only if the
# hash matches. A mismatch, a failed download or a bad row stops with exit 1.
# `bashrs corpus export-triage --wild-dir <out-dir>` reads the same layout.
#
# WILD_BASH_RAW_BASE replaces https://raw.githubusercontent.com as the place
# files are read from (a mirror, or a file:// directory in the tests). The
# pinned SHA-256 is checked whatever the base is.

set -eu

if [ "$#" -ne 2 ]; then
    echo "usage: $0 <manifest.tsv> <out-dir>" >&2
    exit 2
fi
manifest=$1
out=$2
# Trailing slashes go first: `link/` names what the link points at, so the
# link test below would not see it.
while :; do
    case $out in
        */) out=${out%/} ;;
        *) break ;;
    esac
done
if [ -z "$out" ]; then
    echo "fetch-wild-bash: out-dir must not be empty or the root directory" >&2
    exit 2
fi
case $out in
    *..*) echo "fetch-wild-bash: out-dir must not contain '..': $out" >&2; exit 2 ;;
esac

if [ ! -f "$manifest" ]; then
    echo "fetch-wild-bash: no such manifest: $manifest" >&2
    exit 2
fi

hash_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

fail() {
    echo "fetch-wild-bash: $1" >&2
    exit 1
}

# Refuse a symbolic link at the output directory or at any component below
# it: a link there would take a download outside the output directory.
# $1 is the output directory, $2 the path below it.
refuse_links() {
    walked=$1
    rest=$2
    if [ -L "$walked" ]; then
        fail "refusing a symbolic link: $walked"
    fi
    while [ -n "$rest" ]; do
        part=${rest%%/*}
        case $rest in
            */*) rest=${rest#*/} ;;
            *) rest= ;;
        esac
        if [ -z "$part" ]; then
            continue
        fi
        walked="$walked/$part"
        if [ -L "$walked" ]; then
            fail "refusing a symbolic link: $walked"
        fi
    done
}

base=${WILD_BASH_RAW_BASE:-https://raw.githubusercontent.com}
tab=$(printf '\t')
count=0
while IFS="$tab" read -r url sha relpath licence want; do
    case "$url" in
        '' | '#'*) continue ;;
    esac
    case $relpath in
        '' | /* | *..*) echo "fetch-wild-bash: unsafe path in manifest: $relpath" >&2; exit 1 ;;
    esac
    case "$sha" in
        *[!0-9a-f]* | '') fail "bad commit in manifest for $relpath: $sha" ;;
    esac
    if [ "${#sha}" -ne 40 ]; then
        fail "commit is not 40 hex characters for $relpath: $sha"
    fi
    case "$url" in
        https://github.com/*/*) ;;
        *) fail "not a github.com repo URL: $url" ;;
    esac
    repo=${url#https://github.com/}
    case $repo in
        *..*) echo "fetch-wild-bash: repo URL must not contain '..': $url" >&2; exit 1 ;;
    esac
    refuse_links "$out" "$repo/$relpath"
    refuse_links "$out" "$repo/$relpath.part"
    dest="$out/$repo/$relpath"
    mkdir -p "$(dirname "$dest")"
    raw="$base/$repo/$sha/$relpath"
    curl --fail --silent --show-error --location --globoff --max-time 60 \
        --output "$dest.part" "$raw" || {
        rm -f "$dest.part"
        fail "download failed: $raw"
    }
    got=$(hash_file "$dest.part")
    if [ "$got" != "$want" ]; then
        rm -f "$dest.part"
        fail "SHA-256 mismatch for $repo/$relpath (licence $licence): want $want, got $got"
    fi
    mv "$dest.part" "$dest"
    count=$((count + 1))
done <"$manifest"

echo "fetch-wild-bash: $count files verified into $out" >&2
