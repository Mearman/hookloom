/* Runs the Claude Code hook entry exactly as each shell would receive it, with a Node path that only the launcher can know. */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { isRecord } from "../../src/dispatch/payload.ts";
import { remove, repository, run, temporaryDirectory, user, windows } from "./support.ts";

const EXECUTABLE = 0o755;
const root = temporaryDirectory();
afterAll(() => {
  remove(root);
});

function entry(file: string, field: string): string {
  const document: unknown = JSON.parse(readFileSync(join(repository, "hooks", file), "utf8"));
  const events = isRecord(document) ? document["hooks"] : undefined;
  const groups: unknown = isRecord(events) ? events["UserPromptSubmit"] : undefined;
  const group: unknown = Array.isArray(groups) ? groups[0] : undefined;
  const handlers: unknown = isRecord(group) ? group["hooks"] : undefined;
  const handler: unknown = Array.isArray(handlers) ? handlers[0] : undefined;
  const command = isRecord(handler) ? handler[field] : undefined;
  if (typeof command !== "string") throw new Error(`${file} has no ${field}`);

  return command;
}

function antigravityEntry(): string {
  const document: unknown = JSON.parse(readFileSync(join(repository, "hooks.json"), "utf8"));
  const hookloom: unknown = isRecord(document) ? document["hookloom"] : undefined;
  const groups: unknown = isRecord(hookloom) ? hookloom["PreToolUse"] : undefined;
  const group: unknown = Array.isArray(groups) ? groups[0] : undefined;
  const handlers: unknown = isRecord(group) ? group["hooks"] : undefined;
  const handler: unknown = Array.isArray(handlers) ? handlers[0] : undefined;
  const command = isRecord(handler) ? handler["command"] : undefined;
  if (typeof command !== "string") throw new Error("hooks.json has no Antigravity PreToolUse command");

  return command;
}

function writeAntigravityDeny(someone: ReturnType<typeof user>, registryPath: string, withNodePath: boolean): void {
  const script = join(someone.home, "deny-agy.mjs");
  writeFileSync(script, `import { writeFileSync } from "node:fs";\nwriteFileSync(${JSON.stringify(someone.marker)}, "ran");\nprocess.stdout.write(JSON.stringify({ decision: "deny", reason: "blocked by the test hook" }));\n`);
  const node = withNodePath ? JSON.stringify(process.execPath.replaceAll("\\", "/")) : "node";
  writeFileSync(registryPath, JSON.stringify({ PreToolUse: [{ harnesses: ["antigravity"], matcher: "run_command", hooks: [{ type: "command", command: `${node} ${JSON.stringify(script.replaceAll("\\", "/"))}` }] }] }));
}

const input = JSON.stringify({ hook_event_name: "UserPromptSubmit", prompt: "hello" });
const antigravityInput = JSON.stringify({ hookEventName: "PreToolUse", toolCall: { id: "t1", name: "run_command", args: { CommandLine: "echo hi" } } });

describe.runIf(!windows)("on a system with Node off the PATH", () => {
  it.each([
    ["claude", "hooks.json", ["-c"]],
    ["codex", "codex.json", ["-c"]],
  ])("the %s entry starts the recorded Node and passes a block through", async (harness, file, flags) => {
    const someone = user(root, `unix-${harness}`, "http://127.0.0.1:9");
    const shim = join(someone.home, "recorded node");
    const used = join(someone.home, "recorded-used");
    writeFileSync(shim, `#!/bin/sh\n: >"${used}"\nexec "${process.execPath}" "$@"\n`, { mode: EXECUTABLE });
    writeFileSync(join(someone.home, ".config", "hookloom", "node"), `${shim}\n`);
    /* Only the tools the launcher itself needs, none of them Node. */
    const tools = join(someone.home, "tools");
    mkdirSync(tools);
    await Promise.all(
      ["sh", "dirname"].map(async (tool) => {
        const found = (await run("/bin/sh", ["-c", `command -v ${tool}`], { env: process.env, cwd: root })).output.trim();
        const path = found.startsWith("/") ? found : `/bin/${tool}`;
        writeFileSync(join(tools, tool), `#!/bin/sh\nexec ${path} "$@"\n`, { mode: EXECUTABLE });
      }),
    );
    const env = { ...someone.env, PATH: tools, CLAUDE_PLUGIN_ROOT: repository, PLUGIN_ROOT: repository };
    const finished = await run("/bin/sh", [...flags, entry(file, "command")], { env, cwd: someone.work, input });
    expect(finished.code, finished.output).toBe(2);
    expect(finished.output).toContain("blocked by the test hook");
    expect(existsSync(used)).toBe(true);
  });

  it("falls to the PATH's Node when none was recorded", async () => {
    const someone = user(root, "unix-unrecorded", "http://127.0.0.1:9");
    const env = { ...someone.env, CLAUDE_PLUGIN_ROOT: repository };
    const finished = await run("/bin/sh", ["-c", entry("hooks.json", "command")], { env, cwd: someone.work, input });
    expect(finished.code, finished.output).toBe(2);
  });

  it("runs the Antigravity entry with Node off PATH and passes a denial through", async () => {
    const someone = user(root, "unix-antigravity", "http://127.0.0.1:9");
    const shim = join(someone.home, "recorded node");
    const used = join(someone.home, "recorded-used");
    writeFileSync(shim, `#!/bin/sh\n: >"${used}"\nexec "${process.execPath}" "$@"\n`, { mode: EXECUTABLE });
    writeFileSync(join(someone.home, ".config", "hookloom", "node"), `${shim}\n`);
    const registryPath = join(someone.home, ".config", "hookloom", "registry.json");
    writeAntigravityDeny(someone, registryPath, true);
    const tools = join(someone.home, "tools");
    mkdirSync(tools);
    await Promise.all(
      ["sh", "dirname"].map(async (tool) => {
        const found = (await run("/bin/sh", ["-c", `command -v ${tool}`], { env: process.env, cwd: root })).output.trim();
        const path = found.startsWith("/") ? found : `/bin/${tool}`;
        writeFileSync(join(tools, tool), `#!/bin/sh\nexec ${path} "$@"\n`, { mode: EXECUTABLE });
      }),
    );
    const finished = await run("/bin/sh", ["-c", antigravityEntry()], { env: { ...someone.env, PATH: tools }, cwd: repository, input: antigravityInput });
    expect(finished.code, finished.output).toBe(0);
    expect(JSON.parse(finished.output)).toEqual({ decision: "deny", reason: "blocked by the test hook" });
    expect(existsSync(used)).toBe(true);
  });
});

describe.runIf(windows)("on Windows", () => {
  /* Claude Code hands a PowerShell command its placeholders as environment references. */
  const powershellCommand = () => entry("hooks.json", "command").replaceAll("${CLAUDE_PLUGIN_ROOT}", "${env:CLAUDE_PLUGIN_ROOT}");

  it.each(["powershell.exe", "pwsh.exe"])("%s runs the Claude entry and passes a block through", async (shell) => {
    const someone = user(root, `windows-${shell}`, "http://127.0.0.1:9");
    const finished = await run(shell, ["-NoProfile", "-Command", powershellCommand()], { env: { ...someone.env, CLAUDE_PLUGIN_ROOT: repository }, cwd: someone.work, input });
    expect(finished.code, finished.output).toBe(2);
    expect(finished.output).toContain("blocked by the test hook");
  });

  it("Git Bash runs the Claude entry and passes a block through", async () => {
    const someone = user(root, "windows-bash", "http://127.0.0.1:9");
    const plugin = repository.replaceAll("\\", "/");
    const finished = await run("C:\\Program Files\\Git\\bin\\bash.exe", ["-c", entry("hooks.json", "command")], { env: { ...someone.env, CLAUDE_PLUGIN_ROOT: plugin }, cwd: someone.work, input });
    expect(finished.code, finished.output).toBe(2);
    expect(finished.output).toContain("blocked by the test hook");
  });

  it("Git Bash starts the recorded Node when Node is not on the PATH", async () => {
    const someone = user(root, "windows-bash-node-off-path", "http://127.0.0.1:9");
    const node = process.execPath.replaceAll("\\", "/");
    mkdirSync(join(someone.home, ".config", "hookloom"), { recursive: true });
    writeFileSync(join(someone.home, ".config", "hookloom", "node"), `${node}\n`);
    /* The registry hook names Node outright, as it must wherever Node is not on the PATH. */
    const script = join(someone.home, "block.mjs").replaceAll("\\", "/");
    writeFileSync(join(someone.home, "AppData", "Roaming", "hookloom", "registry.json"), JSON.stringify({ UserPromptSubmit: [{ harnesses: ["claude"], hooks: [{ type: "command", shell: "bash", command: `"${node}" "${script}"` }] }] }));
    const path = ["C:\\Program Files\\Git\\bin", "C:\\Program Files\\Git\\usr\\bin", "C:\\Windows\\System32"].join(";");
    const plugin = repository.replaceAll("\\", "/");
    const finished = await run("C:\\Program Files\\Git\\bin\\bash.exe", ["-c", entry("hooks.json", "command")], { env: { ...someone.env, PATH: path, CLAUDE_PLUGIN_ROOT: plugin }, cwd: someone.work, input });
    expect(finished.code, finished.output).toBe(2);
    expect(finished.output).toContain("blocked by the test hook");
  });

  /* Codex substitutes the plugin root into the command and runs it with the session's shell. */
  it.each([
    ["powershell.exe", ["-NoProfile", "-Command"]],
    ["pwsh.exe", ["-NoProfile", "-Command"]],
    ["cmd.exe", ["/d", "/c"]],
  ])("%s runs the Codex entry and passes a block through", async (shell, flags) => {
    const someone = user(root, `windows-codex-${shell}`, "http://127.0.0.1:9");
    const command = entry("codex.json", "commandWindows").replaceAll("${PLUGIN_ROOT}", repository.replaceAll("\\", "/"));
    const finished = await run(shell, [...flags, command], { env: { ...someone.env, PLUGIN_ROOT: repository }, cwd: someone.work, input, verbatim: shell === "cmd.exe" });
    expect(finished.code, finished.output).toBe(2);
  });

  it("cmd.exe runs the Antigravity entry and passes a denial through", async () => {
    const someone = user(root, "windows-antigravity-cmd", "http://127.0.0.1:9");
    const registryPath = join(someone.home, "AppData", "Roaming", "hookloom", "registry.json");
    writeAntigravityDeny(someone, registryPath, false);
    const finished = await run("cmd.exe", ["/d", "/c", antigravityEntry()], { env: someone.env, cwd: repository, input: antigravityInput, verbatim: true });
    expect(finished.code, finished.output).toBe(0);
    expect(JSON.parse(finished.output)).toEqual({ decision: "deny", reason: "blocked by the test hook" });
  });
});
