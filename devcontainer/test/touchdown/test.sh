#!/bin/bash
# Runs inside a container that has the feature, see .github/workflows/devcontainer.yml.
set -e

# From the devcontainer CLI: https://github.com/devcontainers/cli/blob/main/docs/features/test.md
# shellcheck source=/dev/null
source dev-container-features-test-lib

check "touchdown starts" bash -c "touchdown --version | grep -E '^touchdown [0-9]+\.[0-9]+\.[0-9]+'"
# On Fedora, /usr/local/sbin is a link to /usr/local/bin and comes first.
check "it is there for everybody" test "$(readlink -f "$(command -v touchdown)")" = /usr/local/bin/touchdown
check "only root can change it" test "$(stat -c "%u %a" /usr/local/bin/touchdown)" = "0 755"
check "bubblewrap" bwrap --version
check "git" git --version

reportResults
