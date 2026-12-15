/* Runs the dispatcher program itself, as the plugin's entries do. */
import { execFile } from "node:child_process";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const program = fileURLToPath(new URL("./dispatcher.ts", import.meta.url));

async function run(args: readonly string[], input: string): Promise<{ code: number; stderr: string }> {
  return new Promise((resolve) => {
    const child = execFile(process.execPath, [program, ...args], (error, _stdout, stderr) => {
      resolve({ code: error === null ? 0 : typeof error.code === "number" ? error.code : 1, stderr });
    });
    child.stdin?.once("error", () => undefined);
    child.stdin?.end(input);
  });
}

describe("the dispatcher program", () => {
  it("rejects an unknown harness", async () => {
    const finished = await run(["pi"], "{}");
    expect(finished.code).toBe(1);
    expect(finished.stderr).toContain("expected one of claude, codex, antigravity");
  });

  it.each([
    ["", "JSON"],
    ["[]", "JSON object"],
    ["{}", "hook_event_name"],
  ])("names what is wrong with the input %j", async (input, named) => {
    const finished = await run(["claude"], input);
    expect(finished.code).toBe(1);
    expect(finished.stderr).toContain(named);
  });

  it("names hookEventName when an Antigravity input lacks it", async () => {
    const finished = await run(["antigravity"], "{}");
    expect(finished.code).toBe(1);
    expect(finished.stderr).toContain("hookEventName");
  });
});
