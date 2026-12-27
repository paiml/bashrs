#!/bin/sh
# CE-2 (#1233): move the contracts toolchain pin to a newer version.
#
# Usage: scripts/contracts-bump.sh --to X.Y.Z [--root DIR]
#
# Runs under dash. Beyond POSIX it needs `mktemp -d`, `realpath`, `sed -E` and
# `grep -E` (GNU coreutils, sed and grep have them), and `awk` (gawk, mawk and
# busybox awk all pass the tests).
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
# A command substitution drops trailing line breaks: the `x` keeps the ones in the name.
root=$(realpath "$root" 2>/dev/null && echo x) || refuse "--root is not a directory that can be resolved"
root=${root%x}
root=${root%"
"}
[ -d "$root" ] || refuse "--root is not a directory"
# The manifest list below is one path per line.
case $root in
    *"
"*) refuse "--root holds a line break" ;;
esac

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
# A symbolic link could name a file outside the root: none is followed.
for p in "$root/contracts" "$toolchain" "$root/Cargo.lock"; do
    [ ! -L "$p" ] || refuse "$p is a symbolic link"
done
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
        *"
"*) refuse "a directory under --root holds a line break in its name" ;;
    esac
    [ ! -L "$m" ] || refuse "$m is a symbolic link"
    [ ! -L "${m%/Cargo.toml}" ] || refuse "${m%/Cargo.toml} is a symbolic link"
    [ -f "$m" ] || continue
    manifests="$manifests$m
"
done
# The list is final: no pathname expansion from here on, so a root with glob
# characters in its name is read as written.
set -f

# A pin is the text "=CUR" (with its quotes) on a manifest line whose code names
# aprender. The code of a line ends at the first `#` outside a string, so a
# comment is never read or rewritten. On such a line every exact requirement
# must be written "=CUR": another version, single quotes or a space after `=`
# is refused, not left stale. The match is literal: a dot is not a wildcard.
# shellcheck disable=SC2016
pins_awk='
function code_len(s,    i, c, q) {
    q = ""
    for (i = 1; i <= length(s); i++) {
        c = substr(s, i, 1)
        if (q == "\"" && c == "\\") { if (substr(s, i + 1, 1) ~ /[uU]/) uesc = 1; i++; continue }
        if (q != "") { if (c == q) q = ""; continue }
        if (c == "\"" || c == "\047") { if (substr(s, i, 3) == c c c) multi = 1; q = c }
        else if (c == "#") return i - 1
    }
    return length(s)
}
function count(s, t,    n, at) {
    n = 0
    while ((at = index(s, t)) > 0) { n++; s = substr(s, at + length(t)) }
    return n
}
BEGIN {
    old = "\"=" cur "\""; new = "\"=" to "\""
    exact_re = "[\"\047][ \t]*=[ \t]*[0-9]"
}
{
    uesc = 0; multi = 0; n = code_len($0); code = substr($0, 1, n); rest = substr($0, n + 1)
    if (multi) { bad = "line " NR " opens a multi-line string; write it on one line"; exit }
    if (uesc) { bad = "line " NR " uses a \\u escape; write the character itself"; exit }
    if (index(code, "aprender") == 0 || code ~ /^[ \t]*\[[ \t]*profile[ \t]*\./) { if (mode == "rewrite") print; next }
    if (code ~ /^[ \t]*\[/ || code ~ /^[ \t]*([^=]*\.)?[ \t]*["\047]?package["\047]?[ \t]*=/) { bad = "line " NR " declares an aprender dependency as a table; write it on one line"; exit }
    other = code
    while (match(other, /["\047]?package["\047]?[ \t]*=[ \t]*["\047][^"\047]*["\047]/)) {
        if (index(substr(other, RSTART, RLENGTH), "aprender") == 0) { bad = "line " NR " gives an aprender name to another package"; exit }
        other = substr(other, RSTART + RLENGTH)
    }
    pins = count(code, old)
    any = code
    if (gsub(exact_re, "", any) != pins) { bad = "line " NR " pins an aprender crate in a form other than " old; exit }
    total += pins
    if (mode != "rewrite") next
    out = ""
    while ((at = index(code, old)) > 0) { out = out substr(code, 1, at - 1) new; code = substr(code, at + length(old)) }
    print out code rest
}
END {
    if (bad != "") { print bad; exit 3 }
    if (mode == "check") print total + 0
}
'
cur_re=$(printf '%s' "$cur" | sed 's/\./\\./g')
pins=0
old_ifs=$IFS
IFS='
'
for m in $manifests; do
    # busybox awk does not keep a NUL byte.
    [ "$(tr -d '\000' <"$m" | wc -c)" -eq "$(wc -c <"$m")" ] || refuse "$m holds a NUL byte"
    n=$(awk -v mode=check -v cur="$cur" -v to="$to" "$pins_awk" "$m") || refuse "$m: $n"
    pins=$((pins + n))
    # awk prints every line with a newline: a file without a final one would change.
    [ "$n" -eq 0 ] || [ -z "$(tail -c 1 "$m")" ] || refuse "$m does not end with a newline"
done
[ "$pins" -gt 0 ] || refuse "no aprender dependency is pinned to \"=$cur\" under $root"

backup=$(mktemp -d)
restore() {
    restore_ifs=$IFS
    IFS='
'
    # Every file is tried, manifests first: one that cannot be written back
    # does not stop the others.
    failed=
    i=0
    for m in $manifests; do
        i=$((i + 1))
        # Only a manifest this run rewrote is written back.
        [ -f "$backup/edited.$i" ] || continue
        cat "$backup/manifest.$i" >"$m" || failed="$failed $m"
    done
    [ ! -f "$backup/edited.toolchain" ] || cat "$backup/TOOLCHAIN" >"$toolchain" || failed="$failed $toolchain"
    if [ -f "$backup/Cargo.lock" ]; then
        cat "$backup/Cargo.lock" >"$root/Cargo.lock" || failed="$failed $root/Cargo.lock"
    else
        # There was no lock before: one that cargo wrote is not ours to keep.
        rm -f "$root/Cargo.lock" || failed="$failed $root/Cargo.lock"
    fi
    IFS=$restore_ifs
    [ -z "$failed" ] || echo "contracts-bump: could not restore$failed" >&2
    [ -z "$failed" ]
}
cleanup() {
    rc=$?
    # The restore reads the manifest list: keep pathname expansion off for it.
    set -f
    # Nothing is written back from a backup that is not complete.
    [ "$backed" = no ] || [ "$done_ok" = yes ] || restore || [ "$rc" -ne 0 ] || rc=1
    set +f
    rm -f "$backup"/TOOLCHAIN "$backup"/Cargo.lock "$backup"/manifest.* "$backup"/edited.*
    rmdir "$backup"
    exit "$rc"
}
done_ok=no
backed=no
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
cat "$toolchain" >"$backup/TOOLCHAIN"
[ ! -f "$root/Cargo.lock" ] || cat "$root/Cargo.lock" >"$backup/Cargo.lock"
i=0
for m in $manifests; do
    i=$((i + 1))
    cat "$m" >"$backup/manifest.$i"
done
backed=yes

: >"$backup/edited.toolchain"
sed -E "s/^(version *= *)$cur_re\$/\1$to/" "$backup/TOOLCHAIN" >"$toolchain"
i=0
for m in $manifests; do
    i=$((i + 1))
    # A manifest with no pin is not rewritten at all.
    n=$(awk -v mode=check -v cur="$cur" -v to="$to" "$pins_awk" "$backup/manifest.$i")
    [ "$n" -ne 0 ] || continue
    : >"$backup/edited.$i"
    awk -v mode=rewrite -v cur="$cur" -v to="$to" "$pins_awk" "$backup/manifest.$i" >"$m"
done
IFS=$old_ifs

if "${CARGO:-cargo}" update --workspace --manifest-path "$root/Cargo.toml"; then
    done_ok=yes
    echo "status=bumped from=$cur to=$to"
else
    done_ok=yes
    restore || exit 1
    echo "contracts-bump: cargo could not resolve $to; files restored" >&2
    echo "status=unavailable to=$to"
fi
