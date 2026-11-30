import { readFileSync, writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import { checkRegistry } from "../registry/check.ts";
import { parseRegistry } from "../registry/schema.ts";
import { examples } from "./catalogue.ts";
import { addExample, removeExample } from "./install.ts";

const read = (path: string): unknown => JSON.parse(readFileSync(path, "utf8"));

describe("adding examples", () => {
  it.each(examples.flatMap((example) => [false, true].map((windows) => [example.name, windows, example] as const)))("writes a registry both harnesses can run for %s (Windows: %s)", (_name, windows, example) => {
    const box = sandbox();
    addExample(box.path("registry.json"), example, windows);
    expect(checkRegistry(parseRegistry(read(box.path("registry.json"))))).toEqual([]);
  });

  it.each(examples.map((example) => [example.name, example] as const))("has a program to run for %s", (name) => {
    expect(readFileSync(new URL(`./bin/${name}.ts`, import.meta.url), "utf8")).toContain(`from "../${name}.ts";`);
  });

  it("is idempotent and leaves other hooks alone when removing", () => {
    const box = sandbox();
    const path = box.path("registry.json");
    const own = { Stop: [{ harnesses: ["claude"], command: "mine" }] };
    writeFileSync(path, JSON.stringify(own));
    for (const example of [...examples, ...examples]) addExample(path, example, false);
    const added = read(path);
    for (const example of examples) addExample(path, example, false);
    expect(read(path)).toEqual(added);
    for (const example of examples) removeExample(path, example.name);
    expect(read(path)).toEqual(own);
  });

  it("runs an added example through the dispatcher", async () => {
    const box = sandbox();
    const [example] = examples.filter(({ name }) => name === "github-rate-limit");
    if (example === undefined) throw new Error("the example is missing");
    box.write({});
    addExample(box.env["HOOKLOOM_REGISTRY"] ?? "", example, process.platform === "win32");
    /* The sources stand where the bundles would, so the placeholder path is pointed at them. */
    const registry = readFileSync(box.path("registry.json"), "utf8").replaceAll("/dist/examples/", "/src/examples/bin/").replaceAll('.mjs\\"', '.ts\\"');
    writeFileSync(box.path("registry.json"), registry);
    const response = await box.send("claude", { hook_event_name: "PostToolUse", tool_name: "Bash", tool_input: { command: "gh pr list" }, tool_response: { stderr: "GraphQL: API rate limit exceeded" } });
    expect(response.stdout).toContain("gh api rate_limit");
  });
});
