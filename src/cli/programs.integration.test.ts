import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { setTimeout as pause } from "node:timers/promises";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { withAppServer } from "./codex.ts";
import { runProgram } from "./programs.ts";

const POLL_MILLISECONDS = 50;
/* Long enough for two Node processes to start on a loaded runner, so the limit never fires before the descendant exists. */
const LIMIT_MILLISECONDS = 10_000;

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);

    return true;
  } catch (error) {
    if (error instanceof Error && "code" in error && error.code === "ESRCH") return false;
    throw error;
  }
}

/* Resolves once the condition holds; the test's own time limit bounds the wait. */
async function until(met: () => boolean): Promise<void> {
  if (met()) return;
  await pause(POLL_MILLISECONDS);
  await until(met);
}

describe("runProgram", () => {
  let directory = "";
  beforeEach(() => {
    directory = mkdtempSync(join(tmpdir(), "hookloom-programs-"));
  });
  afterEach(() => {
    rmSync(directory, { recursive: true, force: true });
  });

  /* Writes a program that starts another which never ends, records that one's process id, and then runs `then`. */
  function starter(then: string): { readonly script: string; readonly recorded: string } {
    const recorded = join(directory, "descendant");
    const waits = join(directory, "waits.mjs");
    writeFileSync(waits, "setInterval(() => undefined, 1000);");
    const script = join(directory, "starts.mjs");
    writeFileSync(script, `import { spawn } from "node:child_process";\nimport { writeFileSync } from "node:fs";\nconst child = spawn(process.execPath, [${JSON.stringify(waits)}], { stdio: "ignore" });\nwriteFileSync(${JSON.stringify(recorded)}, String(child.pid));\n${then}\n`);

    return { script, recorded };
  }

  const started = (recorded: string): boolean => existsSync(recorded) && readFileSync(recorded, "utf8") !== "";

  /* A signal is delivered asynchronously, so a process may outlive the call that stopped it by a moment. */
  async function gone(recorded: string): Promise<void> {
    const pid = Number(readFileSync(recorded, "utf8"));
    await until(() => !alive(pid));
  }

  it("returns the exit code and both outputs of a program that finishes", async () => {
    const script = join(directory, "finishes.mjs");
    writeFileSync(script, 'process.stdout.write("out"); process.stderr.write("err"); process.exitCode = 3;');

    await expect(runProgram(process.execPath, [script], process.env)).resolves.toEqual({ code: 3, stdout: "out", stderr: "err" });
  });

  it("stops everything a program started when it passes the time limit", async () => {
    const { script, recorded } = starter("setInterval(() => undefined, 1000);");

    const finished = await runProgram(process.execPath, [script], process.env, LIMIT_MILLISECONDS);

    expect(finished.code).not.toBe(0);
    expect(finished.stderr).toContain("timed out");
    expect(existsSync(recorded)).toBe(true);
    await gone(recorded);
  });

  /* Windows has no signal to send: its console delivers an interrupt to every process attached to it. */
  it.skipIf(process.platform === "win32")("passes an interrupt on to everything the program started", async () => {
    const { script, recorded } = starter("setInterval(() => undefined, 1000);");
    const driver = join(directory, "driver.mjs");
    writeFileSync(driver, `import { runProgram } from ${JSON.stringify(pathToFileURL(join(import.meta.dirname, "programs.ts")).href)};\nawait runProgram(process.execPath, [${JSON.stringify(script)}], process.env);\n`);
    const caller = spawn(process.execPath, [driver], { stdio: "ignore" });
    const ended = once(caller, "exit");
    await until(() => started(recorded));

    caller.kill("SIGINT");

    await expect(ended).resolves.toEqual([null, "SIGINT"]);
    await gone(recorded);
  });

  it("stops everything an app server started once it has been used", async () => {
    const { script, recorded } = starter('import("node:readline").then(({ createInterface }) => createInterface({ input: process.stdin }).on("line", (line) => { const { id } = JSON.parse(line); if (id !== undefined) process.stdout.write(`${JSON.stringify({ id, result: {} })}\\n`); }));');

    await withAppServer({ command: process.execPath, args: [script] }, directory, process.env, async () => {
      await until(() => started(recorded));
    });

    await gone(recorded);
  });
});
