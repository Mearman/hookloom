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

/* Each harness lists entries of several kinds, only some with a version or a path, so an entry is read in full only once its id shows it is this plugin. */
const claudeList = z.array(z.looseObject({ id: z.string() }));
const claudeEntry = z.object({ version: z.string(), installPath: z.string(), enabled: z.boolean() });
const codexList = z.object({ installed: z.array(z.looseObject({ pluginId: z.string() })) });
const codexEntry = z.object({ version: z.string(), enabled: z.boolean() });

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
 * The enabled hookloom plugin in a harness's `plugin list --json` output, or `undefined` when it has none.
 * @throws when the listing, or the plugin's own entry, cannot be read.
 */
export function listedPlugin(harness: Harness, listing: unknown, env: Environment): InstalledPlugin | undefined {
  if (harness === "claude") {
    const entries = claudeList.parse(listing).filter(({ id }) => id === PLUGIN_ID);
    const entry = entries.map((found) => claudeEntry.parse(found)).find(({ enabled }) => enabled);

    return entry === undefined ? undefined : { version: entry.version, directory: entry.installPath };
  }
  const entries = codexList.parse(listing).installed.filter(({ pluginId }) => pluginId === PLUGIN_ID);
  const entry = entries.map((found) => codexEntry.parse(found)).find(({ enabled }) => enabled);

  /* Codex unpacks each version into its own directory of the plugin cache. */
  return entry === undefined ? undefined : { version: entry.version, directory: join(codexDirectory(env), "plugins", "cache", "hookloom", "hookloom", entry.version) };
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

  return listedPlugin(harness, JSON.parse(listed.stdout), env);
}
