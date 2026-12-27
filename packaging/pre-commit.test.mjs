// Runs what .pre-commit-hooks.yaml names as pre-commit would, with a stand-in for our release.
import assert from "node:assert/strict"
import { execFileSync, spawnSync } from "node:child_process"
import crypto from "node:crypto"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { after, test } from "node:test"
import { fileURLToPath } from "node:url"

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)))
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "td-pre-commit-")))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))

const hook = fs.readFileSync(path.join(root, ".pre-commit-hooks.yaml"), "utf8")
const entry = hook.match(/^ {2}entry: (.+)$/m)[1]

// pre-commit runs the entry in its own copy of this repository.
const copy = path.join(tmp, "copy")
for (const f of [entry, "install.sh", "Cargo.toml"]) {
  fs.mkdirSync(path.dirname(path.join(copy, f)), { recursive: true })
  fs.copyFileSync(path.join(root, f), path.join(copy, f))
}

const release = path.join(tmp, "release")
fs.mkdirSync(release)
const program = path.join(tmp, "touchdown")
fs.writeFileSync(program, `#!/bin/sh
[ "$1" = --version ] && { echo "touchdown stand-in"; exit; }
{ printf '<%s>' "$@"; echo " dir=\${GIT_DIR-none} in=$(cat)"; } >> "$SEEN"
exit "$SAYS"
`, { mode: 0o755 })
const system = `${process.platform}-${process.arch}`
const archive = path.join(release, `touchdown-${system}.tar.gz`)
execFileSync("tar", ["-czf", archive, "-C", tmp, "touchdown"])
const sum = crypto.createHash("sha256").update(fs.readFileSync(archive)).digest("hex")
const good = `${sum}  ${path.basename(archive)}\n`

const app = path.join(tmp, "app")
execFileSync("git", ["init", "-q", app])
const seen = path.join(tmp, "seen")

function run(says, ...args) {
  fs.rmSync(seen, { force: true })
  const o = spawnSync(path.join(copy, entry), args, {
    cwd: app, input: "refs/heads/main 1 refs/heads/main 2\n", encoding: "utf8", timeout: 30_000,
    env: { PATH: process.env.PATH, HOME: tmp, SEEN: seen, SAYS: String(says), GIT_DIR: path.join(app, ".git"), TOUCHDOWN_URL: `file://${release}` },
  })
  return { code: o.status, err: o.stderr, seen: fs.existsSync(seen) ? fs.readFileSync(seen, "utf8") : null }
}

test("a damaged download is not run, and does not look like a pass", () => {
  fs.writeFileSync(`${archive}.sha256`, good.replace(/^./, (c) => (c === "0" ? "1" : "0")))
  const o = run(0)
  assert.equal(o.code, 1)
  assert.match(o.err, /nothing was tested: .*damaged/s)
  assert.equal(o.seen, null)
})

test("only NO GOOD stops the push", () => {
  fs.writeFileSync(`${archive}.sha256`, good)
  for (const [says, code] of [[0, 0], [2, 1], [3, 0], [4, 0], [1, 0]]) assert.equal(run(says).code, code, `exit code ${says}`)
})

test("arguments arrive whole, and nothing of git's own", () => {
  assert.equal(run(0, "--check", "npm run 'a b'").seen, "<ref><--check><npm run 'a b'> dir=none in=\n")
})

test("the program is downloaded once", () => {
  fs.rmSync(archive)
  assert.equal(run(0).code, 0)
})

test("the hook runs before a push, on any change, and shows its verdict", () => {
  for (const line of ["id: touchdown-ref", "language: script", "stages: [pre-push]", "always_run: true", "pass_filenames: false", "verbose: true"]) {
    assert.ok(hook.includes(`${line}\n`), line)
  }
  assert.ok(fs.statSync(path.join(root, entry)).mode & 0o100, "can be run")
})
