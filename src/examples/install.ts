/**
 * Adds an example hook to a registry, or takes it out. The groups written name the installed package through a placeholder, so they keep working across updates.
 */
import { existsSync, readFileSync } from "node:fs";
import { isRecord } from "../dispatch/payload.ts";
import { atomicWrite } from "../files.ts";
import { emptyRegistry } from "../migrate/apply.ts";
import { checkRegistry } from "../registry/check.ts";
import { parseRegistry } from "../registry/schema.ts";
import type { Example, Registration } from "./catalogue.ts";

/* On Windows a harness may run the command in PowerShell, which has to be told to pass the hook's status on; Node is on every application's PATH there. */
function command(name: string, harness: string, windows: boolean): string {
  const script = `"\${HOOKLOOM_ROOT}/dist/examples/${name}.mjs" ${harness}`;

  return windows ? `node ${script} ; exit $LASTEXITCODE` : `"\${HOOKLOOM_NODE}" ${script}`;
}

function groupsFor(name: string, registration: Registration, windows: boolean): readonly Record<string, unknown>[] {
  const { harnesses, matcher, commandPattern, timeout } = registration;

  return harnesses.map((harness) => ({
    harnesses: [harness],
    ...(matcher === undefined ? {} : { matcher }),
    hooks: [{ type: "command", command: command(name, harness, windows), timeout, ...(commandPattern === undefined ? {} : { when: { field: "command", pattern: commandPattern } }) }],
  }));
}

function runs(group: unknown, name: string): boolean {
  const hooks: unknown = isRecord(group) ? group["hooks"] : undefined;

  return Array.isArray(hooks) && hooks.some((hook) => isRecord(hook) && typeof hook["command"] === "string" && hook["command"].includes(`/dist/examples/${name}.mjs"`));
}

function without(events: Readonly<Record<string, unknown>>, name: string): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(events).flatMap(([event, groups]) => {
      if (!Array.isArray(groups)) return [[event, groups]];
      const kept = groups.filter((group: unknown) => !runs(group, name));

      return kept.length === 0 ? [] : [[event, kept]];
    }),
  );
}

function listed(value: unknown): readonly unknown[] {
  return Array.isArray(value) ? value : [];
}

function rewrite(path: string, change: (events: Record<string, unknown>) => Record<string, unknown>): void {
  const content = existsSync(path) ? readFileSync(path, "utf8") : emptyRegistry;
  const registry: unknown = JSON.parse(content);
  if (!isRecord(registry)) throw new TypeError(`${path} does not hold a JSON object`);
  const hooks = registry["hooks"];
  /* A registry keeps its events either under `hooks` or at the top level. */
  const next = isRecord(hooks) ? { ...registry, hooks: change(hooks) } : change(registry);
  const problems = checkRegistry(parseRegistry(next));
  if (problems.length > 0) throw new Error(`the registry would not run: ${problems.map(({ event, message }) => `${event}: ${message}`).join("; ")}`);
  atomicWrite(path, `${JSON.stringify(next, null, 2)}\n`);
}

/** Writes an example's groups into the registry, replacing any it wrote before. */
export function addExample(path: string, example: Example, windows: boolean): void {
  rewrite(path, (events) =>
    example.registrations.reduce<Record<string, unknown>>(
      (accumulated, registration) => ({ ...accumulated, [registration.event]: [...listed(accumulated[registration.event]), ...groupsFor(example.name, registration, windows)] }),
      without(events, example.name),
    ),
  );
}

export function removeExample(path: string, name: string): void {
  rewrite(path, (events) => without(events, name));
}
