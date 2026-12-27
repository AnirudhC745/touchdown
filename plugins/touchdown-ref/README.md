# Touchdown ref

A plugin for Claude Code that runs your project's own tests when Claude says that it is done.

If a test fails that passed at your last commit, Claude gets its name and goes back to work, once for each of your messages. If the tests pass, failed before too, or cannot tell, you get one line and Claude does not. It needs no model, no key and no account.

```sh
claude plugin marketplace add deepvariance/touchdown
claude plugin install touchdown-ref@touchdown
```

## What runs on your computer

- **When you send a message:** the hook notes how your files are, with git. It writes one short file into the plugin's own data folder and changes nothing in your project.
- **When Claude stops:** if files changed, it runs `npx -y @deepvariance/touchdown@<version> ref --json`. The version is fixed in [hooks/ref.mjs](hooks/ref.mjs). The first time, npm downloads it.
- **Your tests** run in Touchdown's sandbox, without internet. If they take more than 5 minutes, the hook stops them. `TOUCHDOWN_REF_SECONDS` changes that.

Nothing about your code is sent anywhere. The hook has no dependencies and is one file that you can read.

You need macOS or Linux, git and Node.js. On Windows it does nothing.

The plugin also brings a skill, so that you can ask: "run the touchdown ref".

[All verdicts and other agents](https://github.com/deepvariance/touchdown/blob/main/docs/ref-in-your-agent.md). We make [Touchdown](https://github.com/deepvariance/touchdown), an open-source coding agent. License: Apache 2.0.
