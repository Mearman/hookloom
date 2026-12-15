/**
 * Applies each handler's failure policy and folds their results into the one response a harness reads from a hook.
 */
import { type Harness, eventContract } from "../events.ts";
import { isRecord } from "./payload.ts";
import { BLOCKING_CODE, type Result } from "./result.ts";

export interface Outcome {
  readonly result: Result;
  readonly onFailure?: "block" | "continue" | undefined;
  /** Whether the handler runs unattended, where no failure policy applies. */
  readonly background: boolean;
  /** Whether its permission to proceed and its rewritten input are ignored. */
  readonly restricted: boolean;
}

export interface Response {
  readonly code: number;
  readonly stdout: string;
  readonly stderr: string;
}

type Json = Record<string, unknown>;

/* Exit 2 on these events keeps Claude working, which a hook that cannot run gives it no way to satisfy, so a failure policy has no effect on them. */
const POLICY_EXEMPT: ReadonlySet<string> = new Set(["Stop", "SubagentStop", "TaskCompleted", "TeammateIdle"]);
/* The events on which Claude Code adds a hook's plain standard output to the conversation or to its instructions. */
const PLAIN_TEXT_EVENTS: ReadonlySet<string> = new Set(["SessionStart", "Setup", "UserPromptSubmit", "UserPromptExpansion", "SubagentStart", "PreCompact"]);
/* Where several hooks decide, the strictest decision wins: each list runs from the weakest to the strictest. */
const PERMISSION_ORDER: readonly unknown[] = ["allow", "ask", "defer", "deny"];
const BEHAVIOUR_ORDER: readonly unknown[] = ["allow", "deny"];

function parseObject(text: string): Json | undefined {
  try {
    const value: unknown = JSON.parse(text);

    return isRecord(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

/* A response beginning like JSON that does not parse is invalid output, which is a failure; other text is plain output. */
function invalidJson(text: string): boolean {
  return text.startsWith("{") && parseObject(text) === undefined;
}

function applyPolicy(event: string, outcome: Outcome): Result {
  const { result, onFailure } = outcome;
  const failure = result.failed || (result.code !== 0 && result.code !== BLOCKING_CODE) || (result.code === 0 && invalidJson(result.stdout.trim()));
  /* Claude Code blocks a model switch whose hook does not answer in time. */
  if (result.timedOut && event === "PreModelSwitch") return { ...result, code: BLOCKING_CODE };
  if (!failure || outcome.background || onFailure === undefined) return result;
  if (onFailure === "continue") return { ...result, code: 0, stdout: "" };
  if (POLICY_EXEMPT.has(event)) return result;
  const message = result.stderr.trim() === "" ? `${event} handler failed and is configured to block.\n` : result.stderr;
  if (event === "PermissionRequest") {
    const denial = { hookSpecificOutput: { hookEventName: event, decision: { behavior: "deny", message: message.trim() } } };

    return { ...result, code: 0, stdout: JSON.stringify(denial), stderr: "" };
  }

  return { ...result, code: BLOCKING_CODE, stdout: "", stderr: message };
}

function specific(output: Json): Json {
  const value = output["hookSpecificOutput"];

  return isRecord(value) ? value : {};
}

function without(object: Json, ...keys: readonly string[]): Json {
  return Object.fromEntries(Object.entries(object).filter(([key]) => !keys.includes(key)));
}

function restrict(output: Json): Json {
  const inner = specific(output);
  if (Object.keys(inner).length === 0) return output;
  const kept = without(inner, "updatedInput");

  return { ...output, hookSpecificOutput: kept["permissionDecision"] === "allow" ? without(kept, "permissionDecision", "permissionDecisionReason") : kept };
}

/* Reasons belong to a decision, so only those given for the winning one survive. */
function dropOverruled(outputs: readonly Json[]): readonly Json[] {
  const permission = Math.max(...outputs.map((output) => PERMISSION_ORDER.indexOf(specific(output)["permissionDecision"])));
  const blocked = outputs.some((output) => output["decision"] === "block");

  return outputs.map((output) => {
    const inner = specific(output);
    const rank = PERMISSION_ORDER.indexOf(inner["permissionDecision"]);
    const ruled = rank >= 0 && rank < permission ? { ...output, hookSpecificOutput: without(inner, "permissionDecision", "permissionDecisionReason") } : output;

    return blocked && ruled["decision"] !== undefined && ruled["decision"] !== "block" ? without(ruled, "decision", "reason") : ruled;
  });
}

function strictest(order: readonly unknown[], left: unknown, right: unknown): unknown {
  return order.indexOf(right) > order.indexOf(left) ? right : left;
}

function isList(value: unknown): value is readonly unknown[] {
  return Array.isArray(value);
}

function merge(left: unknown, right: unknown, key: string): unknown {
  /* A rewritten input replaces the whole input, so two cannot be mixed: the later handler's stands. */
  if (key === "updatedInput") return right;
  if (key === "behavior") return strictest(BEHAVIOUR_ORDER, left, right);
  if (key === "permissionDecision") return strictest(PERMISSION_ORDER, left, right);
  if (key === "continue") return left !== false && right !== false;
  if (isRecord(left) && isRecord(right)) return mergeObjects(left, right);
  if (isList(left) && isList(right)) return [...left, ...right];
  if (key !== "decision" && key !== "hookEventName" && typeof left === "string" && typeof right === "string") return left === right ? left : `${left}\n${right}`;

  return right;
}

function mergeObjects(left: Json, right: Json): Json {
  const merged: Json = { ...left };
  for (const [key, value] of Object.entries(right)) merged[key] = key in merged ? merge(merged[key], value, key) : value;

  return merged;
}

function withText(event: string, combined: Json, text: string): Json {
  if (!PLAIN_TEXT_EVENTS.has(event)) return combined;
  const inner = specific(combined);
  const prior = inner["additionalContext"];

  return { ...combined, hookSpecificOutput: { ...inner, hookEventName: event, additionalContext: typeof prior === "string" ? `${prior}\n${text}` : text } };
}

function structured(event: string, harness: Harness, successful: readonly (Outcome & { readonly result: Result })[]): string {
  const outputs: Json[] = [];
  const plain: string[] = [];
  for (const outcome of successful) {
    const text = outcome.result.stdout.trim();
    if (text === "") continue;
    const object = parseObject(text);
    if (object === undefined) plain.push(text);
    else outputs.push(outcome.restricted ? restrict(object) : object);
  }
  const [first, ...rest] = dropOverruled(outputs);
  if (first === undefined) return plain.length === 0 ? "" : `${plain.join("\n")}\n`;
  const combined = rest.reduce((accumulated, output) => mergeObjects(accumulated, output), first);
  const contract = eventContract(harness, event);

  return `${JSON.stringify(plain.length > 0 && contract !== undefined ? withText(event, combined, plain.join("\n")) : combined)}\n`;
}

/* Where several Antigravity handlers decide, the strictest value wins: each list runs from weakest to strictest. */
const ANTIGRAVITY_PRE_TOOL_ORDER: readonly string[] = ["allow", "ask", "force_ask", "deny"];
const ANTIGRAVITY_PRE_INVOCATION_ORDER: readonly string[] = ["", "terminate"];
const ANTIGRAVITY_POST_INVOCATION_ORDER: readonly string[] = ["", "force_continue", "terminate"];

function joinUniqueReasons(reasons: readonly string[]): string | undefined {
  const unique = [...new Set(reasons.map((reason) => reason.trim()).filter((reason) => reason !== ""))];

  return unique.length === 0 ? undefined : unique.join("\n");
}

function normalizeAntigravityPreToolUse(output: Json): {
  readonly decision: string | undefined;
  readonly reason: string | undefined;
  readonly permissionOverrides: readonly string[];
  readonly overwrite: Json | undefined;
} {
  const rawDecision = typeof output["decision"] === "string" && ANTIGRAVITY_PRE_TOOL_ORDER.includes(output["decision"]) ? output["decision"] : undefined;
  const legacyDeny = rawDecision === undefined && (output["allowTool"] === false || (typeof output["denyReason"] === "string" && output["allowTool"] !== true));
  const decision = legacyDeny ? "deny" : rawDecision;
  const rawReason = typeof output["reason"] === "string" ? output["reason"] : legacyDeny && typeof output["denyReason"] === "string" ? output["denyReason"] : undefined;
  const permissionOverrides = Array.isArray(output["permissionOverrides"]) ? output["permissionOverrides"].filter((item): item is string => typeof item === "string") : [];
  const overwrite = isRecord(output["overwrite"]) ? output["overwrite"] : undefined;

  return { decision, reason: rawReason, permissionOverrides, overwrite };
}

function mergeAntigravityPreToolUse(outputs: readonly Json[]): Json | undefined {
  const normalized = outputs.map(normalizeAntigravityPreToolUse);
  const ranks = normalized.map((entry) => (entry.decision === undefined ? -1 : ANTIGRAVITY_PRE_TOOL_ORDER.indexOf(entry.decision)));
  const maxRank = Math.max(-1, ...ranks);
  const decision = maxRank >= 0 ? ANTIGRAVITY_PRE_TOOL_ORDER[maxRank] : undefined;
  const reason = joinUniqueReasons(normalized.filter((entry, index) => (maxRank >= 0 ? ranks[index] === maxRank : true)).flatMap((entry) => (entry.reason === undefined ? [] : [entry.reason])));
  const permissionOverrides = [...new Set(normalized.flatMap((entry) => entry.permissionOverrides))];
  const overwrite: Json = normalized.reduce<Json>((accumulated, entry) => (entry.overwrite === undefined ? accumulated : { ...accumulated, ...entry.overwrite }), {});
  const merged: Json = {
    ...(decision === undefined ? {} : { decision }),
    ...(reason === undefined ? {} : { reason }),
    ...(permissionOverrides.length === 0 ? {} : { permissionOverrides }),
    ...(Object.keys(overwrite).length === 0 ? {} : { overwrite }),
  };

  return Object.keys(merged).length === 0 ? undefined : merged;
}

function mergeAntigravityPostToolUse(outputs: readonly Json[]): Json | undefined {
  const winner = outputs.findLast((output) => typeof output["overwriteResult"] === "string");

  return winner === undefined ? undefined : { overwriteResult: winner["overwriteResult"] };
}

function collectInjectSteps(outputs: readonly Json[]): readonly Json[] {
  return outputs.flatMap((output) => (Array.isArray(output["injectSteps"]) ? output["injectSteps"].filter(isRecord) : []));
}

function mergeAntigravityInvocation(outputs: readonly Json[], order: readonly string[]): Json | undefined {
  const injectSteps = collectInjectSteps(outputs);
  const maxRank = Math.max(
    0,
    ...outputs.map((output) => (typeof output["terminationBehavior"] === "string" ? order.indexOf(output["terminationBehavior"]) : 0)),
  );
  const terminationBehavior = order[maxRank] ?? "";
  const merged: Json = {
    ...(injectSteps.length === 0 ? {} : { injectSteps }),
    ...(terminationBehavior === "" ? {} : { terminationBehavior }),
  };

  return Object.keys(merged).length === 0 ? undefined : merged;
}

function mergeAntigravityStop(outputs: readonly Json[]): Json | undefined {
  const continuing = outputs.filter((output) => output["decision"] === "continue");
  if (continuing.length > 0) {
    const reason = joinUniqueReasons(continuing.flatMap((output) => (typeof output["reason"] === "string" ? [output["reason"]] : [])));

    return { decision: "continue", ...(reason === undefined ? {} : { reason }) };
  }
  const decided = outputs.findLast((output) => typeof output["decision"] === "string");
  if (decided === undefined) return undefined;
  const reason = typeof decided["reason"] === "string" && decided["reason"].trim() !== "" ? decided["reason"] : undefined;

  return { decision: decided["decision"], ...(reason === undefined ? {} : { reason }) };
}

function mergeAntigravityEvent(event: string, outputs: readonly Json[]): Json | undefined {
  if (event === "PreToolUse") return mergeAntigravityPreToolUse(outputs);
  if (event === "PostToolUse") return mergeAntigravityPostToolUse(outputs);
  if (event === "SessionStart") {
    const injectSteps = collectInjectSteps(outputs);

    return injectSteps.length === 0 ? undefined : { injectSteps };
  }
  if (event === "PreInvocation") return mergeAntigravityInvocation(outputs, ANTIGRAVITY_PRE_INVOCATION_ORDER);
  if (event === "PostInvocation") return mergeAntigravityInvocation(outputs, ANTIGRAVITY_POST_INVOCATION_ORDER);
  if (event === "Stop") return mergeAntigravityStop(outputs);

  return undefined;
}

function combineAntigravity(event: string, settled: readonly (Outcome & { readonly result: Result })[]): Response {
  const outputs = settled.filter(({ result }) => result.code === 0).flatMap(({ result }) => {
    const object = parseObject(result.stdout.trim());

    return object === undefined ? [] : [object];
  });
  const stderr = settled.map(({ result }) => result.stderr).join("");
  const merged = mergeAntigravityEvent(event, outputs);
  if (merged !== undefined) return { code: 0, stdout: `${JSON.stringify(merged)}\n`, stderr };

  return { code: settled.find(({ result }) => result.code !== 0)?.result.code ?? 0, stdout: "", stderr };
}

/**
 * The response for an event. A block (exit 2) wins over everything but a request to stop altogether; a handler that merely failed never discards another's decision.
 */
export function combine(harness: Harness, event: string, outcomes: readonly Outcome[]): Response {
  const settled = outcomes.map((outcome) => ({ ...outcome, result: applyPolicy(event, outcome) }));
  if (harness === "antigravity") return combineAntigravity(event, settled);
  const successful = settled.filter(({ result }) => result.code === 0);
  const blocking = settled.filter(({ result }) => result.code === BLOCKING_CODE);
  const stdout = structured(event, harness, successful);
  const stderr = settled.map(({ result }) => result.stderr).join("");
  const stops = parseObject(stdout)?.["continue"] === false;
  if (blocking.length > 0 && !stops) return { code: BLOCKING_CODE, stdout: "", stderr: blocking.map(({ result }) => result.stderr).join("") };
  if (stdout !== "") return { code: 0, stdout, stderr };

  return { code: settled.find(({ result }) => result.code !== 0 && result.code !== BLOCKING_CODE)?.result.code ?? 0, stdout, stderr };
}
