#!/bin/sh
# What .pre-commit-hooks.yaml runs, in the project that is pushed. Arguments go to `touchdown ref`.
#
# TOUCHDOWN_URL   folder with the downloads instead of our releases, to try out a build
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
# The version of this hook is the version of the program, so whoever pins one pins both.
version=$(sed -n 's/^version = "\([0-9A-Za-z.-]*\)"$/\1/p' "$root/Cargo.toml" | head -1)
# In pre-commit's own copy of this repository, so it goes away together with that copy.
bin="$root/target/pre-commit/$version"
if [ ! -x "$bin/touchdown" ]; then
    said=$(TOUCHDOWN_URL=${TOUCHDOWN_URL:-https://github.com/deepvariance/touchdown/releases/download/v$version} \
        TOUCHDOWN_BIN="$bin" TOUCHDOWN_NO_PATH=1 sh "$root/install.sh" 2>&1) || {
        echo "Touchdown $version could not be installed, so nothing was tested: $said" >&2
        exit 1
    }
fi
# Git tells its hooks about this repository. The ref looks for itself.
# shellcheck disable=SC2046
unset $(git rev-parse --local-env-vars)
code=0
"$bin/touchdown" ref "$@" </dev/null || code=$?
# Only NO GOOD stops the push.
[ "$code" -ne 2 ]
