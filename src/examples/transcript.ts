/**
 * Reads a Claude Code transcript: which records are the user's own requests, and which are the harness's.
 */
import { closeSync, fstatSync, openSync, readSync } from "node:fs";
import { withoutHarnessMessages } from "../dispatch/prompt-text.ts";
import { isRecord } from "../dispatch/payload.ts";

const BLOCK_BYTES = 1_048_576;
const FEEDBACK_PREFIX = "Stop hook feedback:";

/** A transcript's lines, newest first, read backwards in blocks so the cost follows what is consumed rather than the file's size. */
export function* linesFromEnd(path: string, blockBytes = BLOCK_BYTES): Generator<string> {
  const descriptor = openSync(path, "r");
  try {
    let position = fstatSync(descriptor).size;
    let tail = Buffer.alloc(0);
    while (position > 0) {
      const size = Math.min(blockBytes, position);
      position -= size;
      const block = Buffer.alloc(size);
      readSync(descriptor, block, 0, size, position);
      const joined = Buffer.concat([block, tail]);
      let end = joined.length;
      for (let newline = joined.lastIndexOf("\n"); newline !== -1; newline = joined.subarray(0, end).lastIndexOf("\n")) {
        yield joined.toString("utf8", newline + 1, end);
        end = newline;
      }
      tail = joined.subarray(0, end);
    }
    yield tail.toString("utf8");
  } finally {
    closeSync(descriptor);
  }
}

function isList(value: unknown): value is readonly unknown[] {
  return Array.isArray(value);
}

function contentOf(record: Readonly<Record<string, unknown>>): unknown {
  const message = record["message"];

  return isRecord(message) ? message["content"] : undefined;
}

/** The blocks of a record's message content. */
export function blocks(record: Readonly<Record<string, unknown>>): readonly Record<string, unknown>[] {
  const content = contentOf(record);

  return isList(content) ? content.filter((block) => isRecord(block)) : [];
}

function textOf(record: Readonly<Record<string, unknown>>): string {
  if (record["type"] !== "user") return "";
  const content = contentOf(record);
  if (typeof content === "string") return content;

  return blocks(record)
    .flatMap((block) => (block["type"] === "text" && typeof block["text"] === "string" ? [block["text"]] : []))
    .join("\n");
}

/** What the user asked in a record, or an empty string for tool results, records the harness or another agent wrote and text that is only harness wrappers: the test for whether a record starts the user's turn. */
export function userRequest(record: Readonly<Record<string, unknown>>): string {
  const origin = record["origin"];
  const fromAnotherAgent = isRecord(origin) && origin["kind"] !== "human";
  if (record["isMeta"] === true || record["isCompactSummary"] === true || fromAnotherAgent || blocks(record).some((block) => block["type"] === "tool_result")) return "";

  return withoutHarnessMessages(textOf(record));
}

/** A Stop hook's blocking feedback held by a record, or an empty string. */
export function stopHookFeedback(record: Readonly<Record<string, unknown>>): string {
  const text = textOf(record);

  return text.startsWith(FEEDBACK_PREFIX) ? text : "";
}
