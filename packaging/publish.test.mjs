// The npm package that people install must not appear before npm serves the programs that it needs.
import assert from "node:assert/strict"
import { spawn } from "node:child_process"
import fs from "node:fs"
import http from "node:http"
import os from "node:os"
import path from "node:path"
import { test } from "node:test"
import { fileURLToPath } from "node:url"

const script = path.join(path.dirname(fileURLToPath(import.meta.url)), "publish.sh")
const systems = ["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64"]

/** Runs publish.sh with an npm that only writes down what it is told. `late` answers of each file are 404. */
async function publish(late, tries) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "td-publish-"))
  const log = []
  const asked = {}
  const server = http.createServer((q, r) => {
    asked[q.url] = (asked[q.url] ?? 0) + 1
    r.statusCode = asked[q.url] > late ? 200 : 404
    if (r.statusCode === 200) log.push(`file ${q.url}`)
    r.end()
  })
  await new Promise((done) => server.listen(0, "127.0.0.1", done))
  try {
    for (const s of [...systems, "main"]) {
      fs.mkdirSync(path.join(dir, "npm", s), { recursive: true })
      const name = s === "main" ? "@a/b" : `@a/b-${s}`
      fs.writeFileSync(path.join(dir, "npm", s, "package.json"), JSON.stringify({ name, version: "1.2.3" }))
    }
    fs.mkdirSync(path.join(dir, "bin"))
    // `npm view` finds nothing, and `npm publish` says where it runs.
    fs.writeFileSync(path.join(dir, "bin/npm"), '#!/bin/sh\n[ "$1" = view ] || echo "publish ${PWD##*/}"\n', { mode: 0o755 })
    const env = { ...process.env, PATH: `${dir}/bin:${process.env.PATH}`, PAUSE: "0", TRIES: `${tries}` }
    env.REGISTRY = `http://127.0.0.1:${server.address().port}`
    const run = spawn("sh", [script, path.join(dir, "npm")], { env })
    run.stdout.on("data", (d) => log.push(...`${d}`.trim().split("\n").filter((l) => l.startsWith("publish"))))
    const code = await new Promise((done) => run.on("close", done))
    return { code, log }
  } finally {
    server.close()
    fs.rmSync(dir, { recursive: true })
  }
}

test("the main package waits until npm serves the others", async () => {
  const { code, log } = await publish(2, 5)
  assert.equal(code, 0)
  const files = systems.map((s) => `file /@a/b-${s}/-/b-${s}-1.2.3.tgz`)
  assert.deepEqual(log.filter((l) => l.startsWith("file")), files)
  assert.deepEqual(log.filter((l) => l.startsWith("publish")), [...systems, "main"].map((s) => `publish ${s}`))
  assert.equal(log.at(-1), "publish main")
})

test("without the others the main package stays away", async () => {
  const { code, log } = await publish(99, 3)
  assert.notEqual(code, 0)
  assert.ok(!log.includes("publish main"))
})
