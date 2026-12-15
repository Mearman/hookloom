/**
 * Handles one occurrence of one event: selects the registry's handlers, runs them together and answers the harness.
 */
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { type Harness, eventContract } from "../events.ts";
import { type Environment, cacheDirectory, claudeDirectory, registryPath } from "../paths.ts";
import { loadRegistry } from "../registry/load.ts";
import type { Registry } from "../registry/schema.ts";
import { cached } from "./cache.ts";
import { type Outcome, type Response, combine } from "./combine.ts";
import { execute } from "./execute.ts";
import { type Payload, eventName, parsePayload, stringField } from "./payload.ts";
import { dropStalledStop, notePrompt, suppressRepeat } from "./repeat.ts";
import { type Selection, selectHandlers } from "./select.ts";
import { withPlaceholders } from "./placeholders.ts";

const nothing: Response = { code: 0, stdout: "", stderr: "" };

interface Occurrence {
  readonly harness: Harness;
  readonly event: string;
  readonly registry: Registry;
  readonly cache: string;
}

async function runOne(occurrence: Occurrence, selection: Selection, raw: string, payload: Payload): Promise<Outcome> {
  const { harness, event, registry, cache } = occurrence;
  const { handler, group, restricted } = selection;
  const input = selection.input === payload ? raw : JSON.stringify(selection.input);
  const timeoutSeconds = handler.timeout ?? eventContract(harness, event)?.defaultTimeoutSeconds ?? 0;
  const env = { ...registry.env, ...group.env, ...handler.env };
  const state = { harness, event, payload: selection.input };
  const result = await cached(handler, { ...state, directory: cache }, async () => execute(withPlaceholders(handler), { harness, input, env, timeoutSeconds }));
  const background = handler.type === "command" && (handler.async === true || handler.asyncRewake === true);

  return { result: suppressRepeat(handler, { ...state, directory: join(cache, "repeat") }, result), onFailure: handler.onFailure, background, restricted };
}

/**
 * Dispatches a hook input. A user who has registered nothing has no registry file, and every event then answers silently; a registry named by `HOOKLOOM_REGISTRY` must exist.
 * @throws when the input is not a hook input or the registry cannot be read or run.
 */
export async function dispatch(harness: Harness, raw: string, env: Environment): Promise<Response> {
  const payload = parsePayload(raw);
  const event = eventName(harness, payload);
  if (event === undefined) throw new TypeError(`hook input has no ${harness === "antigravity" ? "hookEventName" : "hook_event_name"}`);
  const path = registryPath(env);
  if (env["HOOKLOOM_REGISTRY"] === undefined && !existsSync(path)) return nothing;
  const cache = cacheDirectory(env);
  const registry = await loadRegistry(path, cache);
  const directories = { cwd: stringField(payload, "cwd") ?? process.cwd(), home: homedir(), settings: claudeDirectory(env) };
  const selected = selectHandlers(registry, { harness, event, payload, directories });
  const outcomes = await Promise.all(selected.map(async (selection) => runOne({ harness, event, registry, cache }, selection, raw, payload)));
  const memory = join(cache, "repeat");
  notePrompt(memory, event, payload);
  const response = combine(harness, event, outcomes);

  return harness === "antigravity" ? response : dropStalledStop(memory, event, payload, response);
}
