/**
 * The shape of a registry document, defined once: the types, the runtime validator and the published JSON Schema all come from these definitions. Rules that depend on the harness or the event are in `check.ts`.
 */
import { z } from "zod";
import { eventNames, harnesses } from "../events.ts";

const environment = z.record(z.string().regex(/^[A-Za-z_][A-Za-z0-9_]*$/u), z.string().regex(/^[^\0]*$/u));

const positive = z.number().positive();

const regularExpression = z.string().refine((pattern) => {
  try {
    new RegExp(pattern);

    return true;
  } catch {
    return false;
  }
}, "is not a valid regular expression");

const common = {
  timeout: positive.optional(),
  statusMessage: z.string().optional(),
  if: z.string().optional(),
  onFailure: z.enum(["block", "continue"]).optional(),
  env: environment.optional(),
  /** Run the handler only when the named payload field matches, so an event it would ignore starts no process. */
  when: z.strictObject({ field: z.string(), pattern: regularExpression }).optional(),
  /** Reuse a successful result for `ttl` seconds per distinct value of the `key` payload fields, while the files `inputs` matches are unchanged. A hit is silent unless `replay` is set. */
  cache: z.strictObject({ ttl: positive, key: z.array(z.string()).optional(), inputs: z.array(z.string()).optional(), replay: z.boolean().optional() }).optional(),
  /** Drop output identical to what the handler last emitted to the session within the window; `ignore_digits` treats texts differing only in numbers as identical. */
  repeat: z.strictObject({ window_seconds: positive, ignore_digits: z.boolean().optional() }).optional(),
};

const commandHandler = z.strictObject({
  type: z.literal("command"),
  command: z.string().min(1),
  args: z.array(z.string()).optional(),
  commandWindows: z.string().min(1).optional(),
  shell: z.enum(["bash", "powershell"]).optional(),
  async: z.boolean().optional(),
  asyncRewake: z.boolean().optional(),
  additionalContextLimit: z.int().min(0).optional(),
  ...common,
});

const httpHandler = z.strictObject({
  type: z.literal("http"),
  url: z.url({ protocol: /^https?$/u }),
  headers: z.record(z.string(), z.string()).optional(),
  allowedEnvVars: z.array(z.string()).refine((names) => new Set(names).size === names.length, "repeats a name").optional(),
  ...common,
});

const handler = z.discriminatedUnion("type", [commandHandler, httpHandler]);

const selection = {
  harnesses: z
    .array(z.enum(harnesses))
    .min(1)
    .refine((names) => new Set(names).size === names.length, "repeats a harness"),
  matcher: z.string().optional(),
  env: environment.optional(),
};

const group = z.union([
  z.strictObject({ ...selection, hooks: z.array(handler).min(1) }),
  /* Shorthand for one command handler. */
  z.strictObject({ ...selection, command: z.string().min(1), timeout: positive.optional() }),
]);

const groups = z.array(group).optional();

const events = Object.fromEntries([...new Set(harnesses.flatMap((harness) => eventNames(harness)))].map((event) => [event, groups]));

const schemaPointer = { $schema: z.string().optional() };

/** A registry written with its events at the top level or under `hooks`. */
export const registryDocument = z.union([
  z.strictObject({ ...schemaPointer, config: z.strictObject({ env: environment.optional() }).optional(), hooks: z.strictObject(events) }),
  z.strictObject({ ...schemaPointer, env: environment.optional(), ...events }),
]);

export type Handler = z.infer<typeof handler>;
export type Group = z.infer<typeof group>;

export interface Registry {
  /** Matcher groups by event name. */
  readonly events: Readonly<Record<string, readonly Group[]>>;
  /** Environment every handler receives; a group's and a handler's own values override it. */
  readonly env: Readonly<Record<string, string>>;
}

const eventGroups = z.record(z.string(), z.array(group));

/**
 * Validates a parsed registry document and returns its events and shared environment.
 * @throws z.ZodError when the document does not match the schema.
 */
export function parseRegistry(value: unknown): Registry {
  const document = registryDocument.parse(value);
  if ("hooks" in document) return { events: eventGroups.parse(document.hooks), env: document.config?.env ?? {} };
  const entries = Object.entries(document).filter(([key]) => key !== "$schema" && key !== "env");

  return { events: eventGroups.parse(Object.fromEntries(entries)), env: environment.parse(document.env ?? {}) };
}

/** The handlers of a group, with the single-command shorthand written out. */
export function handlersOf(entry: Group): readonly Handler[] {
  if ("hooks" in entry) return entry.hooks;

  return [{ type: "command", command: entry.command, ...(entry.timeout === undefined ? {} : { timeout: entry.timeout }) }];
}
