// Runs the installer of the dev container feature with stand-ins for the package managers and curl.
// Real containers are tested by .github/workflows/devcontainer.yml.
import assert from "node:assert/strict"
import { spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { after, test } from "node:test"
import { fileURLToPath } from "node:url"

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)))
const src = path.join(root, "devcontainer/src")
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "td-devcontainer-")))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))

const tool = (dir, name, text) => fs.writeFileSync(path.join(dir, name), `#!/bin/sh\n${text}\n`, { mode: 0o755 })
const real = (name) => ["/usr/bin", "/bin"].map((d) => path.join(d, name)).find((f) => fs.existsSync(f))

let n = 0
/** Runs the installer on a system that has only `managers`. */
function install(version, managers = ["apt-get"], { offline = false } = {}) {
  const dir = path.join(tmp, `s${++n}`)
  const bin = path.join(dir, "bin")
  fs.mkdirSync(bin, { recursive: true })
  for (const t of ["rm", "mktemp", "sh"]) fs.symlinkSync(real(t), path.join(bin, t))
  const seen = path.join(dir, "seen")
  for (const m of managers) tool(bin, m, `echo "${m} $*" >> "$SEEN"`)
  tool(bin, "id", "echo 0")
  tool(bin, "chown", `echo "chown $*" >> "$SEEN"`)
  // The stand-in for the installer of a release says what it was given.
  tool(bin, "curl", `echo "curl $*" >> "$SEEN"\n${offline ? "exit 6" : ""}
for last; do :; done
echo 'echo "installer $TOUCHDOWN_BIN \${TOUCHDOWN_VERSION-newest} $TOUCHDOWN_NO_PATH" >> "$SEEN"' > "$last"`)
  const env = { PATH: bin, SEEN: seen, TMPDIR: dir }
  if (version !== undefined) env.VERSION = version
  // /var/lib/apt/lists belongs to the system of whoever runs this test.
  const script = fs.readFileSync(path.join(src, "touchdown/install.sh"), "utf8").replace("/var/lib/apt/lists", path.join(dir, "lists"))
  const o = spawnSync("/bin/sh", ["-c", script], { env, encoding: "utf8", timeout: 30_000 })
  return { code: o.status, err: o.stderr, seen: fs.existsSync(seen) ? fs.readFileSync(seen, "utf8") : "" }
}
const from = "https://github.com/deepvariance/touchdown/releases"

test("the newest release, or the one that was asked for", () => {
  for (const [version, url, asked] of [
    [undefined, `${from}/latest/download/install.sh`, "newest"],
    ["latest", `${from}/latest/download/install.sh`, "newest"],
    ["0.7.0", `${from}/download/v0.7.0/install.sh`, "0.7.0"],
    ["v0.7.0", `${from}/download/v0.7.0/install.sh`, "0.7.0"],
  ]) {
    const o = install(version)
    assert.equal(o.code, 0, o.err)
    assert.ok(o.seen.includes(` ${url} `), o.seen)
    assert.ok(o.seen.endsWith(`installer /usr/local/bin ${asked} 1\nchown 0:0 /usr/local/bin/touchdown\n`), o.seen)
  }
})

test("each system gets git and the sandbox", () => {
  for (const m of ["apt-get", "apk", "dnf"]) {
    const o = install("latest", [m])
    assert.equal(o.code, 0, o.err)
    assert.match(o.seen, new RegExp(`^${m} .*bubblewrap.* git`, "m"))
  }
})

test("mistakes stop the build", () => {
  assert.match(install("latest", []).err, /none of apt-get, apk and dnf/)
  for (const bad of ["../x", "1 2", "$(id)"]) {
    const o = install(bad)
    assert.deepEqual([o.code, o.seen], [1, ""], bad)
    assert.match(o.err, /not a version/)
  }
  const o = install("9.9.9", ["apt-get"], { offline: true })
  assert.equal(o.code, 1)
  assert.match(o.err, /could not download .*v9\.9\.9/)
})

test("the folder has the shape that the specification asks for", () => {
  for (const id of fs.readdirSync(src)) {
    const feature = JSON.parse(fs.readFileSync(path.join(src, id, "devcontainer-feature.json"), "utf8"))
    assert.equal(feature.id, id)
    assert.match(feature.version, /^\d+\.\d+\.\d+$/)
    const tests = path.join(root, "devcontainer/test", id)
    for (const f of ["test.sh", ...Object.keys(JSON.parse(fs.readFileSync(path.join(tests, "scenarios.json"), "utf8"))).map((s) => `${s}.sh`)]) {
      assert.ok(fs.existsSync(path.join(tests, f)), f)
    }
  }
})
