# Self-play oracle image (image contract: bashrs-oracle/src/selfplay_sandbox.rs, "Image contract").
#
# One executable per shell under /opt/selfplay. Each writes the version of the shell it
# starts to /work/.selfplay-version and then execs that shell with the arguments it was
# given. Versions are read once, at build time, from the packages installed here.
#
# Build, then refer to the result by digest only (the sandbox refuses a tag):
#   docker build -t <registry>/selfplay-oracle -f bashrs-oracle/selfplay-image/oracle.dockerfile bashrs-oracle/selfplay-image
#   docker push <registry>/selfplay-oracle        # prints the sha256 digest
#   SELFPLAY_IMAGE=<registry>/selfplay-oracle@sha256:<digest>
FROM debian@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e

RUN apt-get update \
 && apt-get install -y --no-install-recommends busybox-static strace zsh \
 && rm -rf /var/lib/apt/lists/*

RUN set -eu; mkdir -p /opt/selfplay; \
    mk() { name=$1; version=$2; shift 2; \
      [ -n "$version" ] || { echo "empty version for $name" >&2; exit 1; }; \
      { printf '#!/bin/dash\n'; \
        printf "printf '%%s\\\\n' '%s' > /work/.selfplay-version\n" "$version"; \
        printf 'exec %s "$@"\n' "$*"; } > "/opt/selfplay/$name"; \
      chmod 0755 "/opt/selfplay/$name"; }; \
    mk dash "dash $(dpkg-query -W -f='${Version}' dash)" /bin/dash; \
    mk bash-posix "bash $(bash -c 'printf %s "$BASH_VERSION"')" /bin/bash --posix; \
    mk busybox-ash "$(busybox | head -n 1)" /bin/busybox ash; \
    mk zsh "zsh $(zsh -c 'printf %s "$ZSH_VERSION"')" /bin/zsh; \
    for s in dash bash-posix busybox-ash zsh; do cat "/opt/selfplay/$s"; done; \
    cd /tmp && mkdir -p /work && for s in dash bash-posix busybox-ash zsh; do \
      out=$(printf 'echo ok\n' | "/opt/selfplay/$s" -s); [ "$out" = ok ]; \
      [ -s /work/.selfplay-version ]; rm -f /work/.selfplay-version; done; rmdir /work
