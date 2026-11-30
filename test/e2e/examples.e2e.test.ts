/* Runs every example as the built program a registry entry names, on the Node under test. */
import { join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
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

  it("answers in the harness's format", async () => {
    const input = JSON.stringify({ tool_name: "Bash", tool_input: { command: "gh pr list" }, tool_response: { stderr: "GraphQL: API rate limit exceeded" } });
    const finished = await run(process.execPath, [program("github-rate-limit"), "codex"], { env: process.env, cwd: root, input });
    expect(finished.output).toContain('"hookEventName":"PostToolUse"');
  });
});
