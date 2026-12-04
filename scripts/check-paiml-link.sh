#!/bin/sh
# Issue #1022 (C8 of #718): fail unless the paiml.com help-line target returns HTTP 200.
# Usage: scripts/check-paiml-link.sh [URL]
# Exit 0 when the URL returns 200; exit 1 for any other status or no response.
# Runs in the nightly workflow, never as a PR gate (a third-party site outage must not block merges).

URL="${1:-https://paiml.com}"
TIMEOUT="${PAIML_LINK_TIMEOUT:-20}"

code=$(curl -s -o /dev/null -w '%{http_code}' --max-time "$TIMEOUT" "$URL" 2>/dev/null || true)
[ -n "$code" ] || code=000

if [ "$code" = "200" ]; then
    echo "OK $URL returned 200"
    exit 0
fi

echo "FAIL $URL returned $code (expected 200)"
exit 1
