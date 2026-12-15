/* Runs every example as the built program a registry entry names, on the Node under test. */
import { join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { harnesses } from "../../src/events.ts";
import { examples } from "../../src/examples/catalogue.ts";
import { remove, repository, run, temporaryDirectory } from "./support.ts";

const root = temporaryDirectory();
afterAll(() => {
  remove(root);
});

const program = (name: string) => join(repository, "dist", "examples", `${name}.mjs`);

describe("the built examples", () => {
  it.each(examples.map(({ name }) => name))("%s reads an input it has nothing to say about", async (name) => {
    const finished = await run(process.execPath, [program(name), "claude"], { env: process.env, cwd: root, input: JSON.stringify({ hook_event_name: "Stop" }) });
    expect(finished).toEqual({ code: 0, output: "" });
  });

  it.each(examples.flatMap(({ name }) => harnesses.map((harness) => [name, harness] as const)))("%s is silent on a command it has nothing against (%s)", async (name, harness) => {
    const input =
      harness === "antigravity"
        ? JSON.stringify({ hookEventName: "PreToolUse", toolCall: { id: "t1", name: "run_command", args: { CommandLine: "git status" } }, cwd: root })
        : JSON.stringify({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: { command: "git status" }, cwd: root });
    expect(await run(process.execPath, [program(name), harness], { env: process.env, cwd: root, input })).toEqual({ code: 0, output: "" });
  });

  it.each(examples.flatMap(({ name }) => [[], ["unknown"]].map((args) => [name, args] as const)))("%s rejects the harness arguments %j", async (name, args) => {
    const finished = await run(process.execPath, [program(name), ...args], { env: process.env, cwd: root, input: "{}" });
    expect(finished.code).toBe(1);
    expect(finished.output).toContain("expected one of claude, codex, antigravity");
  });

  it("answers in the harness's format", async () => {
    const input = JSON.stringify({ tool_name: "Bash", tool_input: { command: "gh pr list" }, tool_response: { stderr: "GraphQL: API rate limit exceeded" } });
    const finished = await run(process.execPath, [program("github-rate-limit"), "codex"], { env: process.env, cwd: root, input });
    expect(finished.output).toContain('"hookEventName":"PostToolUse"');
  });
});
