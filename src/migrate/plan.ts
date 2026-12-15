/**
 * Decides which native hooks the dispatcher can run exactly as the harness does, and which must stay where they are.
 */
import { type Harness, eventContract } from "../events.ts";
import { isRecord } from "../dispatch/payload.ts";
import { checkRegistry } from "../registry/check.ts";
import { type Group, parseRegistry } from "../registry/schema.ts";

export interface Moved {
  readonly event: string;
  readonly group: Group;
}

export interface Staying {
  readonly event: string;
  /** What the handler is, without its headers, arguments or any URL path, which may hold credentials. */
  readonly handler: string;
  readonly reason: string;
}

export interface Plan {
  readonly moved: readonly Moved[];
  readonly staying: readonly Staying[];
  /** The native hooks object with the moved handlers taken out. */
  readonly remaining: Readonly<Record<string, unknown>>;
}

const MODEL_EVENTS: ReadonlySet<string> = new Set(["PreModelSwitch", "PostModelSwitch"]);
export const ANTIGRAVITY_GROUP_EVENTS: ReadonlySet<string> = new Set(["PreToolUse", "PostToolUse"]);
const DESCRIPTION_LENGTH = 80;

export function describeHandler(handler: unknown): string {
  if (!isRecord(handler)) return "unreadable handler";
  const { type, command, url } = handler;
  if (typeof command === "string") return command.length > DESCRIPTION_LENGTH ? `${command.slice(0, DESCRIPTION_LENGTH)}...` : command;
  if (typeof url === "string") return URL.canParse(url) ? `${String(type)} hook to ${new URL(url).host}` : `${String(type)} hook`;

  return `${String(type)} hook`;
}

/* The reason the dispatcher could not stand in for the harness on this handler, or the registry group that will. */
function convert(harness: Harness, event: string, matcher: string | undefined, handler: unknown): Group | string {
  const contract = eventContract(harness, event);
  if (contract === undefined) return `hookloom does not know a ${harness} ${event} event`;
  if (!isRecord(handler)) return "the handler is not an object";
  const normalized = harness === "antigravity" && handler["type"] === undefined ? { type: "command", ...handler } : handler;
  if (normalized["type"] !== "command" && normalized["type"] !== "http") return "hookloom runs command and HTTP hooks only";
  if (normalized["asyncRewake"] === true) return "asyncRewake wakes the session later, which a dispatcher cannot do";
  /* A matcher is dropped where the harness ignores it. */
  const compared = contract.matchField === undefined || matcher === undefined || matcher === "" ? undefined : matcher;
  if (compared !== undefined && MODEL_EVENTS.has(event)) return "Claude Code compares a model matcher with a canonical name the hook input does not carry";
  const group = { harnesses: [harness], ...(compared === undefined ? {} : { matcher: compared }), hooks: [normalized] };
  let registry;
  try {
    registry = parseRegistry({ hooks: { [event]: [group] } });
  } catch {
    return `it has a field or value the registry cannot hold (fields: ${Object.keys(normalized).join(", ")})`;
  }
  const [problem] = checkRegistry(registry);
  const parsed = registry.events[event]?.[0];

  return problem?.message ?? parsed ?? "it could not be read";
}

interface NativeGroup {
  readonly matcher: string | undefined;
  readonly handlers: readonly unknown[];
  readonly raw: Record<string, unknown>;
}

function nativeGroup(value: unknown): NativeGroup | undefined {
  if (!isRecord(value)) return undefined;
  const { matcher, hooks, ...rest } = value;
  if (!Array.isArray(hooks) || Object.keys(rest).length > 0 || !(matcher === undefined || typeof matcher === "string")) return undefined;

  return { matcher, handlers: hooks, raw: value };
}

function planGroup(harness: Harness, event: string, value: unknown): { moved?: Moved; staying: readonly Staying[]; kept?: unknown } {
  const group = nativeGroup(value);
  if (group === undefined) return { staying: [{ event, handler: "matcher group", reason: "it has fields hookloom does not know" }], kept: value };
  const converted = group.handlers.map((handler) => ({ handler, outcome: convert(harness, event, group.matcher, handler) }));
  const staying = converted.flatMap(({ handler, outcome }) => (typeof outcome === "string" ? [{ event, handler: describeHandler(handler), reason: outcome }] : []));
  const accepted = converted.flatMap(({ outcome }) => (typeof outcome === "string" ? [] : [outcome]));
  const [first] = accepted;
  const rest = converted.filter(({ outcome }) => typeof outcome === "string").map(({ handler }) => handler);

  return {
    ...(first === undefined ? {} : { moved: { event, group: { ...first, hooks: accepted.flatMap((entry) => ("hooks" in entry ? entry.hooks : [])) } } }),
    staying,
    ...(rest.length === 0 ? {} : { kept: { ...group.raw, hooks: rest } }),
  };
}

function planAntigravityFlat(event: string, handlers: readonly unknown[]): { moved?: Moved; staying: readonly Staying[]; kept?: readonly unknown[] } {
  const converted = handlers.map((handler) => ({ handler, outcome: convert("antigravity", event, undefined, handler) }));
  const staying = converted.flatMap(({ handler, outcome }) => (typeof outcome === "string" ? [{ event, handler: describeHandler(handler), reason: outcome }] : []));
  const accepted = converted.flatMap(({ outcome }) => (typeof outcome === "string" ? [] : [outcome]));
  const [first] = accepted;
  const kept = converted.filter(({ outcome }) => typeof outcome === "string").map(({ handler }) => handler);

  return {
    ...(first === undefined ? {} : { moved: { event, group: { ...first, hooks: accepted.flatMap((entry) => ("hooks" in entry ? entry.hooks : [])) } } }),
    staying,
    ...(kept.length === 0 ? {} : { kept }),
  };
}

function planAntigravityHook(name: string, spec: unknown): { moved: readonly Moved[]; staying: readonly Staying[]; kept?: unknown } {
  if (!isRecord(spec)) return { moved: [], staying: [{ event: name, handler: "hook spec", reason: "it is not a JSON object" }], kept: spec };
  if (spec["enabled"] === false) return { moved: [], staying: [{ event: name, handler: "hook spec", reason: "the hook is disabled" }], kept: spec };
  const moved: Moved[] = [];
  const staying: Staying[] = [];
  const remainingEvents: Record<string, unknown> = {};
  for (const [event, value] of Object.entries(spec)) {
    if (event === "enabled") continue;
    if (!Array.isArray(value)) throw new TypeError(`antigravity ${name}.${event} is not a list`);
    if (ANTIGRAVITY_GROUP_EVENTS.has(event)) {
      const planned = value.map((entry: unknown) => planGroup("antigravity", event, entry));
      moved.push(...planned.flatMap((item) => item.moved ?? []));
      staying.push(...planned.flatMap((item) => item.staying));
      const keptGroups = planned.flatMap((item) => (item.kept === undefined ? [] : [item.kept]));
      if (keptGroups.length > 0) remainingEvents[event] = keptGroups;
    } else {
      const flat = planAntigravityFlat(event, value);
      if (flat.moved !== undefined) moved.push(flat.moved);
      staying.push(...flat.staying);
      if (flat.kept !== undefined) remainingEvents[event] = flat.kept;
    }
  }
  const kept = Object.keys(remainingEvents).length === 0 ? undefined : { ...(spec["enabled"] === true ? { enabled: true } : {}), ...remainingEvents };

  return { moved, staying, ...(kept === undefined ? {} : { kept }) };
}

/**
 * Plans the migration of one harness's native `hooks` object.
 * @throws TypeError when an event does not hold a list of matcher groups.
 */
export function planImport(harness: Harness, hooks: Readonly<Record<string, unknown>>): Plan {
  if (harness === "antigravity") {
    const named = Object.entries(hooks).map(([name, spec]) => ({ name, planned: planAntigravityHook(name, spec) }));

    return {
      moved: named.flatMap(({ planned }) => planned.moved),
      staying: named.flatMap(({ planned }) => planned.staying),
      remaining: Object.fromEntries(named.flatMap(({ name, planned }) => (planned.kept === undefined ? [] : [[name, planned.kept]]))),
    };
  }
  const events = Object.entries(hooks).map(([event, groups]) => {
    if (!Array.isArray(groups)) throw new TypeError(`${harness} ${event} is not a list of matcher groups`);

    return { event, planned: groups.map((group: unknown) => planGroup(harness, event, group)) };
  });

  return {
    moved: events.flatMap(({ planned }) => planned.flatMap(({ moved }) => moved ?? [])),
    staying: events.flatMap(({ planned }) => planned.flatMap(({ staying }) => staying)),
    remaining: Object.fromEntries(
      events.flatMap(({ event, planned }) => {
        const kept = planned.flatMap((group) => (group.kept === undefined ? [] : [group.kept]));

        return kept.length === 0 ? [] : [[event, kept]];
      }),
    ),
  };
}
