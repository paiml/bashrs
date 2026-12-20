#!/bin/sh
# CE-2 (#1233): move the contracts toolchain pin to a newer version.
#
# Usage: scripts/contracts-bump.sh --to X.Y.Z [--root DIR]
#
# Runs under dash. Beyond POSIX it needs `mktemp -d`, `realpath`, `sed -E` and
# `grep -E` (GNU coreutils, sed and grep have them).
#
# Rewrites the version line of contracts/TOOLCHAIN and every exact aprender pin
# ("=CUR") in the workspace manifests, then re-resolves Cargo.lock with
# `$CARGO update --workspace`. All or nothing: when the lockfile cannot be
# resolved, every file is put back.
#
# Last line of output, exit 0:
#   status=current version=V       nothing to do
#   status=bumped from=CUR to=V    files changed
#   status=unavailable to=V        V cannot be resolved yet; files restored
# Exit 2: refused (bad argument, older target, malformed tree). No file changes.
#
# Contract: .pmat-work/1233/contract.json. Tests: tests/contracts_bump.rs.
set -eu

refuse() {
    echo "contracts-bump: $1" >&2
    exit 2
}

root=.
to=
have_to=no
while [ "$#" -gt 0 ]; do
    case "$1" in
        --to)
            [ "$#" -ge 2 ] || refuse "--to needs a version"
            to=$2
            have_to=yes
            shift 2
            ;;
        --root)
            [ "$#" -ge 2 ] || refuse "--root needs a directory"
            root=$2
            shift 2
            ;;
        *) refuse "unknown argument '$1'" ;;
    esac
done
[ "$have_to" = yes ] || refuse "usage: contracts-bump.sh --to X.Y.Z [--root DIR]"
# One canonical absolute path, so every file below is named from a resolved directory.
root=$(realpath "$root" 2>/dev/null) || refuse "--root is not a directory that can be resolved"
[ -d "$root" ] || refuse "--root is not a directory"

# X.Y.Z, decimal numbers without leading zeros, nothing else (one line).
is_version() {
    [ "$(printf '%s\n' "$1" | wc -l)" -eq 1 ] || return 1
    printf '%s\n' "$1" | grep -q -E '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
}

# Exit 0 when version $1 is newer than version $2, comparing numbers.
is_newer() {
    a_rest=$1
    b_rest=$2
    for _ in 1 2 3; do
        a=${a_rest%%.*}
        b=${b_rest%%.*}
        a_rest=${a_rest#*.}
        b_rest=${b_rest#*.}
        if [ "${#a}" -ne "${#b}" ]; then
            [ "${#a}" -gt "${#b}" ]
            return
        fi
        if [ "$a" != "$b" ]; then
            # Same length: text order is number order.
            [ "$(printf '%s\n%s\n' "$a" "$b" | LC_ALL=C sort | tail -n 1)" = "$a" ]
            return
        fi
    done
    return 1
}

is_version "$to" || refuse "'$to' is not a version of the form X.Y.Z"

toolchain=$root/contracts/TOOLCHAIN
[ -f "$toolchain" ] || refuse "$toolchain is missing"
line='^version *= *(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
[ "$(grep -c -E "$line" "$toolchain" || true)" = 1 ] ||
    refuse "$toolchain must hold exactly one 'version = X.Y.Z' line"
[ "$(grep -c -E '^[[:space:]]*version' "$toolchain" || true)" = 1 ] ||
    refuse "$toolchain must hold exactly one 'version = X.Y.Z' line"
cur=$(sed -n -E "s/$line/\1.\2.\3/p" "$toolchain")

if [ "$to" = "$cur" ]; then
    echo "status=current version=$cur"
    exit 0
fi
is_newer "$to" "$cur" || refuse "target $to is older than the current version $cur"

# The workspace manifests: the root and one level down, without the two
# directories that are outside the workspace.
manifests=
for m in "$root"/Cargo.toml "$root"/*/Cargo.toml; do
    case "$m" in
        "$root"/fuzz/Cargo.toml | "$root"/rash-mcp/Cargo.toml) continue ;;
    esac
    [ -f "$m" ] || continue
    manifests="$manifests$m
"
done
# The list is final: no pathname expansion from here on, so a root with glob
# characters in its name is read as written.
set -f

# A pin is the text "=CUR" (with its quotes) after the word aprender on a line,
# both outside a comment. Dots are escaped: they are not wildcards.
cur_re=$(printf '%s' "$cur" | sed 's/\./\\./g')
pin_line="^[^#]*aprender[^#]*\"=$cur_re\""
pins=0
old_ifs=$IFS
IFS='
'
for m in $manifests; do
    n=$(grep -c -E "$pin_line" "$m" || true)
    pins=$((pins + n))
    # Pins this script cannot rewrite line by line are refused, not left stale.
    if grep -E '^[^#]*aprender[^#]*"=[0-9]' "$m" | grep -q -v -E "$pin_line"; then
        refuse "$m pins an aprender crate to a version other than \"=$cur\""
    fi
    if grep -q -E '^[[:space:]]*\[[^#]*aprender' "$m"; then
        refuse "$m declares an aprender dependency as a table; write it on one line"
    fi
done
[ "$pins" -gt 0 ] || refuse "no aprender dependency is pinned to \"=$cur\" under $root"

backup=$(mktemp -d)
restore() {
    restore_ifs=$IFS
    IFS='
'
    cat "$backup/TOOLCHAIN" >"$toolchain"
    if [ -f "$backup/Cargo.lock" ]; then
        cat "$backup/Cargo.lock" >"$root/Cargo.lock"
    else
        # There was no lock before: one that cargo wrote is not ours to keep.
        rm -f "$root/Cargo.lock"
    fi
    i=0
    for m in $manifests; do
        i=$((i + 1))
        cat "$backup/manifest.$i" >"$m"
    done
    IFS=$restore_ifs
}
cleanup() {
    rc=$?
    set +f
    [ "$done_ok" = yes ] || restore
    rm -f "$backup"/TOOLCHAIN "$backup"/Cargo.lock "$backup"/manifest.*
    rmdir "$backup"
    exit "$rc"
}
done_ok=no
cat "$toolchain" >"$backup/TOOLCHAIN"
[ ! -f "$root/Cargo.lock" ] || cat "$root/Cargo.lock" >"$backup/Cargo.lock"
i=0
for m in $manifests; do
    i=$((i + 1))
    cat "$m" >"$backup/manifest.$i"
done
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

sed -E "s/^(version *= *)$cur_re\$/\1$to/" "$backup/TOOLCHAIN" >"$toolchain"
i=0
for m in $manifests; do
    i=$((i + 1))
    sed -E "/$pin_line/s/\"=$cur_re\"/\"=$to\"/g" "$backup/manifest.$i" >"$m"
done
IFS=$old_ifs

if "${CARGO:-cargo}" update --workspace --manifest-path "$root/Cargo.toml"; then
    done_ok=yes
    echo "status=bumped from=$cur to=$to"
else
    echo "contracts-bump: cargo could not resolve $to; files restored" >&2
    restore
    done_ok=yes
    echo "status=unavailable to=$to"
fi
