// Runs the script of the GitHub Action as a runner would, with a stand-in for the program.
import assert from "node:assert/strict"
import { execFileSync, spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { after, test } from "node:test"
import { fileURLToPath } from "node:url"

const here = path.dirname(fileURLToPath(import.meta.url))
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "td-action-")))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))

const git = (dir, ...args) =>
  execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false", ...args], {
    cwd: dir,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim()

// The stand-in writes down how it was called, and says what $FAKE holds.
const dist = path.join(tmp, "dist")
fs.mkdirSync(dist)
fs.writeFileSync(
  path.join(dist, "touchdown"),
  `#!/bin/sh
[ "$1" = --version ] && echo "touchdown test" && exit
printf '%s\\n' "$@" > "$SEEN"; env > "$SEEN.env"
echo '::add-mask::from a test' >&2
cat "$FAKE"; exit "$(cat "$FAKE.code")"
`,
  { mode: 0o755 },
)
const system = `${process.platform}-${process.arch}`
execFileSync(path.join(here, "archive.sh"), [dist, system, dist])

// A project with a main branch that moved on, a pull request, and GitHub's trial merge of the two.
const origin = path.join(tmp, "origin")
fs.mkdirSync(origin)
git(origin, "init", "-q", "-b", "main")
git(origin, "config", "uploadpack.allowAnySHA1InWant", "true")
const commit = (name) => {
  fs.writeFileSync(path.join(origin, name), name)
  git(origin, "add", "-A")
  git(origin, "commit", "-qm", name)
  return git(origin, "rev-parse", "HEAD")
}
commit("start")
const left = commit("left")
git(origin, "switch", "-qc", "work")
commit("one")
const head = commit("two")
git(origin, "switch", "-q", "main")
const base = commit("later")
git(origin, "switch", "-q", "--detach")
git(origin, "merge", "-q", "--no-ff", "-m", "Merge", head)
git(origin, "branch", "merge")
git(origin, "switch", "-q", "main")

let n = 0
const good = { type: "result", verdict: "touchdown", reason: "3 tests pass.", check: "npm test", failed: [], failed_before: [], output: [], commit: "abc start", notes: [], tests_changed: [], tests_deleted: [], sandbox: true, seconds: 1.5, error: null }

/** Checks out `branch` as actions/checkout does, and runs the action on it. */
const action = (result = {}, env = {}, { branch = "merge", depth = "--depth=1", before = () => {} } = {}) => {
  const dir = path.join(tmp, `run-${n++}`)
  const work = path.join(dir, "work")
  fs.mkdirSync(path.join(dir, "temp"), { recursive: true })
  git(tmp, "clone", "-q", ...(depth ? [depth] : []), "-b", branch, `file://${origin}`, work)
  before(work)
  const file = (f) => path.join(dir, f)
  const code = { touchdown: 0, no_good: 2, failed_before: 3, no_call: 4 }[result.verdict ?? "touchdown"] ?? 1
  fs.writeFileSync(file("fake"), typeof result === "string" ? result : `{"type":"step"}\n${JSON.stringify({ ...good, ...result })}\n`)
  fs.writeFileSync(file("fake.code"), String(code))
  for (const f of ["summary", "output"]) fs.writeFileSync(file(f), "")
  const r = spawnSync(path.join(here, "action.sh"), {
    encoding: "utf8",
    env: {
      PATH: process.env.PATH, HOME: dir, GITHUB_EVENT_NAME: "pull_request", GITHUB_WORKSPACE: work, RUNNER_TEMP: file("temp"),
      GITHUB_STEP_SUMMARY: file("summary"), GITHUB_OUTPUT: file("output"), GITHUB_ENV: file("env"), GITHUB_PATH: file("path"),
      TOUCHDOWN_URL: `file://${dist}`, FAKE: file("fake"), SEEN: file("seen"),
      CHECK: "", FAIL_ON: "no-good, failed-before", BASE_SHA: base, HEAD_SHA: head, ...env,
    },
  })
  const read = (f) => (fs.existsSync(file(f)) ? fs.readFileSync(file(f), "utf8") : undefined)
  return { code: r.status, log: r.stdout, errors: r.stderr, summary: read("summary"), output: read("output"), args: read("seen")?.trimEnd().split("\n"), env: read("seen.env"), left: fs.readdirSync(file("temp")), work }
}

test("each verdict gives its colour, and fail-on changes it", () => {
  const colour = (verdict, env) => action({ verdict }, env).code
  assert.deepEqual(["touchdown", "no_good", "failed_before", "no_call"].map((v) => colour(v)), [0, 1, 1, 0])
  assert.equal(colour("no_call", { FAIL_ON: "no-good,no-call" }), 1)
  assert.equal(colour("failed_before", { FAIL_ON: "no-good" }), 0)
  const wrong = action({}, { FAIL_ON: "no-god" })
  assert.equal(wrong.code, 1)
  assert.equal(wrong.args, undefined)
  assert.match(wrong.log, /not: no-god/)
})

test("fewer tests are said on top too", () => {
  const r = action({ notes: ["1 test ran here. At abc, 2 tests ran."] })
  assert.equal(r.code, 0)
  assert.match(r.log, /^::warning title=TOUCHDOWN::3 tests pass\. 1 test ran here\. At abc, 2 tests ran\.$/m)
})

test("compares with the base of the pull request, however little was checked out", () => {
  // The branch in the event can be older than what GitHub merged: the merge itself knows better.
  for (const depth of ["--depth=1", "--depth=2", ""]) {
    for (const BASE_SHA of [base, left]) {
      const r = action({}, { BASE_SHA }, { depth })
      assert.deepEqual(r.args, ["ref", "--json", "--since", base], depth + r.log)
      assert.equal(git(r.work, "cat-file", "-t", base), "commit")
    }
  }
  // Whoever checks out the branch itself gets the commit where it left main.
  for (const depth of ["--depth=1", ""]) {
    assert.deepEqual(action({}, {}, { branch: "work", depth }).args, ["ref", "--json", "--since", left])
  }
  // Not a pull request: the ref chooses.
  assert.deepEqual(action({}, { GITHUB_EVENT_NAME: "push", BASE_SHA: "", HEAD_SHA: "" }).args, ["ref", "--json"])
})

test("says what to set when the base cannot be fetched", () => {
  const r = action({}, {}, { before: (dir) => git(dir, "remote", "set-url", "origin", "file:///nowhere") })
  assert.equal(r.code, 1)
  assert.equal(r.args, undefined)
  assert.match(r.log, /::error .*fetch-depth: 2/)
  assert.match(r.summary, /fetch-depth: 2/)
  assert.equal(r.output, "verdict=error\n")
})

test("text of a pull request stays text", () => {
  const evil = "</pre><img src=x>![a](http://x)\n::error::owned\u001b[31m & %0A"
  const r = action({ verdict: "no_good", reason: evil, failed: [evil], notes: [evil], tests_deleted: [evil], commit: evil })
  assert.equal(r.code, 1)
  assert.ok(!r.summary.includes("<img") && r.summary.includes("&lt;/pre&gt;&lt;img src=x&gt;"), r.summary)
  assert.equal(r.summary.match(/<pre>/g).length, r.summary.match(/<\/pre>/g).length)
  assert.ok(!/^::error::owned/m.test(r.log), r.log)
  // What the tests print comes while the runner listens to no commands.
  const [, word] = r.log.match(/^::stop-commands::([0-9a-f]{32})$/m)
  const at = (t) => r.log.indexOf(t)
  assert.ok(at("::stop-commands::") < at("::add-mask::") && at("::add-mask::") < at(`::${word}::`), r.log)
  assert.doesNotMatch(r.errors, /add-mask/)
  // A command as input is one argument, and no part of a shell line.
  const CHECK = "npm test; echo $(touch owned) `touch owned` ' \""
  assert.deepEqual(action({}, { CHECK }).args.slice(2, 4), ["--check", CHECK])
  assert.equal(action({}, { BASE_SHA: "--upload-pack=x" }).code, 1)
})

test("the log names the first failed tests", () => {
  const r = action({ verdict: "no_good", reason: "4 tests fail.", failed: ["a", "b\n::error::c", "d", "e"] })
  assert.match(r.log, /^::error title=NO GOOD::4 tests fail\.%0Aa%0Ab ::error::c%0Ad%0Aand 1 more$/m)
})

test("long lists are cut", () => {
  const failed = Array.from({ length: 70 }, (_, i) => `t${i} ${"x".repeat(1000)}`)
  const { summary } = action({ verdict: "no_good", failed })
  assert.ok(summary.includes("and 20 more") && summary.length < 20_000, summary.length)
})

test("tests cannot reach the files that steer the workflow, and nothing stays", () => {
  const r = action()
  assert.doesNotMatch(r.env, /^GITHUB_(ENV|PATH|OUTPUT|STATE|STEP_SUMMARY)=/m)
  assert.deepEqual(r.left, [])
  assert.equal(r.output, "verdict=touchdown\n")
})

test("never green when nothing ran", () => {
  for (const GITHUB_EVENT_NAME of ["pull_request_target", "workflow_run"]) {
    const r = action({}, { GITHUB_EVENT_NAME })
    assert.equal(r.code, 1)
    assert.equal(r.args, undefined)
  }
  const no = action({ verdict: "no_call", sandbox: false })
  assert.equal(no.code, 1)
  assert.match(no.log, /no sandbox/)
  assert.equal(action("Error: what is ref?\n").code, 1)
  assert.equal(action({ verdict: "error", error: "broken" }).code, 1)
  assert.equal(action({}, {}, { before: (dir) => fs.rmSync(path.join(dir, ".git"), { recursive: true }) }).code, 1)
})

test("a damaged download is never started", () => {
  const bad = path.join(tmp, "bad")
  fs.mkdirSync(bad)
  fs.copyFileSync(path.join(dist, `touchdown-${system}.tar.gz.sha256`), path.join(bad, `touchdown-${system}.tar.gz.sha256`))
  fs.writeFileSync(path.join(bad, `touchdown-${system}.tar.gz`), "broken")
  const r = action({}, { TOUCHDOWN_URL: `file://${bad}` })
  assert.equal(r.code, 1)
  assert.equal(r.args, undefined)
  assert.match(r.log, /damaged/)
})

test("action.yml gives inputs to the script through the environment only", () => {
  const text = fs.readFileSync(path.join(here, "..", "action.yml"), "utf8")
  const [, run] = text.match(/^ {6}run: (.*)$/m)
  assert.equal(run, `'"$GITHUB_ACTION_PATH/packaging/action.sh"'`)
  assert.equal(text.match(/^\s*(- )?run:/gm).length, 1)
})

test("only GitHub's own Linux runners are changed", () => {
  // A system that looks like Linux and does not let bubblewrap make a sandbox.
  const bin = path.join(tmp, "bin")
  fs.mkdirSync(bin)
  const calls = path.join(tmp, "sudo")
  const put = (name, text) => fs.writeFileSync(path.join(bin, name), `#!/bin/sh\n${text}\n`, { mode: 0o755 })
  put("uname", '[ "$1" = -m ] && echo x86_64 || echo Linux')
  put("bwrap", "exit 1")
  put("sudo", `printf '%s\\n' "$*" >> ${calls}; shift 3; cat "$@" >> ${calls}`)
  execFileSync(path.join(here, "archive.sh"), [dist, "linux-x64", dist])
  const env = { PATH: `${bin}:${process.env.PATH}` }
  assert.equal(action({}, { ...env, RUNNER_ENVIRONMENT: "self-hosted" }).code, 0)
  assert.ok(!fs.existsSync(calls))
  assert.equal(action({}, { ...env, RUNNER_ENVIRONMENT: "github-hosted" }).code, 0)
  assert.match(fs.readFileSync(calls, "utf8"), /^-n apparmor_parser -r .*\n[^]*profile touchdown-bwrap \/usr\/bin\/bwrap flags=\(unconfined\) \{\n {2}userns,\n\}/)
})
