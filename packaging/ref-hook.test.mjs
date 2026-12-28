// Runs the hook of the Claude Code plugin as Claude Code would, with a stand-in for npx.
import assert from "node:assert/strict"
import { execFileSync, spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { after, test } from "node:test"
import { fileURLToPath } from "node:url"

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)))
const plugin = path.join(root, "plugins/touchdown-ref")
const read = (file) => JSON.parse(fs.readFileSync(path.join(root, file), "utf8"))
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "td-hook-")))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))

const bin = path.join(tmp, "bin")
fs.mkdirSync(bin)
fs.writeFileSync(path.join(bin, "npx"), `#!/bin/sh\necho "$@" >> "$SEEN"\n. "$FAKE"\n`, { mode: 0o755 })

const base = {
  type: "result", verdict: "touchdown", reason: "3 tests pass.", failed: [], failed_before: [], passed_before: null,
  output: [], notes: [], sandbox: true, error: null,
}
const verdict = (v) => `echo '{"type":"step"}'\ncat <<'END'\n${JSON.stringify({ ...base, ...v })}\nEND\n`

let n = 0
function project(says = verdict({})) {
  const dir = path.join(tmp, `p${++n}`)
  const app = path.join(dir, "app")
  const seen = path.join(dir, "seen")
  const temp = path.join(dir, "tmp")
  fs.mkdirSync(app, { recursive: true })
  fs.mkdirSync(temp)
  const git = (...args) =>
    execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false", ...args], { cwd: app, encoding: "utf8" })
  git("init", "-q")
  fs.writeFileSync(path.join(app, ".gitignore"), "out/\n")
  fs.writeFileSync(path.join(app, "a.js"), "1\n")
  git("add", "-A")
  git("commit", "-qm", "start")
  const p = {
    app, git, seen, temp,
    data: path.join(dir, "data"),
    says: (text) => fs.writeFileSync(path.join(dir, "fake"), text),
    write: (text, file = "a.js") => fs.writeFileSync(path.join(app, file), text),
    runs: () => (fs.existsSync(seen) ? fs.readFileSync(seen, "utf8").trim().split("\n").length : 0),
    hook(event, more = {}, env = {}) {
      const input = { session_id: "s", transcript_path: "", cwd: app, permission_mode: "default", hook_event_name: event, ...more }
      const o = spawnSync(process.execPath, [path.join(plugin, "hooks/ref.mjs")], {
        cwd: app, input: JSON.stringify(input), encoding: "utf8", timeout: 30_000,
        env: {
          PATH: `${bin}:${process.env.PATH}`, HOME: dir, TMPDIR: temp, SEEN: seen, FAKE: path.join(dir, "fake"),
          CLAUDE_PLUGIN_DATA: p.data, CLAUDE_PROJECT_DIR: app, ...env,
        },
      })
      assert.deepEqual([o.status, o.stderr], [0, ""])
      return o.stdout ? JSON.parse(o.stdout) : null
    },
    start: () => assert.equal(p.hook("UserPromptSubmit", { prompt: "x" }), null),
    stop: (more, env) => p.hook("Stop", { stop_hook_active: false, last_assistant_message: "Done.", background_tasks: [], session_crons: [], ...more }, env),
  }
  p.says(says)
  return p
}
const broken = { verdict: "no_good", reason: "1 test fails that passed at your last commit.", failed: ["login"], passed_before: true }

test("a broken test goes back to the agent, once", () => {
  const p = project(verdict({ ...broken, failed_before: ["cents"] }))
  p.start()
  p.write("2\n")
  const r = p.stop()
  assert.deepEqual(Object.keys(r), ["decision", "reason"])
  assert.equal(r.decision, "block")
  assert.match(r.reason, /NO GOOD\. 1 test fails that passed[^]*Failing:\n- login\n[^]*failed before too\. Leave them alone[^]*\n- cents\n[^]*Do not change, skip or delete a test/)
  assert.match(fs.readFileSync(p.seen, "utf8"), /^-y @deepvariance\/touchdown@\d+\.\d+\.\d+ ref --json\n$/)
  // It changed nothing: no second run.
  assert.equal(p.stop({ stop_hook_active: true }), null)
  assert.equal(p.runs(), 1)
  // It tried and failed again: the user hears of it, and the agent may stop.
  p.write("3\n")
  assert.deepEqual(p.stop({ stop_hook_active: true }), { systemMessage: "Touchdown ref: NO GOOD. 1 test fails that passed at your last commit." })
  // An agent that does not say which round it is could go on forever.
  p.write("4\n")
  assert.equal(p.stop({ stop_hook_active: undefined }).decision, undefined)
  // The next work starts anew.
  p.start()
  p.write("5\n")
  assert.equal(p.stop().decision, "block")
})

test("the other verdicts are one line for the user", () => {
  for (const [v, title] of [["touchdown", "TOUCHDOWN"], ["failed_before", "FAILED BEFORE TOO"], ["no_call", "NO CALL"]]) {
    const p = project(verdict({ verdict: v, reason: "Because\nof this.", notes: ["Fewer tests ran."] }))
    p.start()
    p.write("2\n")
    assert.deepEqual(p.stop(), { systemMessage: `Touchdown ref: ${title}. Because of this. Fewer tests ran.` })
  }
})

test("no call names what fails", () => {
  const p = project(verdict({ verdict: "no_call", reason: "Nobody can tell.", failed: ["a", "b", "c", "d", "e", "f"] }))
  p.start()
  p.write("2\n")
  assert.deepEqual(p.stop(), { systemMessage: "Touchdown ref: NO CALL. Nobody can tell. Failing: a, b, c, d, e, …." })
})

test("it says when nobody knows whether a test passed before", () => {
  const p = project(verdict({ ...broken, passed_before: null, failed: [], output: ["boom\u001b[2J"] }))
  p.start()
  p.write("2\n")
  const { reason } = p.stop()
  assert.match(reason, /Output:\n- boom \[2J\n[^]*It is not known whether this passed before/)
  assert.ok(!reason.includes("\u001b"))
})

test("without a changed file nothing runs", () => {
  const p = project()
  p.write("dirty before the work\n")
  p.start()
  assert.equal(p.stop(), null)
  // What git ignores, and a commit of what was there, are no change.
  fs.mkdirSync(path.join(p.app, "out"))
  p.write("x", "out/x")
  p.git("commit", "-qam", "save")
  assert.equal(p.stop(), null)
  assert.equal(p.runs(), 0)
  // New, changed and deleted files are.
  p.write("new\n", "b.js")
  assert.ok(p.stop())
  fs.rmSync(path.join(p.app, "b.js"))
  assert.ok(p.stop())
  // A plugin that came in the middle of the work knows no start, and neither does a folder without git.
  const late = project()
  late.write("2\n")
  assert.equal(late.stop(), null)
  fs.rmSync(path.join(late.app, ".git"), { recursive: true })
  late.start()
  late.write("3\n")
  assert.equal(late.stop(), null)
  assert.equal(late.runs(), 0)
})

test("it waits while another agent still writes, but not for a server", () => {
  const p = project()
  p.start()
  p.write("2\n")
  assert.equal(p.stop({ background_tasks: [{ id: "1", type: "subagent", status: "running" }] }), null)
  assert.equal(p.runs(), 0)
  assert.ok(p.stop({ background_tasks: [{ id: "2", type: "shell", status: "running" }] }))
})

test("git's index, its objects and the temporary folder stay as they were", () => {
  const p = project()
  p.write("staged\n")
  p.git("add", "a.js")
  p.write("open\n")
  p.write("new\n", "b.js")
  const look = () => [p.git("status", "--porcelain"), p.git("diff", "--cached"), p.git("count-objects", "-v")]
  const before = look()
  p.start()
  p.write("changed\n", "b.js")
  assert.ok(p.stop())
  assert.deepEqual(look(), before)
  assert.deepEqual(fs.readdirSync(p.temp), [])
})

test("a run that takes too long ends, with everything it started", () => {
  const p = project(`sleep 60 &\necho $! > "$SEEN.pid"\nwait\n`)
  p.start()
  p.write("2\n")
  assert.deepEqual(p.stop({}, { TOUCHDOWN_REF_SECONDS: "1" }), { systemMessage: "Touchdown ref: no verdict, it took more than 1 seconds" })
  const pid = Number(fs.readFileSync(`${p.seen}.pid`, "utf8"))
  const gone = () => {
    try {
      return !process.kill(pid, 0)
    } catch (e) {
      return e.code === "ESRCH"
    }
  }
  // The system may take a moment to clear it away.
  for (let i = 0; i < 50 && !gone(); i++) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100)
  assert.ok(gone())
})

test("a ref that cannot run does not hold up the agent", () => {
  const p = project("echo 'npm error ENOTFOUND' >&2; exit $npm_config_fetch_retries\n")
  p.start()
  p.write("2\n")
  assert.match(p.stop().systemMessage, /no verdict, npx ended with 1/)
  p.says(verdict({ verdict: "error", reason: undefined, error: "no project" }))
  p.write("3\n")
  assert.deepEqual(p.stop(), { systemMessage: "Touchdown ref: no verdict. no project" })
})

test("the plugin, the marketplace and the skill fit together", () => {
  const [entry] = read(".claude-plugin/marketplace.json").plugins
  const at = path.join(root, entry.source)
  assert.equal(at, plugin)
  assert.equal(entry.name, read(`${entry.source}/.claude-plugin/plugin.json`).name)
  const { hooks } = read(`${entry.source}/hooks/hooks.json`)
  for (const event of ["UserPromptSubmit", "Stop"]) {
    const [hook] = hooks[event][0].hooks
    assert.ok(fs.existsSync(hook.args[0].replace("${CLAUDE_PLUGIN_ROOT}", at)))
    // The script has 300 seconds and tidies up itself, before Claude Code ends it.
    if (event === "Stop") assert.ok(hook.timeout >= 300 + 12 * 2 + 5)
  }
  const skill = fs.readFileSync(path.join(at, "skills/touchdown-ref/SKILL.md"), "utf8")
  assert.match(skill, /^---\nname: touchdown-ref\ndescription: .{50,1024}\n---\n/)
  // The words and numbers of the program.
  const code = fs.readFileSync(path.join(root, "crates/core/src/referee.rs"), "utf8")
  for (const [name, title] of [["Touchdown", "TOUCHDOWN"], ["NoGood", "NO GOOD"], ["FailedBefore", "FAILED BEFORE TOO"], ["NoCall", "NO CALL"]]) {
    const exit = code.match(new RegExp(`Call::${name} => (\\d+),`))[1]
    assert.ok(skill.includes(`| \`${title}\` | ${exit} |`), title)
  }
  assert.ok(code.includes("This computer has no sandbox") && skill.includes("This computer has no sandbox"))
})
