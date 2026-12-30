// node --test packaging/
import assert from "node:assert/strict"
import { spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { test } from "node:test"
import { fileURLToPath } from "node:url"

const script = path.join(path.dirname(fileURLToPath(import.meta.url)), "version.mjs")

function project(version, changelog = "# Changelog\n\n## Unreleased\n\n- New thing\n") {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "version-"))
  const file = (name) => path.join(dir, name)
  fs.writeFileSync(file("Cargo.toml"), `[workspace.package]\nversion = "${version}"\n\n[x]\nversion = "9.9.9"\n`)
  const entry = (name, v) => `[[package]]\nname = "${name}"\nversion = "${v}"\n`
  fs.writeFileSync(file("Cargo.lock"), entry("other", version) + entry("touchdown-cli", version) + entry("touchdown-core", version))
  fs.writeFileSync(file("CHANGELOG.md"), changelog)
  const run = (...args) => {
    const r = spawnSync(process.execPath, [script, ...args], { env: { ...process.env, TOUCHDOWN_ROOT: dir }, encoding: "utf8" })
    return { ok: r.status === 0, out: r.stdout.trim(), err: r.stderr.trim() }
  }
  const write = (name, text) => {
    fs.mkdirSync(path.dirname(file(name)), { recursive: true })
    fs.writeFileSync(file(name), text)
  }
  return { run, write, read: (name) => fs.readFileSync(file(name), "utf8") }
}

test("a bump changes all three files and nothing else", () => {
  const p = project("0.1.0")
  assert.equal(p.run("ready").out, "false")
  assert.equal(p.run("bump", "minor").out, "0.2.0")
  assert.match(p.read("Cargo.toml"), /version = "0\.2\.0"[\s\S]*version = "9\.9\.9"/)
  assert.match(p.read("Cargo.lock"), /"other"\nversion = "0\.1\.0"/)
  assert.equal(p.read("Cargo.lock").match(/0\.2\.0/g).length, 2)
  assert.match(p.read("CHANGELOG.md"), /## Unreleased\n\n## 0\.2\.0 - \d{4}-\d\d-\d\d\n\n- New thing/)
  assert.equal(p.run("ready").out, "true")
  assert.equal(p.run("notes").out, "- New thing")
  assert.ok(p.run("check").ok)
  // Nothing new since then.
  assert.match(p.run("bump", "patch").err, /Nothing to release/)
})

test("the plugin gets the new number and runs the version before", () => {
  const p = project("0.1.0")
  const at = "plugins/touchdown-ref"
  p.write(`${at}/.claude-plugin/plugin.json`, '{ "version": "0.1.0" }')
  p.write(`${at}/hooks/ref.mjs`, 'const PACKAGE = "@deepvariance/touchdown@0.0.9"')
  p.write(`${at}/skills/touchdown-ref/SKILL.md`, "npx -y @deepvariance/touchdown@0.0.9 ref")
  assert.ok(p.run("bump", "minor").ok)
  assert.equal(p.read(`${at}/skills/touchdown-ref/SKILL.md`), "npx -y @deepvariance/touchdown@0.1.0 ref")
  assert.equal(p.read(`${at}/.claude-plugin/plugin.json`), '{ "version": "0.2.0" }')
  assert.equal(p.read(`${at}/hooks/ref.mjs`), 'const PACKAGE = "@deepvariance/touchdown@0.1.0"')
})

test("the extension for Gemini CLI gets the new number and the same skill", () => {
  const p = project("0.1.0")
  p.write("gemini-extension.json", '{ "name": "touchdown-ref", "version": "0.1.0" }')
  p.write("skills/touchdown-ref/SKILL.md", "npx -y @deepvariance/touchdown@0.0.9 ref")
  assert.ok(p.run("bump", "minor").ok)
  assert.equal(p.read("gemini-extension.json"), '{ "name": "touchdown-ref", "version": "0.2.0" }')
  assert.equal(p.read("skills/touchdown-ref/SKILL.md"), "npx -y @deepvariance/touchdown@0.1.0 ref")
})

test("Gemini CLI finds the extension, and both skills are the same", () => {
  const root = path.dirname(path.dirname(script))
  const read = (name) => fs.readFileSync(path.join(root, name), "utf8")
  const about = JSON.parse(read("gemini-extension.json"))
  // Gemini CLI refuses other names.
  assert.match(about.name, /^[a-zA-Z0-9-]+$/)
  assert.equal(about.version, JSON.parse(read("plugins/touchdown-ref/.claude-plugin/plugin.json")).version)
  const skill = "skills/touchdown-ref/SKILL.md"
  assert.equal(read(skill), read(`plugins/touchdown-ref/${skill}`), "Change both copies of the skill")
})

test("the examples in the docs follow", () => {
  const p = project("0.1.0")
  const at = "docs/ref-in-your-agent.md"
  p.write(at, "rev: v0.0.7   # newest\n- uses: deepvariance/touchdown@v0.1.0\n- uses: actions/checkout@v7\nTried with 0.0.7\n")
  assert.match(p.run("check").err, /ref-in-your-agent\.md has an example with 0\.0\.7/)
  assert.ok(p.run("bump", "minor").ok)
  assert.equal(p.read(at), "rev: v0.2.0   # newest\n- uses: deepvariance/touchdown@v0.2.0\n- uses: actions/checkout@v7\nTried with 0.0.7\n")
  assert.ok(p.run("check").ok)
  // A preview is not for everyone.
  p.write("CHANGELOG.md", "## Unreleased\n\n- more\n")
  assert.ok(p.run("bump", "0.3.0-beta.1").ok && p.run("check").ok)
  assert.match(p.read(at), /@v0\.2\.0/)
})

test("every kind of bump", () => {
  for (const [from, which, to] of [
    ["1.2.3", "patch", "1.2.4"],
    ["1.2.3", "major", "2.0.0"],
    ["1.2.3-beta.1", "patch", "1.2.3"],
    ["1.2.3-beta.9", "1.2.3-beta.10", "1.2.3-beta.10"],
    ["0.1.0", "0.1.0", "0.1.0"], // the first release
  ])
    assert.equal(project(from).run("bump", which).out, to)
})

test("mistakes change nothing", () => {
  for (const which of ["0.0.9", "0.1.0-beta.1", "banana", "", "1.0.0; rm -rf /"]) {
    const p = project("0.1.0")
    assert.ok(!p.run("bump", which).ok, which)
    assert.match(p.read("Cargo.toml"), /0\.1\.0/)
  }
  const done = project("0.1.0", "## Unreleased\n\n- b\n\n## 0.1.0 - 2026-01-01\n\n- a\n")
  assert.match(done.run("bump", "0.1.0").err, /already/)
  assert.equal(done.run("notes").out, "- a")
})
