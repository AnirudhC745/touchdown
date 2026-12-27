#!/bin/bash
# What action.yml runs. Everything it gets from a pull request comes through the environment, and is
# never part of a command or of the page as it is.
#
# TOUCHDOWN_URL   folder with the downloads instead of our releases, to try out a build
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
hex='^[0-9a-f]{40,64}$'

# One line that GitHub shows on top of the run. Its own signs have to be written differently.
say() {
    local text=$3
    text=${text//'%'/%25}
    text=${text//$'\r'/%0D}
    text=${text//$'\n'/%0A}
    echo "::$1 title=$2::$text"
}
fail() {
    say error "Touchdown ref" "$1"
    printf '### Touchdown ref could not run\n\n<pre>%s</pre>\n' "$(page "$1")" >> "$GITHUB_STEP_SUMMARY"
    echo "verdict=error" >> "$GITHUB_OUTPUT"
    exit 1
}
page() { printf '%s' "$1" | sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g'; }

# With `pull_request_target` or `workflow_run`, code of strangers would run next to secrets.
case "${GITHUB_EVENT_NAME:-}" in
    pull_request_target | workflow_run)
        fail "This action runs the code of a pull request, so it does not work with \`$GITHUB_EVENT_NAME\`, which has your secrets. Use \`on: pull_request\`." ;;
esac
red=
for v in $(printf '%s' "$FAIL_ON" | tr ',\n' '  '); do
    case "$v" in
        no-good | failed-before | no-call) red="$red ${v//-/_} " ;;
        *) fail "\`fail-on\` knows no-good, failed-before and no-call, not: $v" ;;
    esac
done
for p in git jq curl; do command -v "$p" >/dev/null || fail "This action needs \`$p\` on the runner."; done
cd "$GITHUB_WORKSPACE"
git rev-parse -q --verify HEAD >/dev/null 2>&1 || fail "There is no git checkout here. Put actions/checkout before this step, with \`fetch-depth: 2\`."

tmp=$(mktemp -d "${RUNNER_TEMP:-/tmp}/touchdown.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

has() { git cat-file -e "$1^{commit}" 2>/dev/null; }
get() { git -c core.hooksPath=/dev/null fetch -q --no-tags --no-recurse-submodules "$@" >&2; }
# The commit that the pull request is compared with.
base() {
    # Even when git was told to fetch only one commit, that commit names its parents.
    local parents first second c
    parents=$(git cat-file commit HEAD | sed -n '/^$/q; s/^parent //p')
    { read -r first && read -r second; } <<< "$parents" || true
    if [ "${second:-}" = "$HEAD_SHA" ]; then
        # GitHub's trial merge of the pull request: its first parent is the base as it was merged.
        has "$first" || get --depth=1 origin "$first" || return 1
        echo "$first"
        return
    fi
    if ! has "$BASE_SHA" || ! git merge-base "$BASE_SHA" HEAD >/dev/null; then
        if [ "$(git rev-parse --is-shallow-repository)" = true ]; then get --unshallow origin "$BASE_SHA" || return 1
        else get origin "$BASE_SHA" || return 1; fi
    fi
    c=$(git merge-base "$BASE_SHA" HEAD) && echo "$c"
}
args=(ref --json)
if [ -n "$CHECK" ]; then args+=("--check" "$CHECK"); fi
if [ -n "$BASE_SHA" ]; then
    [[ $BASE_SHA =~ $hex && $HEAD_SHA =~ $hex ]] || fail "The event does not name the commits of the pull request."
    since=$(base) || fail "The base of the pull request is not in this checkout, and it could not be fetched. Give actions/checkout \`fetch-depth: 2\`, or \`fetch-depth: 0\` if you check out the branch itself instead of the merge."
    args+=("--since" "$since")
fi

# The sandbox. Only GitHub's own runners are changed: they are thrown away afterwards.
if [ "$(uname -s)" = Linux ] && [ "${RUNNER_ENVIRONMENT:-}" = github-hosted ]; then
    if ! command -v bwrap >/dev/null; then
        { sudo -n apt-get update -qq && sudo -n apt-get install -y -qq bubblewrap; } >"$tmp/apt" 2>&1 || cat "$tmp/apt" >&2
    fi
    if ! bwrap --ro-bind / / --unshare-pid --unshare-net true 2>/dev/null; then
        # Ubuntu 24.04 lets only programs with a profile make a sandbox. This names no other program.
        printf 'abi <abi/4.0>,\ninclude <tunables/global>\nprofile touchdown-bwrap /usr/bin/bwrap flags=(unconfined) {\n  userns,\n}\n' > "$tmp/bwrap"
        sudo -n apparmor_parser -r "$tmp/bwrap" >&2 || true
    fi
fi

# The version of this action is the version of the program, so whoever pins one pins both.
version=$(sed -n 's/^version = "\([0-9A-Za-z.-]*\)"$/\1/p' "$root/Cargo.toml" | head -1)
TOUCHDOWN_URL=${TOUCHDOWN_URL:-https://github.com/deepvariance/touchdown/releases/download/v$version} \
    TOUCHDOWN_BIN="$tmp/bin" TOUCHDOWN_NO_PATH=1 sh "$root/install.sh" > "$tmp/install" 2>&1 ||
    fail "Touchdown $version could not be installed: $(tail -1 "$tmp/install")"

# What tests print could look like a command to the runner. Until this secret word it listens to none.
# Errors go the same way, because the runner reads the two streams apart and could see them earlier.
word=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
echo "::stop-commands::$word"
code=0
env -u GITHUB_ENV -u GITHUB_PATH -u GITHUB_OUTPUT -u GITHUB_STATE -u GITHUB_STEP_SUMMARY \
    TOUCHDOWN_HOME="$tmp/home" "$tmp/bin/touchdown" "${args[@]}" </dev/null 2>&1 >"$tmp/out" || code=$?
echo
echo "::$word::"

tail -n 1 "$tmp/out" > "$tmp/result"
verdict=$(jq -er '.verdict | select(IN("touchdown", "no_good", "failed_before", "no_call", "error"))' "$tmp/result" 2>/dev/null) ||
    fail "Touchdown $version gave no verdict (exit code $code)."
reason=$(jq -r '.reason // .error // ""' "$tmp/result")
# Such as fewer tests than before.
notes=$(jq -r '.notes[]? | " " + .' "$tmp/result")
names=$(jq -r '(.failed // []) as $f | $f[:3][] | tostring | gsub("[[:cntrl:]]"; " ") | .[:200]' "$tmp/result")
more=$(jq -r '(.failed // [] | length) - 3 | select(. > 0) | "and \(.) more"' "$tmp/result")
names=${names:+$'\n'$names}${more:+$'\n'$more}
[ "$verdict" != error ] || fail "$reason"
# Without a sandbox nothing ran at all. That is a mistake in the setup and no verdict, so it is never green.
if [ "$verdict" = no_call ] && [ "$(jq -r .sandbox "$tmp/result")" = false ]; then
    fail "This runner has no sandbox, so the tests did not run. On Linux, install bubblewrap and let it make user namespaces. Inside a container that is often not allowed."
fi

case $verdict in
    touchdown) title=TOUCHDOWN ;;
    no_good) title="NO GOOD" ;;
    failed_before) title="FAILED BEFORE TOO" ;;
    no_call) title="NO CALL" ;;
esac
# Names of tests and files belong to the pull request. In <pre>, with these signs changed, they stay text.
jq -r --arg title "$title" '
    def clean: tostring | gsub("[[:cntrl:]]"; " ") | .[:300] | gsub("&"; "&amp;") | gsub("<"; "&lt;") | gsub(">"; "&gt;");
    def block($name; $list): ($list // []) as $l | if ($l | length) == 0 then empty else
        "", $name, "", "<pre>" + ($l[:50] | map(clean) | join("\n"))
        + (if ($l | length) > 50 then "\nand \(($l | length) - 50) more" else "" end) + "</pre>" end;
    "### \($title)",
    block("What happened"; [.reason] + .notes),
    block("Failed"; .failed),
    block("Failed before too"; .failed_before),
    block("Output"; .output),
    block("Test files that changed"; .tests_changed),
    block("Test files that are gone"; .tests_deleted),
    block("How"; [.check | select(.) | "check: \(.)"] + [.commit | select(.) | "compared with: \(.)"] + ["\(.seconds | round) seconds"])
' "$tmp/result" > "$tmp/page"
cat "$tmp/page" >> "$GITHUB_STEP_SUMMARY"
echo "verdict=$verdict" >> "$GITHUB_OUTPUT"

if [[ $red == *" $verdict "* ]]; then
    say error "$title" "$reason$notes$names"
    exit 1
fi
kind=warning
if [ "$verdict" = touchdown ] && [ -z "$notes" ]; then kind=notice; fi
say "$kind" "$title" "$reason$notes$names"
