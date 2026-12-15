/**
 * Small JSON records the dispatcher keeps between events. Losing one only means a handler runs or speaks once more, so an unreadable record counts as absent.
 */
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { join } from "node:path";
import { atomicWrite } from "../files.ts";
import { type Payload, isRecord, stringField } from "./payload.ts";

export function digest(identity: unknown): string {
  return createHash("sha256").update(JSON.stringify(identity)).digest("hex");
}

export function readRecord(path: string): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(readFileSync(path, "utf8"));

    return isRecord(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

/** Records state if it can: a write that fails is dropped, never turned into a hook failure. */
export function writeRecord(path: string, record: Readonly<Record<string, unknown>>): void {
  try {
    atomicWrite(path, JSON.stringify(record));
  } catch {
    return;
  }
}

/** The names of the JSON files in a directory, none when it does not exist. */
export function records(directory: string): readonly string[] {
  try {
    return readdirSync(directory)
      .filter((name) => name.endsWith(".json"))
      .map((name) => join(directory, name));
  } catch {
    return [];
  }
}

export function removeOlderThan(directory: string, milliseconds: number): void {
  const cutoff = Date.now() - milliseconds;
  for (const path of records(directory)) {
    const status = statSync(path, { throwIfNoEntry: false });
    if (status !== undefined && status.mtimeMs < cutoff) rmSync(path, { force: true });
  }
}

/** Identifies the session, and the subagent within it, that an input belongs to; `undefined` when the harness gave no session id. */
export function sessionKey(payload: Payload): string | undefined {
  const session = stringField(payload, "session_id") ?? stringField(payload, "conversationId");
  if (session === undefined || session === "") return undefined;
  const agent = stringField(payload, "agent_id");

  return agent === undefined || agent === "" ? session : `${session}/${agent}`;
}
