/**
 * What the commands need to know about each installed harness: where it keeps things and how its plugin commands are run.
 */
import { homedir } from "node:os";
import { join } from "node:path";
import { z } from "zod";
import type { Harness } from "../events.ts";
import { type Environment, claudeDirectory } from "../paths.ts";
import { findProgram, runProgram } from "./programs.ts";

export const PLUGIN_ID = "hookloom@hookloom";

export function codexDirectory(env: Environment): string {
  return env["CODEX_HOME"] ?? join(homedir(), ".codex");
}

/** The file each harness reads a user's own hooks from. */
export function nativeHookFiles(env: Environment): Record<Harness, string> {
  return { claude: join(claudeDirectory(env), "settings.json"), codex: join(codexDirectory(env), "hooks.json") };
}

export interface InstalledPlugin {
  readonly version: string;
  readonly directory: string;
}

const claudeList = z.array(z.object({ id: z.string(), version: z.string(), installPath: z.string(), enabled: z.boolean() }));
const codexList = z.object({ installed: z.array(z.object({ pluginId: z.string(), version: z.string(), enabled: z.boolean() })) });

const INSTALL: Record<Harness, (source: string) => readonly (readonly string[])[]> = {
  claude: (source) => [
    ["plugin", "marketplace", "add", source],
    ["plugin", "install", PLUGIN_ID],
  ],
  codex: (source) => [
    ["plugin", "marketplace", "add", source],
    ["plugin", "add", PLUGIN_ID],
  ],
};

/** The commands that install the plugin from a marketplace source. */
export function installCommands(harness: Harness, source: string): readonly (readonly string[])[] {
  return INSTALL[harness](source);
}

/**
 * The enabled hookloom plugin of a harness, or `undefined` when it has none.
 * @throws when the harness is not on the PATH or cannot list its plugins.
 */
export async function installedPlugin(harness: Harness, env: Environment): Promise<InstalledPlugin | undefined> {
  const program = findProgram(harness, env);
  if (program === undefined) throw new Error(`${harness} is not on the PATH`);
  const listed = await runProgram(program, ["plugin", "list", "--json"], env);
  if (listed.code !== 0) throw new Error(`${harness} could not list its plugins: ${listed.stderr.trim()}`);
  const document: unknown = JSON.parse(listed.stdout);
  if (harness === "claude") {
    const entry = claudeList.parse(document).find((plugin) => plugin.id === PLUGIN_ID && plugin.enabled);

    return entry === undefined ? undefined : { version: entry.version, directory: entry.installPath };
  }
  const entry = codexList.parse(document).installed.find((plugin) => plugin.pluginId === PLUGIN_ID && plugin.enabled);

  /* Codex unpacks each version into its own directory of the plugin cache. */
  return entry === undefined ? undefined : { version: entry.version, directory: join(codexDirectory(env), "plugins", "cache", "hookloom", "hookloom", entry.version) };
}
