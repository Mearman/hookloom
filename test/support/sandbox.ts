/** A throwaway directory holding a registry, a cache and the scripts its handlers run. */
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { onTestFinished } from "vitest";
import type { Harness } from "../../src/events.ts";
import type { Response } from "../../src/dispatch/combine.ts";
import { dispatch } from "../../src/dispatch/run.ts";

export interface Sandbox {
  readonly root: string;
  readonly cache: string;
  readonly env: Readonly<Record<string, string>>;
  readonly path: (name: string) => string;
  /** A command running the given JavaScript body, written so every shell the dispatcher uses reads it the same way. `read()` returns standard input. */
  readonly command: (body: string) => string;
  readonly write: (document: unknown) => void;
  readonly text: (name: string) => string;
  readonly send: (harness: Harness, payload: Record<string, unknown>) => Promise<Response>;
}

export function sandbox(): Sandbox {
  const root = mkdtempSync(join(tmpdir(), "hookloom-"));
  onTestFinished(() => {
    rmSync(root, { recursive: true, force: true });
  });
  const registry = join(root, "registry.json");
  const cache = join(root, "cache");
  mkdirSync(cache);
  let scripts = 0;
  const env = { HOOKLOOM_REGISTRY: registry, HOOKLOOM_CACHE_DIR: cache };

  return {
    root,
    cache,
    env,
    path: (name: string) => join(root, name),
    command(body: string): string {
      scripts += 1;
      const file = join(root, `handler-${String(scripts)}.mjs`);
      writeFileSync(file, `import { appendFileSync, readFileSync } from "node:fs";\nconst read = () => readFileSync(0, "utf8");\n${body}\n`);

      return `node ${JSON.stringify(file.replaceAll("\\", "/"))}`;
    },
    write(document: unknown): void {
      writeFileSync(registry, JSON.stringify(document));
    },
    text: (name: string) => readFileSync(join(root, name), "utf8"),
    async send(harness: Harness, payload: Record<string, unknown>): Promise<Response> {
      return dispatch(harness, JSON.stringify(payload), env);
    },
  };
}
