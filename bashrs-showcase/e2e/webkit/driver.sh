#!/bin/sh
# Runs WebKitWebDriver in a container, where it is not installed: WEBKIT_DRIVER=.../driver.sh
# The container stops itself after two minutes, because the test cannot stop it.
set -eu
image=bashrs-webkit:24.04
docker build -q -t "$image" "$(dirname "$0")" > /dev/null
exec docker run --rm --network host --ipc host --cap-drop ALL \
    --security-opt no-new-privileges "$image" \
    timeout 120 xvfb-run -a WebKitWebDriver "$@"
