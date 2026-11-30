/* Drives the built command against the real harnesses in a throwaway home: set up, approve, report, migrate and roll back. */
import { createHash } from "node:crypto";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { listHooks, withAppServer } from "../../src/cli/codex.ts";
import { type User, forget, hookRan, marketplace, modelEndpoint, pack, packageRegistry, remove, repository, run, temporaryDirectory, user, windows } from "./support.ts";

const MONTH_DAYS = 30;
const root = temporaryDirectory();
const cli = join(repository, "dist", "cli.mjs");
const codexScript = join(repository, "node_modules", "@openai", "codex", "bin", "codex.js");
const claudeProgram = join(repository, "node_modules", "@anthropic-ai", "claude-code", "bin", "claude.exe");
let registry: Awaited<ReturnType<typeof packageRegistry>>;
let model: Awaited<ReturnType<typeof modelEndpoint>>;

beforeAll(async () => {
  registry = await packageRegistry();
  registry.publish(await pack("1.0.0", root), MONTH_DAYS);
  model = await modelEndpoint();
});

afterAll(() => {
  registry.close();
  model.close();
  remove(root);
});

function digest(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

describe("the hookloom command", () => {
  it("sets up both harnesses, waits for approval, migrates native hooks that then block, and rolls back byte for byte", async () => {
    /* The harness programs sit in the repository's own tools, which a user would have on the PATH. */
    const bin = join(repository, "node_modules", ".bin");
    const someone: User = user(root, "cli", registry.url, { STAND_IN_KEY: "stand-in", PATH: `${bin}${delimiter}${process.env["PATH"] ?? ""}` });
    const registryFile = windows ? join(someone.home, "AppData", "Roaming", "hookloom", "registry.json") : join(someone.home, ".config", "hookloom", "registry.json");
    rmSync(registryFile);
    const provider = `[model_providers.stand-in]\nname = "stand-in"\nbase_url = "${model.url}/v1"\nenv_key = "STAND_IN_KEY"\nrequest_max_retries = 0\nstream_max_retries = 0\n`;
    const config = join(someone.home, "codex", "config.toml");
    writeFileSync(config, `model = "stand-in"\nmodel_provider = "stand-in"\ncheck_for_update_on_startup = false\n\n${provider}`);
    const hookloom = async (...args: readonly string[]) => run(process.execPath, [cli, ...args], { env: someone.env, cwd: someone.work });

    const installed = await hookloom("setup", "--source", marketplace(root));
    expect(installed.code, installed.output).toBe(0);
    expect(existsSync(registryFile)).toBe(true);

    const waiting = await hookloom("status");
    expect(waiting.code, waiting.output).toBe(1);
    expect(waiting.output).toContain("need approval");

    /* The user's own hooks, written natively: one command both harnesses can run and one only Claude Code can keep. */
    const script = join(someone.home, "block.mjs").replaceAll("\\", "/");
    const program = windows ? "node" : JSON.stringify(process.execPath);
    const command = `${program} ${JSON.stringify(script)}${windows ? " ; exit $LASTEXITCODE" : ""}`;
    const settings = join(someone.home, "claude", "settings.json");
    const settingsDocument: unknown = JSON.parse(readFileSync(settings, "utf8"));
    const hooks = { UserPromptSubmit: [{ hooks: [{ type: "command", command }] }], Stop: [{ hooks: [{ type: "prompt", prompt: "finished?" }] }] };
    writeFileSync(settings, JSON.stringify({ ...(typeof settingsDocument === "object" ? settingsDocument : {}), hooks }));
    const codexHooks = join(someone.home, "codex", "hooks.json");
    writeFileSync(codexHooks, JSON.stringify({ hooks: { UserPromptSubmit: [{ hooks: [{ type: "command", command }] }] } }));
    const before = [digest(settings), digest(codexHooks), digest(registryFile)];

    const planned = await hookloom("import");
    expect(planned.code, planned.output).toBe(0);
    expect(planned.output).toContain("Nothing was changed");
    expect(planned.output).toContain("stays: Stop");
    const refused = await hookloom("import", "--apply", "--acknowledge-restart", "--acknowledge-codex-review");
    expect(refused.code, refused.output).toBe(1);
    expect([digest(settings), digest(codexHooks), digest(registryFile)]).toEqual(before);

    /* The request Codex's own hook review sends when a person trusts the listed hooks. */
    const codexProgram = { command: process.execPath, args: [codexScript] };
    const listed = await listHooks(codexProgram, someone.work, someone.env);
    const trusted = Object.fromEntries(listed.map((hook) => [hook.key, { trusted_hash: hook.currentHash }]));
    await withAppServer(codexProgram, someone.work, someone.env, async (request) => request("config/batchWrite", { edits: [{ keyPath: "hooks.state", value: trusted, mergeStrategy: "upsert" }], reloadUserConfig: true }));

    const healthy = await hookloom("status", "--harness", "claude");
    expect(healthy.code, healthy.output).toBe(0);
    const everything = await hookloom("status");
    expect(everything.output).toContain("codex: a test hook ran through the installed plugin");

    const applied = await hookloom("import", "--apply", "--acknowledge-restart", "--acknowledge-codex-review");
    expect(applied.code, applied.output).toBe(0);
    expect(readFileSync(codexHooks, "utf8")).not.toContain("block.mjs");

    const stoppedBy = async (executable: string, args: readonly string[]) => {
      forget(someone);
      const prompts = model.prompts();
      const env = { ...someone.env, ANTHROPIC_BASE_URL: model.url, ANTHROPIC_API_KEY: "sk-ant-stand-in-000000000000000000000000", CLAUDE_CODE_MAX_RETRIES: "0", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1" };
      const finished = await run(executable, args, { env, cwd: someone.work });
      expect(hookRan(someone), finished.output).toBe(true);
      expect(model.prompts(), finished.output).toBe(prompts);
    };
    await stoppedBy(claudeProgram, ["-p", "hookloom-e2e-prompt"]);
    await stoppedBy(process.execPath, [codexScript, "exec", "--skip-git-repo-check", "hookloom-e2e-prompt"]);

    /* Files no harness rewrote come back byte for byte; settings Claude Code has since written keep its changes. */
    const rolledBack = await hookloom("rollback");
    expect(rolledBack.code, rolledBack.output).toBe(0);
    expect(readFileSync(codexHooks, "utf8")).toContain("block.mjs");
    expect(digest(codexHooks)).toBe(before[1]);
    expect(digest(registryFile)).toBe(before[2]);
    expect(readFileSync(settings, "utf8")).toContain("block.mjs");
  });
});
