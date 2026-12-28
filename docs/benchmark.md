# Benchmark

Measured from 24 to 26 December 2026 on an Apple silicon Mac with 12 cores and 24 GB of memory. Every test with a model used `deepseek/deepseek-v4.1-flash-1214`, and cost is counted at the listed prices, with the lower price for cached input.

## Against other agents on small tasks

7 small Python tasks, 3 runs each, all agents mixed together in one session, with the same meter for everyone. The original tests were put back before judging.

| | Solved | Time per solved task | Median time | Cost per solved task | Model calls |
|---|---|---|---|---|---|
| **Touchdown** | 21/21 | **12.0 s** | **10.6 s** | $0.0007 | 4.3 |
| Pi 1.11.0 | 21/21 | 12.6 s | 11.9 s | **$0.0006** | 4.9 |
| OpenCode 2.6.7 | 21/21 | 14.6 s | 14.2 s | $0.0012 | 6.0 |
| Cline 3.0.77 | 21/21 | 16.4 s | 16.0 s | $0.0011 | 5.3 |
| Claude Code 2.1.355 | 21/21 | 18.8 s | 17.9 s | $0.0020 | 5.4 |
| Goose 1.64.0 | 21/21 | 19.7 s | 16.2 s | $0.0012 | 7.6 |
| Kilo Code 7.10.0 | 21/21 | 19.7 s | 19.9 s | $0.0022 | 5.4 |
| Crush 1.1.0 | 21/21 | 20.2 s | 16.6 s | $0.0022 | 7.0 |
| Open Interpreter 0.0.71 | 21/21 | 23.9 s | 24.8 s | $0.0021 | 6.5 |
| Qwen Code 0.31.0 | 21/21 | 24.0 s | 21.5 s | $0.0019 | 7.0 |
| Aider 0.86.2 | 19/21 | 24.7 s | 25.3 s | $0.0014 | 5.8 |

- **Touchdown and Pi are too close to call.** Touchdown was a little faster, Pi a little cheaper. With this few runs, either can be chance.
- **Single runs vary a lot.** The slowest: Touchdown 26 s, Pi 26 s, OpenCode 25 s, Claude Code 33 s, Goose 46 s.
- **Failures.** Aider left two tasks unsolved, `02-cross-file-units` and `07-rename-api`.
- **Repeats.** One Crush run ended because the model server broke off, and was repeated. An earlier session was thrown away and run again in full, because code that never ends had crashed our judge. The judge now counts such code as unsolved.
- **Settings.** Every agent had a fresh home folder and could edit files and run the tests without asking. Aider does not look for tests by itself, so it was given the test command. Open Interpreter ran in its `native` mode, because its recommended one for this model refuses other addresses. OpenCode 2 is the npm package `@opencode/cli`, run with `--standalone --auto`.
- **Left out.** Editors such as VS Code, because they cannot do a task from a script.

**What this does not show**

- The tasks are small, few, and written by us. Nearly every run solved its task, so this says nothing about who solves harder problems. The next test does.
- The other agents do things that Touchdown does not, and part of their longer instructions pays for that.
- Claude Code is built for Claude models and was used here with another model. With its own models it will behave differently.

Run it yourself. The agents run commands on your computer without asking during this test.

```sh
TENSORFACTORY_API_KEY=... python3 bench/compare.py --agents touchdown,pi,opencode,goose,cline,claude,aider,kilo,qwen,crush,interpreter --runs 3 --limit 5.00
```

## Against other agents on real projects

60 tasks made from real fixes in well-known Rust, Python and JavaScript projects. The tests of the project's own developers decide, and the agent never sees them. One run for each agent and task, with a limit of 15 minutes, all with the same model. Measured on 26 December 2026.

| | Solved | Broke a test that worked | Said "done" without being done | Average time | Average cost |
|---|---|---|---|---|---|
| **Touchdown 0.4.1** | **44 of 60** | **3** | **1** | 539 s | **$0.024** |
| Claude Code 2.1.355 | 38 of 60 | 10 | 5 | 551 s | $0.044 |
| OpenCode 2.6.7 | 35 of 60 | 8 | 7 | **491 s** | $0.028 |
| Pi 1.11.0 | 32 of 60 | 16 | 5 | 540 s | $0.032 |

How sure is this? The 95% interval of the difference between Touchdown and each of the others:

| Touchdown against | Solved | Broke a test | False "done" | Time | Cost |
|---|---|---|---|---|---|
| Claude Code | can be chance | 2 to 22 points less | 2 to 13 points less | can be chance | $0.013 to $0.028 less |
| OpenCode | 3 to 27 points more | can be chance | 3 to 18 points less | can be chance | can be chance |
| Pi | 7 to 33 points more | 10 to 33 points less | can be chance | can be chance | $0.002 to $0.014 less |

**We used 45 of these tasks to choose Touchdown's features**, so it has an advantage on them. The other 15 were kept aside:

| | The 45 tasks we worked with | The 15 kept aside |
|---|---|---|
| Touchdown | 34 | 10 |
| Claude Code | 30 | 8 |
| OpenCode | 25 | 10 |
| Pi | 23 | 9 |

On the 15 alone nobody is clearly ahead, and OpenCode solved as many as Touchdown. They are too few to settle it either way.

- **Claude Code is built for Claude models** and ran with another one here. With its own models it will behave differently.
- **Time.** No agent was clearly faster. Touchdown ran out of time in 20 tasks, Claude Code in 20, OpenCode in 21, Pi in 27. Work that was already right at that moment still counts as solved.
- **"Done"** means that the program ended without an error code. Touchdown also ends with one when it could not get the tests to pass. That happened in 11 tasks, and all of them turned out to be solved.
- **What we repeated, and why.** In our first session, the box that we put around the other agents stopped Claude Code from running any command, and our settings kept OpenCode out of the temporary folder. Both results were thrown away and all 60 tasks run again. Eight runs of Pi that the model server had broken off were repeated, and so were 16 runs of these three agents from minutes in which the disk may have been full. The reason decided what was repeated, never the result. Touchdown's 60 runs are all from the first session.
- **Same limits for everyone.** No internet for the commands and no web tools, because the answers are on the web. Writing was possible only in the project and in temporary folders. Eight tasks ran at the same time.

How the tasks were chosen and how to run it: [bench/hard](../bench/hard/README.md).

## An older Touchdown against a newer one

The same 60 tasks, to find out whether our changes help. Each task ran three times with each build, with a limit of 15 minutes.

45 tasks, 135 runs for each build:

| | Before | After | Difference, 95% interval |
|---|---|---|---|
| Solved | 68.9% | **83.7%** | 4 to 26 points more |
| Broke a test that worked | 17.8% | **4.4%** | 4 to 23 points less |
| Said "done" without being done | 3.7% | 2.2% | can be chance |
| Average time | 577 s | **452 s** | 76 to 177 s less |
| Average cost | $0.039 | **$0.029** | $0.006 to $0.015 less |

15 other tasks were kept aside until the end and then ran once with the finished build, 45 runs for each:

| | Before | After | Difference, 95% interval |
|---|---|---|---|
| Solved | 73.3% | 77.8% | can be chance |
| Broke a test that worked | 13.3% | **2.2%** | 2 to 22 points less |
| Said "done" without being done | 0% | 2.2% (1 run) | can be chance |
| Average time | 539 s | **423 s** | 62 to 174 s less |
| Average cost | $0.036 | **$0.024** | $0.008 to $0.016 less |

- "Before" is a development build from 24 December, not a published version. "After" is a later build from the same day in the first table, and the newest one, with more fixes, in the second.
- The gain in speed, cost and unbroken tests shows up in both. The gain in solved tasks is clear only in the first; 15 tasks are too few to confirm it.
- 18 of the 135 runs of each build were repeated, whether they had passed or not, because other work had slowed the computer. One held-back run was repeated because the test script had failed.
- These are bug fixes and small features in libraries. They say nothing about large changes or user interfaces.

The rules we set before the first result are in [bench/hard](../bench/hard/README.md).

## One agent or several?

One job with six separate modules to write in JavaScript, with 37 tests. Six runs each way, mixed together. All twelve runs passed every test.

| | Median time | Fastest | Slowest | Median cost |
|---|---|---|---|---|
| Six agents at once | **47 s** | 33 s | 62 s | $0.0071 |
| One agent | 61 s | 43 s | 104 s | **$0.0045** |

Several agents were faster here and cost more. The job was made for splitting, so this is close to the best case.

## Memory per session

A scripted model, median of three runs. Memory is the physical footprint that macOS reports, added up over all processes.

| Workload | 1 session | 10 sessions | Each extra session |
|---|---|---|---|
| Without a window, five turns | 4.9 MiB | 5.4 MiB | 0.05 MiB |
| Terminal, five turns | 4.2 MiB | 43.2 MiB | 4.3 MiB |
| Fresh terminal | 3.8 MiB | 36.0 MiB | 3.6 MiB |

"Without a window" is `touchdown acp`, which keeps many conversations in one process. Terminal sessions are separate programs without a shared server, so each brings its own memory. Repeat it with `python3 bench/memory.py`; it needs no key.

## Size and speed

| | Limit | Measured |
|---|---|---|
| Program | 15 MB | 8.3 MB (Linux: up to 11.3 MB) |
| Memory, waiting, as `ps` counts it | | 7 MB |
| Start until the first screen | | 7 ms |
| Key press until visible | 10 ms | 0.10 ms (99th percentile 0.18 ms) |
| Mapping Django, about 7,100 files | | 0.2 s the first time, 0.07 s after |
