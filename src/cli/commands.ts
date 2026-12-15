/**
 * The `hookloom` commands. Each returns the status the process should exit with.
 */
import { accessSync, constants, existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { type Harness, harnesses } from "../events.ts";
import { examples } from "../examples/catalogue.ts";
import { addExample, removeExample } from "../examples/install.ts";
import { atomicWrite } from "../files.ts";
import { apply, emptyRegistry, plan, rollback } from "../migrate/apply.ts";
import { type Environment, configurationDirectory, registryPath } from "../paths.ts";
import { checkRegistry } from "../registry/check.ts";
import { parseRegistry } from "../registry/schema.ts";
import { listHooks } from "./codex.ts";
import { PLUGIN_ID, installCommands, installedPlugin, nativeHookFiles, prepareAntigravitySource, programName } from "./harnesses.ts";
import { inOrder } from "./in-order.ts";
import { findProgram, runProgram } from "./programs.ts";
import { roundTrip } from "./round-trip.ts";

export interface Io {
  readonly env: Environment;
  readonly cwd: string;
  readonly say: (line: string) => void;
  readonly now: () => Date;
}

const DEFAULT_SOURCE = "Mearman/hookloom";
const EXAMPLES_SHOWN = 3;
const APPROVAL_STEPS = "Approve the hooks in Codex before they run: start codex, enter /hooks and trust the hookloom entries. Codex asks again after each plugin update.";

function present(env: Environment): readonly Harness[] {
  return harnesses.filter((harness) => findProgram(programName(harness), env) !== undefined);
}

function chosen(io: Io, requested: readonly Harness[]): readonly Harness[] {
  const selected = requested.length > 0 ? requested : present(io.env);
  if (selected.length === 0) throw new Error("neither claude, codex nor agy is on the PATH");

  return selected;
}

/* The launcher reads this file where the harness's PATH may have no Node. Windows installers put Node on every application's PATH. */
function recordedNode(env: Environment): string {
  return join(configurationDirectory(env), "node");
}

async function install(io: Io, harness: Harness, source: string): Promise<void> {
  const binary = programName(harness);
  const program = findProgram(binary, io.env);
  if (program === undefined) throw new Error(`${binary} is not on the PATH`);
  const prepared = harness === "antigravity" ? prepareAntigravitySource(source) : { target: source };
  /* Each command depends on the one before it. */
  try {
    await inOrder(installCommands(harness, prepared.target), async (args) => {
      const finished = await runProgram(program, args, io.env);
      if (finished.code !== 0) throw new Error(`${binary} ${args.join(" ")} failed: ${(finished.stderr || finished.stdout).trim()}`);
    });
  } finally {
    prepared.cleanup?.();
  }
  io.say(`${harness}: installed ${PLUGIN_ID} from ${source}`);
}

export async function setup(io: Io, options: { readonly harnesses: readonly Harness[]; readonly source?: string | undefined }): Promise<number> {
  const source = options.source ?? DEFAULT_SOURCE;
  const selected = chosen(io, options.harnesses);
  await inOrder(selected, async (harness) => install(io, harness, source));
  const registry = registryPath(io.env);
  if (existsSync(registry)) io.say(`registry: kept ${registry}`);
  else {
    atomicWrite(registry, emptyRegistry);
    io.say(`registry: created ${registry}`);
  }
  if (process.platform !== "win32") {
    const node = findProgram("node", io.env) ?? process.execPath;
    atomicWrite(recordedNode(io.env), `${node}\n`);
    io.say(`node: recorded ${node}`);
  }
  if (selected.includes("claude")) io.say("Restart open Claude Code sessions, or run /reload-plugins in each.");
  if (selected.includes("codex")) io.say(`${APPROVAL_STEPS} Then restart open Codex sessions.`);
  if (selected.includes("antigravity")) io.say("Restart open Antigravity sessions to load the updated plugin.");

  return 0;
}

function registryProblems(path: string): readonly string[] {
  try {
    return checkRegistry(parseRegistry(JSON.parse(readFileSync(path, "utf8")))).map((problem) => `${problem.harness} ${problem.event}: ${problem.message}`);
  } catch (error) {
    return [error instanceof Error ? error.message : String(error)];
  }
}

export function validate(io: Io, path = registryPath(io.env)): number {
  const problems = registryProblems(path);
  if (problems.length === 0) io.say(`${path}: valid`);
  else for (const problem of problems) io.say(`${path}: ${problem}`);

  return problems.length === 0 ? 0 : 1;
}

function codexCommand(env: Environment): { command: string; args: readonly string[] } {
  const command = findProgram("codex", env);
  if (command === undefined) throw new Error("codex is not on the PATH");

  return { command, args: [] };
}

/** The hookloom hooks Codex would skip because nobody has approved them as they now are. */
async function unapproved(io: Io): Promise<readonly string[]> {
  const hooks = (await listHooks(codexCommand(io.env), io.cwd, io.env)).filter((hook) => hook.pluginId === PLUGIN_ID);
  if (hooks.length === 0) return ["Codex lists no hookloom hooks"];

  return hooks.filter((hook) => hook.enabled && hook.trustStatus !== "trusted").map((hook) => `${hook.eventName} is ${hook.trustStatus}`);
}

async function harnessStatus(io: Io, harness: Harness): Promise<boolean> {
  const plugin = await installedPlugin(harness, io.env);
  if (plugin === undefined) {
    io.say(`${harness}: the plugin is not installed`);

    return false;
  }
  io.say(`${harness}: installed ${plugin.version}`);
  let healthy = true;
  if (harness === "codex") {
    const waiting = await unapproved(io);
    if (waiting.length === 0) io.say("codex: hooks approved");
    else {
      healthy = false;
      io.say(`codex: ${String(waiting.length)} hooks need approval (${waiting.slice(0, EXAMPLES_SHOWN).join(", ")}). ${APPROVAL_STEPS}`);
    }
  }
  try {
    await roundTrip(harness, plugin, io.env);
    io.say(`${harness}: a test hook ran through the installed plugin`);
  } catch (error) {
    healthy = false;
    io.say(`${harness}: the installed plugin did not run a test hook: ${error instanceof Error ? error.message : String(error)}`);
  }

  return healthy;
}

function nodeStatus(io: Io): boolean {
  if (process.platform === "win32") return true;
  const file = recordedNode(io.env);
  if (!existsSync(file)) {
    io.say("node: none recorded, so hooks start only where the harness's PATH has Node. Run hookloom setup.");

    return true;
  }
  const node = readFileSync(file, "utf8").trim();
  try {
    accessSync(node, constants.X_OK);
    io.say(`node: ${node}`);

    return true;
  } catch {
    io.say(`node: the recorded ${node} cannot be run. Run hookloom setup.`);

    return false;
  }
}

export async function status(io: Io, requested: readonly Harness[]): Promise<number> {
  let healthy = nodeStatus(io);
  const registry = registryPath(io.env);
  if (existsSync(registry)) healthy = validate(io, registry) === 0 && healthy;
  else io.say(`registry: none at ${registry}`);
  /* One harness at a time, so the report reads in order. */
  const reports = await inOrder(chosen(io, requested), async (harness) => harnessStatus(io, harness));

  return healthy && reports.every(Boolean) ? 0 : 1;
}

function locations(env: Environment) {
  return { state: configurationDirectory(env), registry: registryPath(env), native: nativeHookFiles(env) };
}

export interface ImportOptions {
  readonly harnesses: readonly Harness[];
  readonly apply: boolean;
  readonly acknowledgeRestart: boolean;
  readonly acknowledgeCodexReview: boolean;
}

/* Reasons a migration would leave hooks not running, checked before anything is written. */
async function preconditions(io: Io, selected: readonly Harness[], options: ImportOptions): Promise<readonly string[]> {
  const missing: string[] = [];
  if (!options.acknowledgeRestart) missing.push("pass --acknowledge-restart: reload or restart Claude Code sessions and close Codex sessions first, because a Claude session that has not reloaded loses the moved hooks and an open Codex session runs them twice");
  if (selected.includes("codex") && !options.acknowledgeCodexReview) missing.push("pass --acknowledge-codex-review: Codex approves the dispatcher once, not each hook, so later registry edits run without review");
  const uninstalled = await inOrder(selected, async (harness) => {
    if ((await installedPlugin(harness, io.env)) === undefined) return `${harness}: the plugin is not installed; run hookloom setup first`;

    return harness === "codex" && (await unapproved(io)).length > 0 ? `codex: the plugin's hooks are not all approved. ${APPROVAL_STEPS}` : undefined;
  });

  return [...missing, ...uninstalled.flatMap((reason) => reason ?? [])];
}

function codexInlineHooks(env: Environment): boolean {
  const config = join(dirname(nativeHookFiles(env).codex), "config.toml");

  return existsSync(config) && /^\s*\[\[hooks\./mu.test(readFileSync(config, "utf8"));
}

export async function importHooks(io: Io, options: ImportOptions): Promise<number> {
  const selected = chosen(io, options.harnesses);
  const { plans } = plan(locations(io.env), selected);
  for (const { harness, moved, staying } of plans) {
    const count = moved.reduce((total, { group }) => total + ("hooks" in group ? group.hooks.length : 1), 0);
    io.say(`${harness}: ${String(count)} hooks would move into the registry, ${String(staying.length)} stay in ${nativeHookFiles(io.env)[harness]}`);
    for (const entry of staying) io.say(`  stays: ${entry.event} ${entry.handler}: ${entry.reason}`);
  }
  if (selected.includes("codex") && codexInlineHooks(io.env)) io.say("codex: hooks written inline in config.toml are not imported and stay there");
  if (!options.apply) {
    io.say("Nothing was changed. Run again with --apply to migrate.");

    return 0;
  }
  const moving = plans.filter(({ moved }) => moved.length > 0).map(({ harness }) => harness);
  const missing = await preconditions(io, moving, options);
  if (missing.length > 0) {
    for (const reason of missing) io.say(reason);

    return 1;
  }
  const name = apply(locations(io.env), selected, io.now());
  io.say(name === undefined ? "There was nothing to move." : `Migrated. Undo with: hookloom rollback ${name}`);

  return 0;
}

/** Lists the example hooks, or adds or removes the named ones. */
export function manageExamples(io: Io, action: string | undefined, names: readonly string[]): number {
  if (action === undefined || action === "list") {
    for (const example of examples) io.say(`${example.name}: ${example.summary}${example.needs.length === 0 ? "" : ` Needs ${example.needs.join(" and ")}.`}`);

    return 0;
  }
  if (action !== "add" && action !== "remove") throw new Error(`unknown examples action ${action}; use list, add or remove`);
  if (names.length === 0) throw new Error(`name the examples to ${action}; hookloom examples lists them`);
  const chosenExamples = names.map((name) => {
    const example = examples.find((candidate) => candidate.name === name);
    if (example === undefined) throw new Error(`there is no example called ${name}; hookloom examples lists them`);

    return example;
  });
  const registry = registryPath(io.env);
  for (const example of chosenExamples) {
    if (action === "add") addExample(registry, example, process.platform === "win32");
    else removeExample(registry, example.name);
    io.say(`${action === "add" ? "added" : "removed"} ${example.name} ${action === "add" ? "to" : "from"} ${registry}`);
  }

  return 0;
}

export function rollbackImport(io: Io, name?: string): number {
  const result = rollback(locations(io.env), name);
  for (const { path, how } of result.files) io.say(`${path}: ${how === "merged" ? "kept later changes and undid the migration" : how}`);
  io.say(`Rolled back ${result.name}. Reload or restart open sessions.`);

  return 0;
}
