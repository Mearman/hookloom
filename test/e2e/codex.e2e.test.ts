/* Installs the packed plugin into the real Codex, from a package registry, and watches a registry hook block a prompt. */
import { readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { type User, forget, hookRan, marketplace, modelEndpoint, pack, packageRegistry, remove, repository, run, temporaryDirectory, user } from "./support.ts";

const codex = join(repository, "node_modules", "@openai", "codex", "bin", "codex.js");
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

function someoneNew(name: string, extra: NodeJS.ProcessEnv = {}): User {
  const someone = user(root, name, registry.url, { STAND_IN_KEY: "stand-in", ...extra });
  const provider = `[model_providers.stand-in]\nname = "stand-in"\nbase_url = "${model.url}/v1"\nenv_key = "STAND_IN_KEY"\nrequest_max_retries = 0\nstream_max_retries = 0\n`;
  writeFileSync(join(someone.home, "codex", "config.toml"), `model = "stand-in"\nmodel_provider = "stand-in"\ncheck_for_update_on_startup = false\n\n${provider}`);

  return someone;
}

async function command(someone: User, ...args: readonly string[]) {
  return run(process.execPath, [codex, ...args], { env: someone.env, cwd: someone.work });
}

async function succeed(someone: User, ...args: readonly string[]): Promise<string> {
  const finished = await command(someone, ...args);
  expect(finished.code, finished.output).toBe(0);

  return finished.output;
}

async function prompt(someone: User, ...flags: readonly string[]) {
  forget(someone);

  return command(someone, "exec", "--skip-git-repo-check", ...flags, "hookloom-e2e-prompt");
}

function installedVersions(someone: User): readonly string[] {
  return readdirSync(join(someone.home, "codex", "plugins", "cache", "hookloom", "hookloom"));
}

describe("Codex", () => {
  it("installs the plugin, holds its hooks until approved, blocks a prompt and takes an update", async () => {
    registry.clear();
    registry.publish(await pack("1.0.0", root), MONTH_DAYS);
    const someone = someoneNew("codex");
    await succeed(someone, "plugin", "marketplace", "add", marketplace(root));
    await succeed(someone, "plugin", "add", "hookloom@hookloom");
    expect(installedVersions(someone)).toEqual(["1.0.0"]);

    const unapproved = await prompt(someone);
    expect(hookRan(someone), unapproved.output).toBe(false);

    const before = model.prompts();
    const blocked = await prompt(someone, "--dangerously-bypass-hook-trust");
    expect(hookRan(someone), blocked.output).toBe(true);
    expect(model.prompts()).toBe(before);

    registry.publish(await pack("1.0.1", root), MONTH_DAYS);
    await succeed(someone, "plugin", "add", "hookloom@hookloom");
    expect(installedVersions(someone)).toEqual(["1.0.1"]);
    const after = await prompt(someone, "--dangerously-bypass-hook-trust");
    expect(hookRan(someone), after.output).toBe(true);
  });

  it("takes the older release while the newest is inside the release age", async () => {
    registry.clear();
    registry.publish(await pack("1.0.0", root), MONTH_DAYS);
    registry.publish(await pack("1.0.1", root), 0);
    const someone = someoneNew("codex-age", { npm_config_min_release_age: "7" });
    await succeed(someone, "plugin", "marketplace", "add", marketplace(root));
    await succeed(someone, "plugin", "add", "hookloom@hookloom");
    expect(installedVersions(someone)).toEqual(["1.0.0"]);
  });

  it("refuses to install when only the name placeholder is old enough", async () => {
    registry.clear();
    registry.publish(await pack("0.0.0", root), MONTH_DAYS);
    registry.publish(await pack("1.0.0", root), 0);
    const someone = someoneNew("codex-placeholder", { npm_config_min_release_age: "7" });
    await succeed(someone, "plugin", "marketplace", "add", marketplace(root));
    const finished = await command(someone, "plugin", "add", "hookloom@hookloom");
    expect(finished.code, finished.output).not.toBe(0);
  });
});
