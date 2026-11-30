/* Installs the packed plugin into the real Claude Code, from a package registry, and watches a registry hook block a prompt. */
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { isRecord } from "../../src/dispatch/payload.ts";
import { type User, forget, hookRan, marketplace, modelEndpoint, pack, packageRegistry, remove, repository, run, temporaryDirectory, user } from "./support.ts";

const claude = join(repository, "node_modules", "@anthropic-ai", "claude-code", "bin", "claude.exe");
const MONTH_DAYS = 30;
const root = temporaryDirectory();
let registry: Awaited<ReturnType<typeof packageRegistry>>;
let model: Awaited<ReturnType<typeof modelEndpoint>>;

beforeAll(async () => {
  registry = await packageRegistry();
  model = await modelEndpoint();
});

afterAll(() => {
  registry.close();
  model.close();
  remove(root);
});

async function command(someone: User, ...args: readonly string[]) {
  return run(claude, args, { env: someone.env, cwd: someone.work });
}

async function succeed(someone: User, ...args: readonly string[]): Promise<string> {
  const finished = await command(someone, ...args);
  expect(finished.code, finished.output).toBe(0);

  return finished.output;
}

async function prompt(someone: User) {
  forget(someone);
  const env = { ...someone.env, ANTHROPIC_BASE_URL: model.url, ANTHROPIC_API_KEY: "sk-ant-stand-in-000000000000000000000000", CLAUDE_CODE_MAX_RETRIES: "0", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1" };

  return run(claude, ["-p", "hookloom-e2e-prompt"], { env, cwd: someone.work });
}

async function installedVersion(someone: User): Promise<unknown> {
  const listed: unknown = JSON.parse(await succeed(someone, "plugin", "list", "--json"));
  const entries: readonly unknown[] = Array.isArray(listed) ? listed : [];
  const entry = entries.find((item) => isRecord(item) && item["id"] === "hookloom@hookloom");

  return isRecord(entry) ? entry["version"] : undefined;
}

describe("Claude Code", () => {
  it("installs the plugin, runs a blocking registry hook and takes an update", async () => {
    registry.clear();
    registry.publish(await pack("1.0.0", root), MONTH_DAYS);
    const someone = user(root, "claude", registry.url);
    await succeed(someone, "plugin", "marketplace", "add", marketplace(root));
    await succeed(someone, "plugin", "install", "hookloom@hookloom");
    expect(await installedVersion(someone)).toBe("1.0.0");

    const before = model.prompts();
    const blocked = await prompt(someone);
    expect(hookRan(someone), blocked.output).toBe(true);
    expect(model.prompts()).toBe(before);

    registry.publish(await pack("1.0.1", root), MONTH_DAYS);
    await succeed(someone, "plugin", "marketplace", "update", "hookloom");
    await succeed(someone, "plugin", "update", "hookloom@hookloom");
    expect(await installedVersion(someone)).toBe("1.0.1");
    const after = await prompt(someone);
    expect(hookRan(someone), after.output).toBe(true);
  });

  it("never installs a name placeholder, whatever the release-age setting", async () => {
    registry.clear();
    registry.publish({ ...(await pack("0.0.0", root)) }, MONTH_DAYS);
    registry.publish(await pack("1.0.0", root), 0);
    const someone = user(root, "claude-placeholder", registry.url, { npm_config_min_release_age: "7" });
    await succeed(someone, "plugin", "marketplace", "add", marketplace(root));
    const installed = await command(someone, "plugin", "install", "hookloom@hookloom");
    const version = await installedVersion(someone);
    console.info(`Claude Code with only a placeholder older than the release age: exit ${String(installed.code)}, installed ${String(version)}`);
    expect([undefined, "1.0.0"]).toContain(version);
  });
});
