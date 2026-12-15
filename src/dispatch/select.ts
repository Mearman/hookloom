/**
 * Chooses the registry handlers one occurrence of an event runs, and the input each receives.
 */
import { type EventContract, type Harness, eventContract } from "../events.ts";
import { matchesEverything, matchesMatcher } from "../matcher.ts";
import { type Group, type Handler, type Registry, handlersOf } from "../registry/schema.ts";
import { type Payload, namedField, nestedStringField, stringField, toolInput } from "./payload.ts";
import { type Directories, parsePermissionRule, permissionRuleMatches } from "./permission-rule.ts";

export interface Selection {
  readonly group: Group;
  readonly handler: Handler;
  /** The input the handler reads: the harness's own, unless the call is presented in another tool's shape. */
  readonly input: Payload;
  /** Whether the handler may deny or ask but its permission to proceed and its rewritten input are ignored. */
  readonly restricted: boolean;
}

/* The names Codex accepts in a matcher besides the one its payload reports: `codex-rs/core/src/tools/hook_names.rs`. */
const CODEX_ALIASES: ReadonlyMap<string, readonly string[]> = new Map([
  ["apply_patch", ["Write", "Edit"]],
  ["spawn_agent", ["Agent"]],
]);
const MONITOR_EVENTS: ReadonlySet<string> = new Set(["PreToolUse", "PermissionRequest"]);
const MODEL_EVENTS: ReadonlySet<string> = new Set(["PreModelSwitch", "PostModelSwitch"]);

/** One occurrence of an event, as a harness reported it. */
export interface Occurrence {
  readonly harness: Harness;
  readonly event: string;
  readonly payload: Payload;
  readonly directories: Directories;
}

interface Context extends Occurrence {
  readonly contract: EventContract;
  /** The payload presented as a Bash call, when the occurrence is a Monitor command. */
  readonly asBash: Payload | undefined;
}

function matchValues({ harness, event }: Context, field: string, payload: Payload): readonly string[] {
  const value = nestedStringField(payload, field);
  if (value === undefined) throw new TypeError(`${event} has a matcher but its input has no ${field}`);
  /* Claude Code ignores a context-window suffix when it compares a model. */
  const compared = MODEL_EVENTS.has(event) ? value.replace(/\[1m\]$/u, "") : value;

  return harness === "codex" && field === "tool_name" ? [compared, ...(CODEX_ALIASES.get(compared) ?? [])] : [compared];
}

function matcherSelects(context: Context, matcher: string, payload: Payload): boolean {
  const { harness, event, contract } = context;
  if (matchesEverything(matcher) || contract.matchField === undefined) return true;

  return matchesMatcher(harness, event, matcher, matchValues(context, contract.matchField, payload));
}

/** A shell command started by Claude Code's Monitor tool, presented as the Bash call a Bash matcher or rule expects; `undefined` for anything else. */
function monitorAsBash({ harness, event, payload }: Occurrence): Payload | undefined {
  if (harness !== "claude" || !MONITOR_EVENTS.has(event) || stringField(payload, "tool_name") !== "Monitor") return undefined;
  const { command, description } = toolInput(payload);
  if (typeof command !== "string") return undefined;

  return { ...payload, tool_name: "Bash", tool_input: { command, ...(description === undefined ? {} : { description }) } };
}

function whenSelects(handler: Handler, payload: Payload): boolean {
  return handler.when === undefined || new RegExp(handler.when.pattern, "u").test(namedField(payload, handler.when.field));
}

function selectHandler(context: Context, group: Group, handler: Handler, matched: boolean): Selection | undefined {
  const { contract, payload, asBash, directories } = context;
  /* A matcher that reaches a Monitor command only because it is a Bash matcher gives the handler a Bash call. */
  const input = matched ? payload : (asBash ?? payload);
  let restricted = !matched;
  if (handler.if !== undefined && contract.evaluatesIf) {
    const rule = parsePermissionRule(handler.if);
    if (rule === undefined) return undefined;
    if (rule.tool === "Bash" && asBash !== undefined) {
      if (!permissionRuleMatches(rule, asBash, directories)) return undefined;
      restricted = true;
    } else if ((rule.tool === "Monitor" && !matched) || !permissionRuleMatches(rule, input, directories)) {
      return undefined;
    }
  }

  return whenSelects(handler, input) ? { group, handler, input, restricted } : undefined;
}

/**
 * Every handler of the registry that applies to this occurrence, in registry order.
 * @throws TypeError when a group has a matcher and the input lacks the field it is compared with.
 */
export function selectHandlers(registry: Registry, occurrence: Occurrence): readonly Selection[] {
  const { harness, event, payload } = occurrence;
  const contract = eventContract(harness, event);
  if (contract === undefined) return [];
  const context: Context = { ...occurrence, contract, asBash: monitorAsBash(occurrence) };

  return (registry.events[event] ?? [])
    .filter((group) => group.harnesses.includes(harness))
    .flatMap((group) => {
      const matcher = group.matcher ?? "";
      const matched = matcherSelects(context, matcher, payload);
      if (!matched && (context.asBash === undefined || !matcherSelects(context, matcher, context.asBash))) return [];

      return handlersOf(group).flatMap((handler) => selectHandler(context, group, handler, matched) ?? []);
    });
}
