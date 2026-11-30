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

/**
 * The response for an event. A block (exit 2) wins over everything but a request to stop altogether; a handler that merely failed never discards another's decision.
 */
export function combine(harness: Harness, event: string, outcomes: readonly Outcome[]): Response {
  const settled = outcomes.map((outcome) => ({ ...outcome, result: applyPolicy(event, outcome) }));
  const successful = settled.filter(({ result }) => result.code === 0);
  const blocking = settled.filter(({ result }) => result.code === BLOCKING_CODE);
  const stdout = structured(event, harness, successful);
  const stderr = settled.map(({ result }) => result.stderr).join("");
  const stops = parseObject(stdout)?.["continue"] === false;
  if (blocking.length > 0 && !stops) return { code: BLOCKING_CODE, stdout: "", stderr: blocking.map(({ result }) => result.stderr).join("") };
  if (stdout !== "") return { code: 0, stdout, stderr };

  return { code: settled.find(({ result }) => result.code !== 0 && result.code !== BLOCKING_CODE)?.result.code ?? 0, stdout, stderr };
}
