/**
 * Reuses a handler's successful result for the window its `cache` field names, so it runs at most once per window and key without tracking that itself.
 */
import { globSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import type { Harness } from "../events.ts";
import type { Handler } from "../registry/schema.ts";
import { type Payload, namedField } from "./payload.ts";
import { type Result, silent } from "./result.ts";
import { digest, readRecord, records, writeRecord } from "./state.ts";

export interface CacheContext {
  readonly directory: string;
  readonly harness: Harness;
  readonly event: string;
  readonly payload: Payload;
}

const MILLISECONDS_PER_SECOND = 1000;
const ANCESTORS = "{chain}/";

function selfAndAncestors(directory: string): readonly string[] {
  const parent = dirname(directory);

  return parent === directory ? [directory] : [directory, ...selfAndAncestors(parent)];
}

/* The path, size and modification time of every matched file, so a result is reused only while what it was computed from is unchanged. A pattern may start with `~`, and `{chain}/` stands for the working directory and every ancestor. */
function fingerprint(patterns: readonly string[], payload: Payload): string {
  const cwd = resolve(namedField(payload, "cwd") || ".");
  const expanded = patterns.flatMap((pattern) => {
    if (pattern.startsWith(ANCESTORS)) return selfAndAncestors(cwd).map((directory) => join(directory, pattern.slice(ANCESTORS.length)));

    return [pattern === "~" || pattern.startsWith("~/") ? join(homedir(), pattern.slice(1)) : pattern];
  });
  const seen = expanded.flatMap((pattern) =>
    globSync(pattern.replaceAll("\\", "/"))
      .toSorted()
      .flatMap((path) => {
        const status = statSync(path, { throwIfNoEntry: false });

        return status?.isFile() === true ? [[path, status.size, status.mtimeMs] as const] : [];
      }),
  );

  return digest(seen);
}

function entryPath(handler: Handler, cache: NonNullable<Handler["cache"]>, context: CacheContext): string {
  const identity = [
    context.harness,
    context.event,
    handler.type === "command" ? [handler.command, handler.args] : [handler.url],
    ...(cache.key ?? ["cwd"]).map((name) => namedField(context.payload, name)),
    ...(cache.inputs === undefined ? [] : [fingerprint(cache.inputs, context.payload)]),
  ];

  return join(context.directory, `${digest(identity)}.json`);
}

function prune(directory: string): void {
  for (const path of records(directory)) {
    const expires = readRecord(path)?.["expires_at"];
    if (typeof expires !== "number" || expires <= Date.now()) rmSync(path, { force: true });
  }
}

/** Runs a handler, or answers from its cache while the window for this key is open: silently, unless `replay` re-emits the stored output. A failed run is not stored. */
export async function cached(handler: Handler, context: CacheContext, run: () => Promise<Result>): Promise<Result> {
  const { cache } = handler;
  if (cache === undefined) return run();
  const path = entryPath(handler, cache, context);
  const stored = readRecord(path);
  const { expires_at: expires, stdout, stderr } = stored ?? {};
  if (typeof expires === "number" && expires > Date.now() && typeof stdout === "string" && typeof stderr === "string") {
    return cache.replay === true ? { ...silent, stdout, stderr } : silent;
  }
  const result = await run();
  if (result.code === 0) {
    writeRecord(path, { expires_at: Date.now() + cache.ttl * MILLISECONDS_PER_SECOND, stdout: result.stdout, stderr: result.stderr });
    prune(context.directory);
  }

  return result;
}
