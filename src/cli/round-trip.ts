/**
 * Proves an installed plugin end to end: runs its own hook entry, as the harness would, against a throwaway registry whose one hook leaves a mark.
 */
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { once } from "node:events";
import { z } from "zod";
import { invocation } from "../dispatch/command-line.ts";
import type { Harness } from "../events.ts";
import type { Environment } from "../paths.ts";
import type { InstalledPlugin } from "./harnesses.ts";

const HOOK_FILES: Record<Harness, string> = { claude: "hooks.json", codex: "codex.json" };
const PROBE_EVENT = "UserPromptSubmit";

const entries = z.object({ hooks: z.record(z.string(), z.array(z.object({ hooks: z.array(z.object({ command: z.string(), commandWindows: z.string().optional() })) }))) });

/** Resolves when the installed entry ran the probe hook; rejects with what it printed otherwise. */
export async function roundTrip(harness: Harness, plugin: InstalledPlugin, env: Environment): Promise<void> {
  const directory = mkdtempSync(join(tmpdir(), "hookloom-status-"));
  try {
    const marker = join(directory, "ran");
    const probe = join(directory, "probe.mjs");
    writeFileSync(probe, `import { writeFileSync } from "node:fs";\nwriteFileSync(${JSON.stringify(marker)}, "ran");\n`);
    const registry = join(directory, "registry.json");
    const command = process.platform === "win32" ? "node" : JSON.stringify(process.execPath);
    writeFileSync(registry, JSON.stringify({ [PROBE_EVENT]: [{ harnesses: [harness], command: `${command} ${JSON.stringify(probe.replaceAll("\\", "/"))}` }] }));
    const handler = entries.parse(JSON.parse(readFileSync(join(plugin.directory, "hooks", HOOK_FILES[harness]), "utf8"))).hooks[PROBE_EVENT]?.[0]?.hooks[0];
    if (handler === undefined) throw new Error("the installed plugin has no prompt hook entry");
    const childEnv = { ...env, HOOKLOOM_REGISTRY: registry, HOOKLOOM_CACHE_DIR: join(directory, "cache"), CLAUDE_PLUGIN_ROOT: plugin.directory, PLUGIN_ROOT: plugin.directory };
    const windows = process.platform === "win32";
    /* Claude Code turns its placeholders into environment references for PowerShell. */
    const run = invocation(harness, handler, { windows, env: childEnv });
    const args = windows && /powershell|pwsh/iu.test(run.program) ? run.args.map((argument) => argument.replaceAll("${CLAUDE_PLUGIN_ROOT}", "${env:CLAUDE_PLUGIN_ROOT}")) : run.args;
    const child = spawn(run.program, [...args], { env: childEnv, stdio: "pipe", windowsVerbatimArguments: run.verbatim === true });
    const errors: Buffer[] = [];
    child.stderr.on("data", (chunk: Buffer) => {
      errors.push(chunk);
    });
    child.stdin.once("error", () => undefined);
    child.stdin.end(JSON.stringify({ hook_event_name: PROBE_EVENT, prompt: "hookloom status" }));
    await once(child, "close");
    if (!existsSync(marker)) throw new Error(Buffer.concat(errors).toString("utf8").trim() || "the probe hook did not run");
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}
