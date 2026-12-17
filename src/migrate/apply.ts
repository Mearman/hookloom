/**
 * Writes a migration with a backup taken first, and undoes it. The backup's record is complete before any file changes, so an interrupted migration can always be rolled back.
 */
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { z } from "zod";
import { isRecord } from "../dispatch/payload.ts";
import { type Harness, harnesses } from "../events.ts";
import { atomicWrite } from "../files.ts";
import { checkRegistry } from "../registry/check.ts";
import { parseRegistry } from "../registry/schema.ts";
import { withLock } from "../lock.ts";
import { ANTIGRAVITY_GROUP_EVENTS, type Plan, planImport } from "./plan.ts";

export interface Locations {
  /** The directory holding the lock and the backups. */
  readonly state: string;
  readonly registry: string;
  /** Each harness's native hook file. */
  readonly native: Readonly<Record<(typeof harnesses)[number], string>>;
}

export interface Migration {
  readonly plans: readonly (Plan & { readonly harness: (typeof harnesses)[number] })[];
}

const record = z.strictObject({
  rolledBack: z.boolean(),
  files: z.array(
    z.strictObject({
      path: z.string(),
      /** What the file held before, or `null` when it did not exist. */
      before: z.string().nullable(),
      afterHash: z.string(),
    }),
  ),
  moved: z.array(z.strictObject({ harness: z.enum(harnesses), event: z.string(), group: z.record(z.string(), z.unknown()) })),
});

type Backup = z.infer<typeof record>;

const REGISTRY_SCHEMA_URL = "https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/registry.schema.json";

export const emptyRegistry = `${JSON.stringify({ $schema: REGISTRY_SCHEMA_URL, hooks: {} }, null, 2)}\n`;

function read(path: string): string | null {
  return existsSync(path) ? readFileSync(path, "utf8") : null;
}

function hash(content: string | null): string {
  return content === null ? "" : createHash("sha256").update(content).digest("hex");
}

function document(path: string, content: string): Record<string, unknown> {
  const value: unknown = JSON.parse(content);
  if (!isRecord(value)) throw new TypeError(`${path} does not hold a JSON object`);

  return value;
}

function serialise(value: unknown): string {
  return `${JSON.stringify(value, null, 2)}\n`;
}

function nativeHooks(harness: Harness, path: string, content: string | null): Record<string, unknown> {
  if (content === null) return {};
  const parsed = document(path, content);
  if (harness === "antigravity") return parsed;
  const hooks = parsed["hooks"] ?? {};
  if (!isRecord(hooks)) throw new TypeError(`${path}: hooks is not an object`);

  return hooks;
}

/** What importing the selected harnesses' native hooks would do. Nothing is written. */
export function plan(locations: Locations, selected: readonly (typeof harnesses)[number][]): Migration {
  return { plans: selected.map((harness) => ({ harness, ...planImport(harness, nativeHooks(harness, locations.native[harness], read(locations.native[harness]))) })) };
}

/* A registry keeps its events either at the top level or under `hooks`. */
function eventsOf(registry: Record<string, unknown>): Record<string, unknown> {
  const hooks = registry["hooks"];

  return isRecord(hooks) ? hooks : registry;
}

function groupsOf(events: Record<string, unknown>, event: string): readonly unknown[] {
  const groups = events[event];

  return Array.isArray(groups) ? groups : [];
}

function withRegistry(registry: Record<string, unknown>, change: (events: Record<string, unknown>) => Record<string, unknown>): Record<string, unknown> {
  return isRecord(registry["hooks"]) ? { ...registry, hooks: change(registry["hooks"]) } : change(registry);
}

function addMissing(events: Record<string, unknown>, additions: readonly { event: string; group: unknown }[]): Record<string, unknown> {
  return additions.reduce<Record<string, unknown>>((accumulated, { event, group }) => {
    const groups = groupsOf(accumulated, event);

    return groups.some((existing) => isDeepStrictEqual(existing, group)) ? accumulated : { ...accumulated, [event]: [...groups, group] };
  }, events);
}

function backups(state: string): string {
  return join(state, "backups");
}

/**
 * Moves the planned handlers into the registry and out of the native files.
 * @returns the backup's name, or `undefined` when there is nothing to move.
 * @throws when the resulting registry could not run, or a file changes while the migration is being prepared.
 */
export function apply(locations: Locations, selected: readonly (typeof harnesses)[number][], now: Date): string | undefined {
  return withLock(join(locations.state, "lock"), () => {
    const registryBefore = read(locations.registry);
    const nativeBefore = new Map(selected.map((harness) => [harness, read(locations.native[harness])]));
    const { plans } = plan(locations, selected);
    const moved = plans.flatMap(({ harness, moved: groups }) => groups.map(({ event, group }) => ({ harness, event, group })));
    if (moved.length === 0) return undefined;

    const registry = document(locations.registry, registryBefore ?? emptyRegistry);
    const registryAfter = serialise(withRegistry(registry, (events) => addMissing(events, moved)));
    const problems = checkRegistry(parseRegistry(JSON.parse(registryAfter)));
    if (problems.length > 0) throw new Error(`the registry would not run: ${problems.map(({ event, message }) => `${event}: ${message}`).join("; ")}`);
    const changes = [
      { path: locations.registry, before: registryBefore, after: registryAfter },
      ...plans.flatMap(({ harness, moved: groups, remaining }) => {
        const path = locations.native[harness];
        const before = nativeBefore.get(harness) ?? null;

        return groups.length === 0 || before === null ? [] : [{ path, before, after: serialise(harness === "antigravity" ? remaining : { ...document(path, before), hooks: remaining }) }];
      }),
    ];

    const name = now.toISOString().replaceAll(":", "-");
    const directory = join(backups(locations.state), name);
    mkdirSync(directory, { recursive: true });
    const backup: Backup = { rolledBack: false, files: changes.map(({ path, before, after }) => ({ path, before, afterHash: hash(after) })), moved };
    atomicWrite(join(directory, "backup.json"), serialise(backup));
    for (const { path, before } of changes) {
      if (read(path) !== before) throw new Error(`${path} changed while the migration was being prepared; run it again`);
    }
    /* The registry is written first, so no hook is ever missing from both places. */
    for (const { path, after } of changes) atomicWrite(path, after);

    return name;
  });
}

function latest(state: string): string | undefined {
  if (!existsSync(backups(state))) return undefined;

  return readdirSync(backups(state))
    .toSorted()
    .toReversed()
    .find((name) => !load(state, name).rolledBack);
}

function load(state: string, name: string): Backup {
  return record.parse(JSON.parse(readFileSync(join(backups(state), name, "backup.json"), "utf8")));
}

export interface Restored {
  readonly path: string;
  /** `restored` when the file is again exactly as before; `merged` when later changes were kept and only the migration undone. */
  readonly how: "restored" | "merged" | "untouched";
}

function withAntigravityReturning(parsed: Record<string, unknown>, returning: readonly { event: string; group: Record<string, unknown> }[]): Record<string, unknown> {
  const key = "hookloom-restored";
  const existing = parsed[key];
  const base: Record<string, unknown> = isRecord(existing) ? existing : {};
  const items = returning.flatMap(({ event, group }) => {
    if (ANTIGRAVITY_GROUP_EVENTS.has(event)) return [{ event, group }];
    const handlers = group["hooks"];

    return Array.isArray(handlers) ? handlers.flatMap((item) => (isRecord(item) ? [{ event, group: item }] : [])) : [];
  });

  return { ...parsed, [key]: addMissing(base, items) };
}

/**
 * Undoes a migration, by default the latest one not yet undone. A file nobody has changed since gets its previous bytes back; a changed file keeps its changes, with the moved hooks returned to the native file and removed from the registry.
 * @throws when there is no migration to undo.
 */
export function rollback(locations: Locations, requested?: string): { readonly name: string; readonly files: readonly Restored[] } {
  return withLock(join(locations.state, "lock"), () => {
    const name = requested ?? latest(locations.state);
    if (name === undefined) throw new Error("there is no migration to roll back");
    const backup = load(locations.state, name);
    if (backup.rolledBack) throw new Error(`${name} has already been rolled back`);
    const files = backup.files.map(({ path, before, afterHash }): Restored => {
      const current = read(path);
      if (current === before) return { path, how: "untouched" };
      if (hash(current) === afterHash || current === null) {
        if (before === null) rmSync(path, { force: true });
        else atomicWrite(path, before);

        return { path, how: "restored" };
      }
      const parsed = document(path, current);
      if (path === locations.registry) {
        const without = (events: Record<string, unknown>): Record<string, unknown> =>
          Object.fromEntries(Object.entries(events).map(([event, groups]) => [event, Array.isArray(groups) ? groups.filter((group) => !backup.moved.some((entry) => entry.event === event && isDeepStrictEqual(entry.group, group))) : groups]));
        atomicWrite(path, serialise(withRegistry(parsed, without)));
      } else {
        const harness = harnesses.find((candidate) => locations.native[candidate] === path);
        const returning = backup.moved.filter((entry) => entry.harness === harness).map(({ event, group }) => ({ event, group: Object.fromEntries(Object.entries(group).filter(([key]) => key !== "harnesses")) }));
        if (harness === "antigravity") atomicWrite(path, serialise(withAntigravityReturning(parsed, returning)));
        else atomicWrite(path, serialise({ ...parsed, hooks: addMissing(eventsOf({ hooks: nativeHooks(harness ?? "claude", path, current) }), returning) }));
      }

      return { path, how: "merged" };
    });
    atomicWrite(join(backups(locations.state), name, "backup.json"), serialise({ ...backup, rolledBack: true }));

    return { name, files };
  });
}
