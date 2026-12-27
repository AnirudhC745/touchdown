#!/bin/bash
set -e

# shellcheck source=/dev/null
source dev-container-features-test-lib

check "the version that was asked for" bash -c "touchdown --version | grep -Fx 'touchdown 0.7.0'"

reportResults
