/**
 * Proves an installed plugin end to end: runs its own hook entry, as the harness would, against a throwaway registry whose one hook leaves a mark.
 */
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { once } from "node:events";
import { z } from "zod";
import { type Platform, claudeUsesPowerShell, invocation } from "../dispatch/command-line.ts";
import type { Harness } from "../events.ts";
import type { Environment } from "../paths.ts";
import type { InstalledPlugin } from "./harnesses.ts";

const HOOK_FILES: Record<Exclude<Harness, "antigravity">, string> = { claude: "hooks.json", codex: "codex.json" };

const handlerSchema = z.object({ command: z.string(), commandWindows: z.string().optional() });
const entries = z.object({ hooks: z.record(z.string(), z.array(z.object({ hooks: z.array(handlerSchema) }))) });
const antigravityEntries = z.object({
  hookloom: z.record(z.string(), z.array(z.union([handlerSchema, z.object({ hooks: z.array(handlerSchema) })]))),
});

/* Codex substitutes the plugin root into a command itself; Claude Code turns its placeholders into environment references when the shell is PowerShell. */
function asHandedToTheShell(harness: Harness, command: string, root: string, platform: Platform): string {
  if (harness === "codex") return command.replaceAll("${PLUGIN_ROOT}", root.replaceAll("\\", "/"));
  if (harness === "antigravity") return command;

  return claudeUsesPowerShell(platform) ? command.replaceAll("${CLAUDE_PLUGIN_ROOT}", "${env:CLAUDE_PLUGIN_ROOT}") : command;
}

function entryHandler(harness: Harness, pluginDirectory: string, probeEvent: string) {
  if (harness === "antigravity") {
    const first = antigravityEntries.parse(JSON.parse(readFileSync(join(pluginDirectory, "hooks.json"), "utf8"))).hookloom[probeEvent]?.[0];
    if (first === undefined) return undefined;

    return "hooks" in first ? first.hooks[0] : first;
  }

  return entries.parse(JSON.parse(readFileSync(join(pluginDirectory, "hooks", HOOK_FILES[harness]), "utf8"))).hooks[probeEvent]?.[0]?.hooks[0];
}

/** Resolves when the installed entry ran the probe hook; rejects with what it printed otherwise. */
export async function roundTrip(harness: Harness, plugin: InstalledPlugin, env: Environment): Promise<void> {
  const directory = mkdtempSync(join(tmpdir(), "hookloom-status-"));
  try {
    const probeEvent = harness === "antigravity" ? "PreInvocation" : "UserPromptSubmit";
    const marker = join(directory, "ran");
    const probe = join(directory, "probe.mjs");
    writeFileSync(probe, `import { writeFileSync } from "node:fs";\nwriteFileSync(${JSON.stringify(marker)}, "ran");\n`);
    const registry = join(directory, "registry.json");
    const command = process.platform === "win32" ? "node" : JSON.stringify(process.execPath);
    writeFileSync(registry, JSON.stringify({ [probeEvent]: [{ harnesses: [harness], command: `${command} ${JSON.stringify(probe.replaceAll("\\", "/"))}` }] }));
    const handler = entryHandler(harness, plugin.directory, probeEvent);
    if (handler === undefined) throw new Error("the installed plugin has no prompt hook entry");
    const childEnv = { ...env, HOOKLOOM_REGISTRY: registry, HOOKLOOM_CACHE_DIR: join(directory, "cache"), CLAUDE_PLUGIN_ROOT: plugin.directory, PLUGIN_ROOT: plugin.directory };
    const windows = process.platform === "win32";
    const platform = { windows, env: childEnv };
    const configured = windows ? (handler.commandWindows ?? handler.command) : handler.command;
    const run = invocation(harness, { command: asHandedToTheShell(harness, configured, plugin.directory, platform) }, platform);
    const verbatim = windows && basename(run.program).toLowerCase() === "cmd.exe";
    const child = spawn(run.program, [...run.args], { env: childEnv, cwd: plugin.directory, stdio: "pipe", ...(verbatim ? { windowsVerbatimArguments: true } : {}) });
    const errors: Buffer[] = [];
    child.stderr.on("data", (chunk: Buffer) => {
      errors.push(chunk);
    });
    child.stdin.once("error", () => undefined);
    const input =
      harness === "antigravity"
        ? JSON.stringify({ hookEventName: "PreInvocation", invocationNum: 0, initialNumSteps: 0, lastUserInput: "hookloom status", cwd: directory })
        : JSON.stringify({ hook_event_name: probeEvent, prompt: "hookloom status" });
    child.stdin.end(input);
    await once(child, "close");
    if (!existsSync(marker)) throw new Error(Buffer.concat(errors).toString("utf8").trim() || "the probe hook did not run");
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}
