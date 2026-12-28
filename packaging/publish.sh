#!/bin/sh
# Publishes the npm packages that build.mjs made. Safe to run again: what is already there is skipped.
#   packaging/publish.sh out/npm
set -eu
cd "$1"

# npm lists a new package some minutes before it serves the file. Whoever installs in between gets no program,
# and npx keeps that. So the package that people install waits for the files of the others.
served() {
    tries=${TRIES:-90}
    until curl -sfL -o /dev/null "$1"; do
        tries=$((tries - 1))
        if [ "$tries" -le 0 ]; then
            echo "npm does not serve $1 yet. Run this again later." >&2
            exit 1
        fi
        sleep "${PAUSE:-10}"
    done
    echo "npm serves $1"
}

# The package that people install comes last, when the ones it needs exist.
for d in darwin-arm64 darwin-x64 linux-arm64 linux-x64 main; do
    name=$(node -p "require('./$d/package.json').name")
    version=$(node -p "require('./$d/package.json').version")
    if [ "$d" = main ]; then
        for p in darwin-arm64 darwin-x64 linux-arm64 linux-x64; do
            served "${REGISTRY:-https://registry.npmjs.org}/$name-$p/-/${name##*/}-$p-$version.tgz"
        done
    fi
    # A preview must not become what everybody gets.
    case "$version" in *-*) tag=next ;; *) tag=latest ;; esac
    if [ "$(npm view "$name@$version" version 2>/dev/null)" = "$version" ]; then
        echo "$name $version is already published"
    else
        (cd "$d" && npm publish --access public --tag "$tag")
    fi
done
