#!/usr/bin/env node
/**
 * The `hookloom` command.
 */
import { parseArgs } from "node:util";
import { type Io, importHooks, manageExamples, rollbackImport, setup, status, validate } from "./cli/commands.ts";
import { type Harness, harnesses } from "./events.ts";
import { version } from "./version.ts";

const USAGE = `hookloom ${version}: one hook registry for Claude Code, Codex and Antigravity

Examples:
  hookloom setup                    install into every harness found
  hookloom import                   report what would move, changing nothing
  hookloom status --harness codex   check one harness

Usage:
  hookloom setup [--harness claude|codex|antigravity]... [--source <marketplace>]
      Install the plugin, create the registry and record where Node is.
  hookloom status [--harness claude|codex|antigravity]...
      Report installation, Codex approval and the registry, and run a test hook.
  hookloom validate [<registry file>]
      Check that every harness can run a registry.
  hookloom import [--harness claude|codex|antigravity]... [--apply --acknowledge-restart [--acknowledge-codex-review]]
      Move your own hooks into the registry. Without --apply, only report.
  hookloom rollback [<migration>]
      Undo a migration, by default the latest.
  hookloom examples [list | add <name>... | remove <name>...]
      Add or remove the example hooks that ship with hookloom. None runs until added.

The registry is read from HOOKLOOM_REGISTRY, or hookloom/registry.json in your configuration directory.`;

function selectedHarnesses(values: readonly string[]): readonly Harness[] {
  return values.map((value) => {
    const harness = harnesses.find((name) => name === value);
    if (harness === undefined) throw new Error(`unknown harness ${value}`);

    return harness;
  });
}

async function main(argv: readonly string[], io: Io): Promise<number> {
  const { values, positionals } = parseArgs({
    args: [...argv],
    allowPositionals: true,
    options: {
      harness: { type: "string", multiple: true, default: [] },
      source: { type: "string" },
      apply: { type: "boolean", default: false },
      "acknowledge-restart": { type: "boolean", default: false },
      "acknowledge-codex-review": { type: "boolean", default: false },
      help: { type: "boolean", short: "h", default: false },
      version: { type: "boolean", default: false },
    },
  });
  const [command, argument] = positionals;
  const requested = selectedHarnesses(values.harness);
  if (values.version) {
    io.say(version);

    return 0;
  }
  if (values.help || command === undefined) {
    io.say(USAGE);

    return values.help ? 0 : 1;
  }
  if (command === "setup") return setup(io, { harnesses: requested, source: values.source });
  if (command === "status") return status(io, requested);
  if (command === "validate") return validate(io, argument);
  if (command === "import") return importHooks(io, { harnesses: requested, apply: values.apply, acknowledgeRestart: values["acknowledge-restart"], acknowledgeCodexReview: values["acknowledge-codex-review"] });
  if (command === "rollback") return rollbackImport(io, argument);
  if (command === "examples") return manageExamples(io, argument, positionals.slice(["examples", "add"].length));

  throw new Error(`unknown command ${command}; hookloom --help lists the commands`);
}

const io: Io = {
  env: process.env,
  cwd: process.cwd(),
  say: (line) => {
    process.stdout.write(`${line}\n`);
  },
  now: () => new Date(),
};

try {
  process.exitCode = await main(process.argv.slice(2), io);
} catch (error) {
  process.stderr.write(`hookloom: ${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
