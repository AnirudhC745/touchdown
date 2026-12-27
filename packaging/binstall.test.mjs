// `cargo binstall` finds our releases by what crates/cli/Cargo.toml says about them.
import assert from "node:assert/strict"
import fs from "node:fs"
import path from "node:path"
import { test } from "node:test"
import { fileURLToPath } from "node:url"

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)))
const read = (file) => fs.readFileSync(path.join(root, file), "utf8")

test("cargo binstall knows the file of every system that we release for", () => {
  const released = [...read(".github/workflows/release.yml").matchAll(/target: ([\w-]+), name: ([\w-]+)/g)].map((m) => `${m[1]} ${m[2]}`)
  const known = [...read("crates/cli/Cargo.toml").matchAll(/^([\w-]+)\.pkg-url = "\{ repo \}\/releases\/download\/v\{ version \}\/touchdown-([\w-]+)\.tar\.gz"$/gm)].map((m) => `${m[1]} ${m[2]}`)
  assert.ok(released.length)
  assert.deepEqual(known.sort(), released.sort())
})
