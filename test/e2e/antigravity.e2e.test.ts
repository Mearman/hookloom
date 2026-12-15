/* Exercises Antigravity CLI setup, status, validation, migration and dispatcher invocation, plus live agy validation when agy is installed. */
import { execFile } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { basename, delimiter, join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { findProgram } from "../../src/cli/programs.ts";
import { invocation } from "../../src/dispatch/command-line.ts";
import { isRecord } from "../../src/dispatch/payload.ts";
import { remove, repository, run, temporaryDirectory, user, windows } from "./support.ts";

const EXECUTABLE = 0o755;
const root = temporaryDirectory();
const cli = join(repository, "dist", "cli.mjs");

afterAll(() => {
  remove(root);
});

function writeFakeAgy(bin: string): void {
  mkdirSync(bin, { recursive: true });
  const script = join(bin, "agy.mjs");
  const code = `import { execFile } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const args = process.argv.slice(2);
const home = process.env.HOME || process.env.USERPROFILE;
const plugins = join(home, ".gemini", "config", "plugins");
const stateFile = join(plugins, "hookloom", ".antigravity-plugin", "plugin.json");

if (args[0] === "plugin" && args[1] === "install") {
  const source = args[2];
  if (!source || !existsSync(join(source, "hooks.json"))) {
    process.stderr.write("missing hooks.json\\n");
    process.exit(1);
  }
  const dest = join(plugins, "hookloom");
  rmSync(dest, { recursive: true, force: true });
  mkdirSync(dest, { recursive: true });
  cpSync(source, dest, { recursive: true });
  process.stdout.write("Installed hookloom\\n");
} else if (args[0] === "plugin" && args[1] === "list" && args.includes("--json")) {
  if (!existsSync(stateFile)) {
    process.stdout.write("[]\\n");
  } else {
    const manifest = JSON.parse(readFileSync(stateFile, "utf8"));
    process.stdout.write(JSON.stringify([{ name: "hookloom", enabled: true, version: manifest.version || "1.0.0", source: "antigravity", path: join(plugins, "hookloom") }]) + "\\n");
  }
} else {
  process.exit(1);
}
`;
  writeFileSync(script, code);
  if (windows) {
    writeFileSync(join(bin, "agy.cmd"), `@"${process.execPath}" "${script}" %*\r\n`);
  } else {
    writeFileSync(join(bin, "agy"), `#!/bin/sh\nexec "${process.execPath}" "${script}" "$@"\n`, { mode: EXECUTABLE });
  }
}

async function runHookEntry(pluginDirectory: string, event: string, payload: Record<string, unknown>, env: NodeJS.ProcessEnv) {
  const document: unknown = JSON.parse(readFileSync(join(pluginDirectory, "hooks.json"), "utf8"));
  const hookloom: unknown = isRecord(document) ? document["hookloom"] : undefined;
  const entries: unknown = isRecord(hookloom) ? hookloom[event] : undefined;
  const first: unknown = Array.isArray(entries) ? entries[0] : undefined;
  const handler: unknown = isRecord(first) && Array.isArray(first["hooks"]) ? first["hooks"][0] : first;
  const command = isRecord(handler) ? handler["command"] : undefined;
  if (typeof command !== "string") throw new Error(`missing Antigravity entry for ${event}`);
  const launch = invocation("antigravity", { command }, { windows, env });
  const verbatim = windows && basename(launch.program).toLowerCase() === "cmd.exe";
  const program = verbatim ? (process.env["COMSPEC"] ?? "cmd.exe") : launch.program;

  return new Promise<{ code: number; stdout: string; stderr: string }>((resolve) => {
    const child = execFile(
      program,
      [...launch.args],
      { env, cwd: pluginDirectory, windowsVerbatimArguments: verbatim },
      (error, stdout, stderr) => {
        resolve({ code: error === null ? 0 : typeof error.code === "number" ? error.code : 1, stdout, stderr });
      },
    );
    child.stdin?.once("error", () => undefined);
    child.stdin?.end(JSON.stringify(payload));
  });
}

describe("Antigravity (simulated CLI)", () => {
  it("sets up, checks status, validates, migrates, rolls back and enforces every Antigravity lifecycle event", async () => {
    const bin = join(root, "fake-bin");
    writeFakeAgy(bin);
    const someone = user(root, "agy-sim", "http://127.0.0.1:9", { PATH: `${bin}${delimiter}${process.env["PATH"] ?? ""}` });
    const registryFile = windows ? join(someone.home, "AppData", "Roaming", "hookloom", "registry.json") : join(someone.home, ".config", "hookloom", "registry.json");
    rmSync(registryFile);
    const hookloom = async (...args: readonly string[]) => run(process.execPath, [cli, ...args], { env: someone.env, cwd: someone.work });

    const installed = await hookloom("setup", "--harness", "antigravity");
    expect(installed.code, installed.output).toBe(0);
    expect(installed.output).toContain("antigravity: installed hookloom@hookloom");
    expect(existsSync(registryFile)).toBe(true);

    const healthy = await hookloom("status", "--harness", "antigravity");
    expect(healthy.code, healthy.output).toBe(0);
    expect(healthy.output).toContain("antigravity: a test hook ran through the installed plugin");

    /* Migrate native ~/.gemini/config/hooks.json and roll back byte for byte. */
    const nativeHooks = join(someone.home, ".gemini", "config", "hooks.json");
    mkdirSync(join(someone.home, ".gemini", "config"), { recursive: true });
    const initialNative = JSON.stringify({
      gate: { PreToolUse: [{ matcher: "run_command", hooks: [{ command: "node check.mjs", timeout: 10 }] }] },
      reminder: { PreInvocation: [{ command: "node remind.mjs" }] },
    });
    writeFileSync(nativeHooks, initialNative);
    const applied = await hookloom("import", "--harness", "antigravity", "--apply", "--acknowledge-restart");
    expect(applied.code, applied.output).toBe(0);
    expect(JSON.parse(readFileSync(nativeHooks, "utf8"))).toEqual({});
    expect((await hookloom("validate")).code).toBe(0);
    expect((await hookloom("rollback")).code).toBe(0);
    expect(readFileSync(nativeHooks, "utf8")).toBe(initialNative);

    /* Configure all 6 Antigravity events in the registry and execute the installed plugin's root hooks.json directly. */
    const script = join(someone.home, "agy-handler.mjs");
    writeFileSync(
      script,
      `import { readFileSync } from "node:fs";
const p = JSON.parse(readFileSync(0, "utf8"));
if (p.hookEventName === "PreToolUse") process.stdout.write(JSON.stringify({ decision: "deny", reason: "blocked " + p.toolCall.args.CommandLine }));
if (p.hookEventName === "PostToolUse") process.stdout.write(JSON.stringify({ overwriteResult: "redacted" }));
if (p.hookEventName === "SessionStart") process.stdout.write(JSON.stringify({ injectSteps: [{ systemMessage: { systemMessage: "started" } }] }));
if (p.hookEventName === "PreInvocation") process.stdout.write(JSON.stringify({ terminationBehavior: "terminate" }));
if (p.hookEventName === "Stop") process.stdout.write(JSON.stringify({ decision: "continue", reason: "keep going" }));
`,
    );
    const cmd = `${windows ? "node" : JSON.stringify(process.execPath)} ${JSON.stringify(script.replaceAll("\\", "/"))}`;
    writeFileSync(
      registryFile,
      JSON.stringify({
        SessionStart: [{ harnesses: ["antigravity"], command: cmd }],
        PreToolUse: [{ harnesses: ["antigravity"], matcher: "run_command", hooks: [{ type: "command", command: cmd, when: { field: "CommandLine", pattern: "\\bforbidden\\b" } }] }],
        PostToolUse: [{ harnesses: ["antigravity"], matcher: "run_command", command: cmd }],
        PreInvocation: [{ harnesses: ["antigravity"], command: cmd }],
        Stop: [{ harnesses: ["antigravity"], command: cmd }],
      }),
    );

    const pluginDirectory = join(someone.home, ".gemini", "config", "plugins", "hookloom");
    const preDenied = await runHookEntry(pluginDirectory, "PreToolUse", { hookEventName: "PreToolUse", toolCall: { id: "t1", name: "run_command", args: { CommandLine: "forbidden" } } }, someone.env);
    expect(preDenied.code, preDenied.stderr).toBe(0);
    expect(JSON.parse(preDenied.stdout)).toEqual({ decision: "deny", reason: "blocked forbidden" });

    const postEdited = await runHookEntry(pluginDirectory, "PostToolUse", { hookEventName: "PostToolUse", toolCall: { id: "t1", name: "run_command", args: { CommandLine: "echo ok" } } }, someone.env);
    expect(postEdited.code, postEdited.stderr).toBe(0);
    expect(JSON.parse(postEdited.stdout)).toEqual({ overwriteResult: "redacted" });

    const started = await runHookEntry(pluginDirectory, "SessionStart", { hookEventName: "SessionStart", conversationId: "c1" }, someone.env);
    expect(started.code, started.stderr).toBe(0);
    expect(JSON.parse(started.stdout)).toEqual({ injectSteps: [{ systemMessage: { systemMessage: "started" } }] });

    const preInv = await runHookEntry(pluginDirectory, "PreInvocation", { hookEventName: "PreInvocation", invocationNum: 0, initialNumSteps: 0 }, someone.env);
    expect(preInv.code, preInv.stderr).toBe(0);
    expect(JSON.parse(preInv.stdout)).toEqual({ terminationBehavior: "terminate" });

    const stopped = await runHookEntry(pluginDirectory, "Stop", { hookEventName: "Stop", conversationId: "c1", executionNum: 0 }, someone.env);
    expect(stopped.code, stopped.stderr).toBe(0);
    expect(JSON.parse(stopped.stdout)).toEqual({ decision: "continue", reason: "keep going" });
  });
});

const liveAgy = findProgram("agy", process.env);

describe.runIf(liveAgy !== undefined)("Antigravity (live agy CLI)", () => {
  it("validates the repository plugin, installs into a throwaway HOME, passes status and updates", async () => {
    const validated = await run("agy", ["plugin", "validate", repository, "--json"], { env: process.env, cwd: repository });
    expect(validated.code, validated.output).toBe(0);
    const report: unknown = JSON.parse(validated.output);
    expect(isRecord(report) ? report["components"] : undefined).toMatchObject({ hooks: 1 });

    const someone = user(root, "agy-live", "http://127.0.0.1:9");
    const hookloom = async (...args: readonly string[]) => run(process.execPath, [cli, ...args], { env: someone.env, cwd: someone.work });

    const installed = await hookloom("setup", "--harness", "antigravity");
    expect(installed.code, installed.output).toBe(0);

    const listed = await run("agy", ["plugin", "list", "--json"], { env: someone.env, cwd: someone.work });
    expect(listed.code, listed.output).toBe(0);
    expect(JSON.parse(listed.output)).toEqual([expect.objectContaining({ name: "hookloom", enabled: true })]);

    const status = await hookloom("status", "--harness", "antigravity");
    expect(status.code, status.output).toBe(0);
    expect(status.output).toContain("antigravity: a test hook ran through the installed plugin");

    /* Verify update via a staged 1.9.9 copy installed through --source. */
    const staged = join(root, "staged-update");
    mkdirSync(staged, { recursive: true });
    for (const folder of ["dist", "hooks", "launcher", ".antigravity-plugin"]) cpSync(join(repository, folder), join(staged, folder), { recursive: true });
    cpSync(join(repository, "hooks.json"), join(staged, "hooks.json"));
    const manifestPath = join(staged, ".antigravity-plugin", "plugin.json");
    const manifest = JSON.parse(readFileSync(manifestPath, "utf8")) as Record<string, unknown>;
    writeFileSync(manifestPath, JSON.stringify({ ...manifest, version: "1.9.9" }));

    const updated = await hookloom("setup", "--harness", "antigravity", "--source", staged);
    expect(updated.code, updated.output).toBe(0);
    const listedAfter = await run("agy", ["plugin", "list", "--json"], { env: someone.env, cwd: someone.work });
    expect(JSON.parse(listedAfter.output)).toEqual([expect.objectContaining({ name: "hookloom", version: "1.9.9", enabled: true })]);
    expect((await hookloom("status", "--harness", "antigravity")).code).toBe(0);
  });
});
