/**
 * Keeps hooks from saying the same thing again: a handler's `repeat` window, and a Stop block that repeats with no work done since.
 */
import { closeSync, existsSync, fstatSync, openSync, readSync, rmSync } from "node:fs";
import { join } from "node:path";
import type { Harness } from "../events.ts";
import type { Handler } from "../registry/schema.ts";
import { type Payload, isRecord, stringField } from "./payload.ts";
import { withoutHarnessMessages } from "./prompt-text.ts";
import type { Response } from "./combine.ts";
import { BLOCKING_CODE, type Result, silent } from "./result.ts";
import { digest, readRecord, removeOlderThan, sessionKey, writeRecord } from "./state.ts";

const MILLISECONDS_PER_SECOND = 1000;
/* A record untouched for this long belongs to a session that has ended. */
const RECORD_MAX_AGE_MILLISECONDS = 172_800_000;
/* How much of a transcript's end is read to find the latest tool call: a tool call is always recent when a Stop is judged. */
const TRANSCRIPT_TAIL_BYTES = 400_000;
const STOP_EVENTS: ReadonlySet<string> = new Set(["Stop", "SubagentStop"]);

function save(path: string, directory: string, record: Readonly<Record<string, unknown>>): void {
  const fresh = !existsSync(path);
  writeRecord(path, record);
  if (fresh) removeOlderThan(directory, RECORD_MAX_AGE_MILLISECONDS);
}

function parsed(text: string): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(text);

    return isRecord(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

/* A block, a denial or a request to stop: output of this kind is never suppressed. */
function carriesDecision(text: string): boolean {
  const value = parsed(text);
  if (value === undefined) return false;
  const inner = value["hookSpecificOutput"];
  const termination = value["terminationBehavior"];

  return "decision" in value || value["continue"] === false || termination === "terminate" || termination === "force_continue" || (isRecord(inner) && ("permissionDecision" in inner || "decision" in inner));
}

export interface RepeatContext {
  readonly directory: string;
  readonly harness: Harness;
  readonly event: string;
  readonly payload: Payload;
}

/** Drops a successful handler's output when it emitted the same text to this session within its window, which runs from the last emission. */
export function suppressRepeat(handler: Handler, context: RepeatContext, result: Result): Result {
  const { repeat } = handler;
  const session = sessionKey(context.payload);
  if (repeat === undefined || session === undefined || result.code !== 0 || result.stdout.trim() === "" || carriesDecision(result.stdout)) return result;
  const text = repeat.ignore_digits === true ? result.stdout.replaceAll(/\d+(?:[.,:]\d+)*/gu, "#") : result.stdout;
  const target = handler.type === "command" ? [handler.command, handler.args] : [handler.url];
  const path = join(context.directory, `${digest(["repeat", context.harness, context.event, target, session])}.json`);
  const previous = readRecord(path);
  const emitted = previous?.["at"];
  const hash = digest(text);
  if (previous?.["digest"] === hash && typeof emitted === "number" && Date.now() - emitted < repeat.window_seconds * MILLISECONDS_PER_SECOND) return silent;
  save(path, context.directory, { digest: hash, at: Date.now() });

  return result;
}

function stopPath(directory: string, session: string): string {
  return join(directory, `${digest(["stop", session])}.json`);
}

/** A prompt from the user starts a new stretch of work, so the last Stop block is forgotten. Prompts the harness or another agent wrote keep it. */
export function notePrompt(directory: string, event: string, payload: Payload): void {
  const session = sessionKey(payload);
  if (session === undefined) return;
  const isAntigravityPrompt = event === "PreInvocation" && payload["invocationNum"] === 0;
  if (event !== "UserPromptSubmit" && !isAntigravityPrompt) return;
  const prompt = isAntigravityPrompt ? stringField(payload, "lastUserInput") : stringField(payload, "prompt");
  if (prompt === undefined || withoutHarnessMessages(prompt) === "") return;
  rmSync(stopPath(directory, session), { force: true });
}

function isList(value: unknown): value is readonly unknown[] {
  return Array.isArray(value);
}

/* The id of the most recent tool call near the end of a transcript, or `null` when that stretch has none. */
function latestToolCall(transcript: string): string | null {
  const descriptor = openSync(transcript, "r");
  try {
    const { size } = fstatSync(descriptor);
    const length = Math.min(size, TRANSCRIPT_TAIL_BYTES);
    const buffer = Buffer.alloc(length);
    readSync(descriptor, buffer, 0, length, size - length);
    for (const line of buffer.toString("utf8").split("\n").toReversed()) {
      const record = parsed(line);
      const message = record?.["message"];
      const content: unknown = isRecord(message) ? message["content"] : undefined;
      if (record?.["type"] !== "assistant" || !isList(content)) continue;
      const call = content.findLast((block) => isRecord(block) && block["type"] === "tool_use");
      if (isRecord(call)) return String(call["id"]);
    }

    return null;
  } finally {
    closeSync(descriptor);
  }
}

function blockReason(response: Response): string | undefined {
  if (response.code === BLOCKING_CODE) return response.stderr.trim();
  const value = parsed(response.stdout);
  if (value?.["decision"] !== "block") return undefined;
  const reason = value["reason"];

  return typeof reason === "string" ? reason : "";
}

/** Drops a Stop block identical to the previous one when no tool has run since, because the forced turn could only repeat itself. Anything unreadable leaves the response as it was, so a new block is never hidden. */
export function dropStalledStop(directory: string, event: string, payload: Payload, response: Response): Response {
  const session = sessionKey(payload);
  if (stringField(payload, "hookEventName") !== undefined || !STOP_EVENTS.has(event) || session === undefined) return response;
  const reason = blockReason(response);
  if (reason === undefined) return response;
  const transcript = stringField(payload, "transcript_path");
  let toolCall: string | null = null;
  try {
    if (transcript !== undefined) toolCall = latestToolCall(transcript);
  } catch {
    return response;
  }
  const path = stopPath(directory, session);
  const previous = readRecord(path);
  const hash = digest(reason);
  if (previous?.["digest"] === hash && previous["tool_id"] === toolCall) return { code: 0, stdout: "", stderr: "" };
  save(path, directory, { digest: hash, tool_id: toolCall });

  return response;
}
