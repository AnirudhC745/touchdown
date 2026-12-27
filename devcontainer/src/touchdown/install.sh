#!/bin/sh
# Installs Touchdown while a dev container is built, as root.
#
# VERSION   the option of the feature: latest, or a version such as 0.7.0
set -eu

fail() { echo "touchdown: $1" >&2; exit 1; }

version=${VERSION:-latest}
version=${version#v}
releases=https://github.com/deepvariance/touchdown/releases
case "$version" in
    latest) url=$releases/latest/download ;;
    *[!0-9A-Za-z.-]*) fail "this is not a version: $version" ;;
    *) url=$releases/download/v$version ;;
esac

# Git and bubblewrap are for the work of Touchdown, the rest for the download.
if command -v apt-get >/dev/null; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends bubblewrap ca-certificates curl git
    rm -rf /var/lib/apt/lists/*
elif command -v apk >/dev/null; then
    apk add --no-cache bubblewrap ca-certificates curl git
elif command -v dnf >/dev/null; then
    dnf install -y bubblewrap ca-certificates git tar
    # Small images have curl-minimal, which does the same and does not go together with curl.
    command -v curl >/dev/null || dnf install -y curl
else
    fail "this image has none of apt-get, apk and dnf"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL --proto '=https' --proto-redir '=https' "$url/install.sh" -o "$tmp/install.sh" || fail "could not download $url/install.sh"
# The script of a release compares the program with its checksum.
[ "$version" = latest ] || export TOUCHDOWN_VERSION="$version"
bin=${TOUCHDOWN_BIN:-/usr/local/bin}
TOUCHDOWN_BIN="$bin" TOUCHDOWN_NO_PATH=1 sh "$tmp/install.sh"
# Unpacked by root, the program belongs to the user number that built it. That may be somebody here.
[ "$(id -u)" != 0 ] || chown 0:0 "$bin/touchdown"
