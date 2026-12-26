# hookloom

[![GitHub](https://img.shields.io/badge/GitHub-181717?logo=github&logoColor=white)](https://github.com/Mearman/hookloom) [![Release](https://img.shields.io/github/v/release/Mearman/hookloom)](https://github.com/Mearman/hookloom/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/Mearman/hookloom/ci.yml?branch=main)](https://github.com/Mearman/hookloom/actions) [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

One hook registry for Claude Code, Codex and Antigravity.

It is for people who keep their own hooks and use any of these harnesses on one machine or several. Each harness installs hookloom as a plugin. The plugin registers a single pure-Rust dispatcher on its lifecycle events, and the dispatcher runs whatever your registry lists for the event, so a hook is written once and applies across harnesses.

## Requirements

The `hookloom` binary on `PATH` (or bundled under the installed plugin), and Claude Code, Codex, Antigravity (`agy`), or any combination. The npm package carries binaries for macOS (Apple silicon and Intel), Linux (x86-64 and arm64, static, so any distribution) and Windows (x86-64); elsewhere, build it from source.

## Install

```sh
npm install -g hookloom
hookloom setup
```

To build from source instead: `cargo install --git https://github.com/Mearman/hookloom.git hookloom-cli`.

`setup` installs the plugin into each harness it finds from the release that runs it (the npm package is a plugin marketplace of its own), creates an empty registry and records the `hookloom` executable location (`${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/bin`), so hooks also start in applications opened from the desktop. Then:

- In Claude Code, restart open sessions or run `/reload-plugins`.
- In Codex, start `codex`, enter `/hooks` and trust the hookloom entries. Codex skips them until you do, and asks again whenever the plugin's contents change.
- In Antigravity, restart open sessions to load the plugin.

Claude Code records a marketplace in a settings file, and its user `settings.json` is often synced between machines, so `setup` declares the package's marketplace in local scope, in `${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/.claude/settings.local.json`, and enables the plugin in user scope, which names no path. A declaration an earlier release left in the user settings is removed first.

Each machine needs its own `setup`. `--harness claude`, `--harness codex` or `--harness antigravity` limits a command to one harness, and `--source` installs from another marketplace or local plugin directory.

Every harness then runs that one release until the next `setup`. Codex re-fetches Git marketplaces on its own and reinstalls the plugin from whatever npm resolves, which revokes the hooks' trust until someone approves them again, so `setup` replaces a `Mearman/hookloom` marketplace in Codex with the package's own. To install from the Git marketplace by hand instead, accepting that:

```sh
claude plugin marketplace add Mearman/hookloom
claude plugin install hookloom@hookloom
codex plugin marketplace add Mearman/hookloom
codex plugin add hookloom@hookloom
```

## The registry

The registry is `hookloom/registry.json` in your configuration directory (`~/.config` unless `XDG_CONFIG_HOME` is set, `%APPDATA%` on Windows). `HOOKLOOM_REGISTRY` names another file; a leading `~/` there means your home directory, so a settings file shared between machines can set it.

```json
{
  "$schema": "https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/registry.schema.json",
  "hooks": {
    "PreToolUse": [
      {
        "harnesses": ["claude", "codex"],
        "matcher": "Bash",
        "hooks": [{ "type": "command", "command": "~/hooks/check-command.sh", "timeout": 10 }]
      }
    ]
  }
}
```

Events, matchers, handler fields, exit codes and output are the harness's own: see the [Claude Code hooks reference](https://code.claude.com/docs/en/hooks), the [Codex hooks reference](https://learn.chatgpt.com/docs/hooks) and Antigravity's `hooks.md` guide (`agy-customizations`). Command handlers work in all three; HTTP handlers and `if`, `args`, `shell` and `asyncRewake` are Claude Code only; `commandWindows` and `additionalContextLimit` are Codex only; Antigravity supports synchronous command handlers only (`SessionStart`, `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation` and `Stop`) and requires strict camelCase protojson output with exit status `0`. A handler's `onFailure` decides what a timeout, a failure to start, an exit status other than 0 or 2, or invalid JSON output does in all three harnesses: `continue` passes cleanly, `block` turns the failure into the harness's own refusal (in Claude Code and Codex, exit status 2 with the reason on stderr, which each event treats as it treats a handler's own exit 2, or a deny decision on `PermissionRequest`; in Antigravity, `{"decision":"deny","reason":...}` on `PreToolUse` and `terminationBehavior: "terminate"` with an `errorMessage` step on `PreInvocation` and `PostInvocation`), and leaving it out passes the failure to the harness, which lets the action through. `Stop`, `SubagentStop`, `TaskCompleted` and `TeammateIdle` ignore `block`, and Antigravity `SessionStart` and `PostToolUse` have no way to refuse, so they accept only `continue`. A group may set `env`, and so may the whole file under `config.env`.

hookloom adds three handler fields:

| Field | Effect |
| --- | --- |
| `when: {field, pattern}` | Start the handler only when the named input field matches the regular expression. |
| `cache: {ttl, key?, inputs?, replay?}` | Run at most once per `ttl` seconds for each value of the `key` input fields (the working directory by default), and again when a file matched by `inputs` changes. Not on events that can block. |
| `repeat: {window_seconds, ignore_digits?}` | Say the same thing to a session at most once per window. |

It also drops a Stop block that repeats the previous one when no tool has run since. Canonical session bindings link native harness sessions across `claude`, `codex`, and `antigravity` via [`ExaDev/agent-session`](https://github.com/ExaDev/agent-session) and the committed [`x-hookloom` extension manifest](https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/x-hookloom.agent-session-ext.json).

`hookloom validate` checks a registry against all harnesses.

## Moving your existing hooks

```sh
hookloom import
```

reports which of your own hooks (Claude Code's user `settings.json`, Codex's `hooks.json` and Antigravity's `~/.gemini/config/hooks.json`) can move into the registry, and why any must stay. Nothing changes until you add `--apply` with the acknowledgements it asks for:

- `--acknowledge-restart`: reload Claude Code sessions and close Codex sessions first. A Claude Code session that has not reloaded loses the moved hooks, and an open Codex session runs them twice.
- `--acknowledge-codex-review`: Codex reviews the dispatcher once, not each hook, so later registry edits run without review.

Every changed file is backed up first. `hookloom rollback` undoes the latest migration: untouched files return byte-for-byte as they were, and files changed since keep those changes.

These stay native:

- prompt, agent and MCP tool handlers;
- `FileChanged`, `WorktreeCreate` and `WorktreeRemove` hooks;
- Claude Code `SessionEnd` hooks needing more than 1.5 seconds, which a plugin cannot raise, and Codex shutdown hooks beyond 3 seconds;
- `asyncRewake` hooks, and model switch hooks with a matcher;
- project, local and managed settings, and hooks written inline in Codex's `config.toml`.

## Examples

Built-in hooks ship directly inside the `hookloom` binary, including cross-harness session sync (`agent-session-sync`), `dash-guard`, `dewrap`, `private-reference-guard`, `issue-comment-guard`, `default-branch-health`, `browser-close`, `blocked-fetch`, `github-rate-limit`, and `repository-metadata`. None runs until you add it:

```sh
hookloom examples
hookloom examples add agent-session-sync private-reference-guard default-branch-health
hookloom examples remove default-branch-health
```

`add` writes ordinary registry entries, which you can edit. Entries invoke `"${HOOKLOOM_BIN}" _example <name> <harness>` so they continue to follow binary upgrades; your own hooks may reference `${HOOKLOOM_BIN}` too.

## Checking an installation

```sh
hookloom status
```

reports installation, Codex approval, the registry and the recorded `hookloom` binary, and runs a test hook through each installed plugin.

## Updating

Update your `hookloom` binary (`npm install -g hookloom@latest`) and run `hookloom setup` again, which moves every harness to the new release. Then approve the hooks in Codex again (`/hooks`), since their contents changed.

## How it differs from native hooks

- All handlers of an event answer as one hook, so their output shares Claude Code's 10,000 character limit. Longer output is saved to a file by Claude Code rather than lost.
- A failing handler's stderr, and a registry hookloom cannot load, are reported as their first and last 2 KiB, since the harness keeps each report in the session transcript. A registry error is reported once per session for as long as it stays the same. A handler's own exit 2 reason is passed on whole.
- Where handlers disagree, the strictest decision wins, and a handler that merely fails never discards another's decision.
- Handlers under Codex run in your shell, as native hooks do. On Windows that is PowerShell, which reports any failure as status 1: end a command that must block with `; exit $LASTEXITCODE`.
- The plugin runs the dispatcher on every event it registers, including events with no handlers.

## Development

```sh
cargo fmt --manifest-path rust/Cargo.toml --all -- --check
cargo clippy --manifest-path rust/Cargo.toml --workspace --all-targets --all-features -- -D warnings
cargo test --manifest-path rust/Cargo.toml --workspace --all-features
cargo test --manifest-path rust/Cargo.toml --no-default-features -p hookloom-core
cargo run --manifest-path rust/Cargo.toml -p hookloom-xtask -- schema --check
cargo run --manifest-path rust/Cargo.toml -p hookloom-xtask -- manifests --check
cargo run --manifest-path rust/Cargo.toml -p hookloom-xtask -- hygiene
cargo deny --manifest-path rust/Cargo.toml check bans licenses sources
```

Every push to `main` with a `feat`, `fix`, `perf`, `revert` or breaking commit since the last tag releases: CI computes the next version with cocogitto, builds a binary per platform, packs them into the npm package (`hookloom-xtask package`), proves the tarball on each platform (`hookloom-xtask smoke`), publishes it through npm trusted publishing and tags the commit. Nothing is committed back.

## Help

`hookloom --help` lists the commands. Report a problem or ask a question in the [issue tracker](https://github.com/Mearman/hookloom/issues), with the output of `hookloom status`.

## Licence

MIT
