/**
 * Reads the registry for a dispatch. Every tool call dispatches an event, so a document is validated once per content and version and the outcome remembered.
 */
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { isRecord } from "../dispatch/payload.ts";
import { atomicWrite } from "../files.ts";
import { version } from "../version.ts";
import type { Registry } from "./schema.ts";

const MEMO_PREFIX = "registry-";

export class RegistryError extends Error {}

async function validate(text: string, path: string): Promise<Registry> {
  /* Loaded only on a cache miss, so an unchanged registry costs no validator start-up. */
  const [{ parseRegistry }, { checkRegistry }] = await Promise.all([import("./schema.ts"), import("./check.ts")]);
  const registry = parseRegistry(JSON.parse(text));
  const problems = checkRegistry(registry);
  if (problems.length > 0) throw new RegistryError(`${path} cannot run:\n${problems.map((problem) => `${problem.harness} ${problem.event}: ${problem.message}`).join("\n")}`);

  return registry;
}

/* A memo is written below from a validated registry under a name derived from its content, so its outline is all there is to confirm. */
function isRemembered(value: unknown): value is Registry {
  return isRecord(value) && isRecord(value["events"]) && isRecord(value["env"]);
}

function forgetOthers(directory: string, keep: string): void {
  for (const name of readdirSync(directory)) {
    if (name.startsWith(MEMO_PREFIX) && name !== keep) rmSync(join(directory, name), { force: true });
  }
}

/**
 * Loads and validates the registry file.
 * @throws RegistryError when a harness could not run it, and the underlying error when it cannot be read or does not match the schema.
 */
export async function loadRegistry(path: string, cache: string): Promise<Registry> {
  const text = readFileSync(path, "utf8");
  const name = `${MEMO_PREFIX}${createHash("sha256").update(`${version}\0${text}`).digest("hex")}.memo`;
  const memo = join(cache, name);
  try {
    const remembered: unknown = JSON.parse(readFileSync(memo, "utf8"));
    if (isRemembered(remembered)) return remembered;
  } catch (error) {
    if (!(error instanceof SyntaxError || (error instanceof Error && "code" in error && error.code === "ENOENT"))) throw error;
  }
  const registry = await validate(text, path);
  atomicWrite(memo, JSON.stringify(registry));
  forgetOthers(cache, name);

  return registry;
}
