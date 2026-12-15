/**
 * The rules a registry must meet for a harness to be able to run it, beyond its shape.
 */
import { permissionRuleProblem } from "../dispatch/permission-rule.ts";
import { type EventContract, type Harness, eventContract, harnesses } from "../events.ts";
import { type Group, type Handler, type Registry, handlersOf } from "./schema.ts";

/* Fields whose behaviour the harness itself does not define, so a registry asking for them there would not be honoured. */
const UNSUPPORTED_FIELDS: Record<Harness, readonly string[]> = {
  claude: ["additionalContextLimit", "commandWindows"],
  codex: ["args", "asyncRewake", "if", "onFailure", "shell"],
  antigravity: ["additionalContextLimit", "args", "async", "asyncRewake", "commandWindows", "if", "onFailure", "shell"],
};

/* The deciding events whose advisory context repeat suppression exists for; the dispatcher never drops output that carries a decision. */
const ADVISORY_DECIDING_EVENTS: ReadonlySet<string> = new Set(["UserPromptSubmit", "PreInvocation"]);

export interface Problem {
  readonly harness: Harness;
  readonly event: string;
  readonly message: string;
}

function handlerProblems(harness: Harness, event: string, contract: EventContract, handler: Handler): string[] {
  const problems: string[] = [];
  const background = handler.type === "command" && (handler.async === true || handler.asyncRewake === true);
  const unsupported = UNSUPPORTED_FIELDS[harness].filter((field) => field in handler);
  if (unsupported.length > 0) problems.push(`${harness} does not support the handler fields ${unsupported.join(", ")}`);
  if (handler.type === "http" && harness !== "claude") problems.push("HTTP handlers are only supported by Claude Code");
  if (handler.type === "command" && handler.async === true && handler.asyncRewake === true) problems.push("async and asyncRewake cannot be combined");
  if (handler.if !== undefined) {
    if (!contract.evaluatesIf) problems.push(`${harness} ignores if on this event`);
    const problem = permissionRuleProblem(handler.if);
    if (problem !== undefined) problems.push(problem);
  }
  if (handler.timeout !== undefined && handler.timeout > contract.maxTimeoutSeconds) problems.push(`timeout ${String(handler.timeout)} exceeds the ${String(contract.maxTimeoutSeconds)} second limit a plugin hook has on this event`);
  if (handler.cache !== undefined) {
    if (contract.decides) problems.push("a deciding event cannot cache, because a silent hit would skip the decision");
    if (background) problems.push("a background handler has no result to cache");
  }
  if (handler.repeat !== undefined) {
    if (contract.decides && !ADVISORY_DECIDING_EVENTS.has(event)) problems.push("a deciding event cannot suppress repeats, because a dropped block would skip the decision");
    if (background) problems.push("a background handler has no output to suppress");
  }

  return problems;
}

function groupProblems(harness: Harness, event: string, entry: Group): string[] {
  const contract = eventContract(harness, event);
  if (contract === undefined) return [`${harness} has no ${event} event`];
  if (!contract.registeredByPlugin) return [`the plugin does not register ${event}; keep this hook in the native settings`];
  const problems: string[] = [];
  const matcher = entry.matcher ?? "";
  if (matcher !== "") {
    if (contract.matchField === undefined) problems.push(`${harness} does not support matchers on this event`);
    try {
      new RegExp(matcher);
    } catch {
      problems.push(`matcher ${JSON.stringify(matcher)} is not a valid regular expression`);
    }
  }

  return [...problems, ...handlersOf(entry).flatMap((handler) => handlerProblems(harness, event, contract, handler))];
}

/** Every reason the registry cannot run on the harnesses its groups select, or an empty list when it can. */
export function checkRegistry(registry: Registry, selected: readonly Harness[] = harnesses): readonly Problem[] {
  return Object.entries(registry.events).flatMap(([event, entries]) =>
    entries.flatMap((entry) =>
      entry.harnesses
        .filter((harness) => selected.includes(harness))
        .flatMap((harness) => groupProblems(harness, event, entry).map((message) => ({ harness, event, message }))),
    ),
  );
}
