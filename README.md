# hookloom

One hook registry for Claude Code, Codex and Antigravity.

It is for people who keep their own hooks and use any of these harnesses on one machine or several. Each harness installs hookloom as a plugin. The plugin registers a single dispatcher on its lifecycle events, and the dispatcher runs whatever your registry lists for the event, so a hook is written once and applies across harnesses.

## Requirements

Node 22 or later with npm, and Claude Code, Codex, Antigravity (`agy`) or any combination.

## Install

```sh
npx hookloom setup
```

`setup` installs the plugin into each harness it finds, creates an empty registry and records where Node is, so that hooks also start in applications opened from the desktop. Then:

- In Claude Code, restart open sessions or run `/reload-plugins`.
- In Codex, start `codex`, enter `/hooks` and trust the hookloom entries. Codex skips them until you do.
- In Antigravity, restart open sessions to load the plugin.

Each machine needs its own `setup`. `--harness claude`, `--harness codex` or `--harness antigravity` limits a command to one harness, and `--source` installs from another marketplace or local plugin directory.

To install by hand instead:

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

Events, matchers, handler fields, exit codes and output are the harness's own: see the [Claude Code hooks reference](https://code.claude.com/docs/en/hooks), the [Codex hooks reference](https://learn.chatgpt.com/docs/hooks) and Antigravity's `hooks.md` guide (`agy-customizations`). Command handlers work in all three; HTTP handlers and `if`, `args`, `shell`, `onFailure` and `asyncRewake` are Claude Code only; `commandWindows` and `additionalContextLimit` are Codex only; Antigravity supports synchronous command handlers only (`SessionStart`, `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation` and `Stop`) and requires strict camelCase protojson output with exit status `0`. A group may set `env`, and so may the whole file under `config.env`.

hookloom adds three handler fields:

| Field | Effect |
| --- | --- |
| `when: {field, pattern}` | Start the handler only when the named input field matches the regular expression. |
| `cache: {ttl, key?, inputs?, replay?}` | Run at most once per `ttl` seconds for each value of the `key` input fields (the working directory by default), and again when a file matched by `inputs` changes. Not on events that can block. |
| `repeat: {window_seconds, ignore_digits?}` | Say the same thing to a session at most once per window. |

It also drops a Stop block that repeats the previous one when no tool has run since.

`npx hookloom validate` checks a registry against all harnesses.

## Moving your existing hooks

```sh
npx hookloom import
```

reports which of your own hooks (Claude Code's user `settings.json`, Codex's `hooks.json` and Antigravity's `~/.gemini/config/hooks.json`) can move into the registry, and why any must stay. Nothing changes until you add `--apply` with the acknowledgements it asks for:

- `--acknowledge-restart`: reload Claude Code sessions and close Codex sessions first. A Claude Code session that has not reloaded loses the moved hooks, and an open Codex session runs them twice.
- `--acknowledge-codex-review`: Codex reviews the dispatcher once, not each hook, so later registry edits run without review.

Every changed file is backed up first. `npx hookloom rollback` undoes the latest migration: untouched files return exactly as they were, and files changed since keep those changes.

These stay native:

- prompt, agent and MCP tool handlers;
- `FileChanged`, `WorktreeCreate` and `WorktreeRemove` hooks;
- Claude Code `SessionEnd` hooks needing more than 1.5 seconds, which a plugin cannot raise, and Codex shutdown hooks beyond 3 seconds;
- `asyncRewake` hooks, and model switch hooks with a matcher;
- project, local and managed settings, and hooks written inline in Codex's `config.toml`.

## Examples

Some hooks ship with hookloom. None runs until you add it:

```sh
npx hookloom examples
npx hookloom examples add private-reference-guard default-branch-health
npx hookloom examples remove default-branch-health
```

`add` writes ordinary registry entries, which you can edit. They name the installed package as `${HOOKLOOM_ROOT}` and the Node running the dispatcher as `${HOOKLOOM_NODE}`, which hookloom fills in when it runs a command, so they survive updates; your own hooks may use both names too.

## Checking an installation

```sh
npx hookloom status
```

reports installation, Codex approval, the registry and the recorded Node, and runs a test hook through each installed plugin.

## Updating

Run `claude plugin update hookloom@hookloom`, `codex plugin add hookloom@hookloom`, or `npx hookloom setup --harness antigravity`. Codex asks you to approve the hooks again after an update, because the plugin's contents changed. Codex honours npm's release-age setting when it fetches the package; Claude Code does not.

## How it differs from native hooks

- All handlers of an event answer as one hook, so their output shares Claude Code's 10,000 character limit. Longer output is saved to a file by Claude Code rather than lost.
- Where handlers disagree, the strictest decision wins, and a handler that merely fails never discards another's decision.
- Handlers under Codex run in your shell, as native hooks do. On Windows that is PowerShell, which reports any failure as status 1: end a command that must block with `; exit $LASTEXITCODE`.
- The plugin runs the dispatcher on every event it registers, including events with no handlers.

## Development

```sh
pnpm install
pnpm typecheck
pnpm lint:check
pnpm test
pnpm build
pnpm test:e2e
```

`pnpm test:e2e` installs the built package into Claude Code and Codex in throwaway home directories, so it needs a build first, and npm 11.10 or later for its release-age cases.

## Help

`npx hookloom --help` lists the commands. Report a problem or ask a question in the [issue tracker](https://github.com/Mearman/hookloom/issues), with the output of `npx hookloom status`.

## Licence

MIT
