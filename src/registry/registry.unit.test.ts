import { describe, expect, it } from "vitest";
import { type Harness, eventContract, eventNames, harnesses } from "../events.ts";
import { checkRegistry } from "./check.ts";
import { handlersOf, parseRegistry } from "./schema.ts";

function problems(event: string, harness: Harness, handler: Record<string, unknown>, group: Record<string, unknown> = {}): string[] {
  const registry = parseRegistry({ [event]: [{ harnesses: [harness], ...group, hooks: [{ type: "command", command: "check", ...handler }] }] });

  return checkRegistry(registry).map((problem) => problem.message);
}

describe("registry documents", () => {
  it("reads both document forms identically", () => {
    const events = { PostCompact: [{ harnesses: ["claude", "codex"], matcher: "auto|manual", command: "~/hooks/example", timeout: 5 }] };
    expect(parseRegistry({ $schema: "./schema.json", ...events })).toEqual(parseRegistry({ config: {}, hooks: events }));
  });

  it("merges the shared environment from either form", () => {
    expect(parseRegistry({ env: { A: "1" } }).env).toEqual({ A: "1" });
    expect(parseRegistry({ config: { env: { A: "1" } }, hooks: {} }).env).toEqual({ A: "1" });
  });

  it.each([
    ["events in both places", { hooks: {}, Stop: [] }],
    ["an unknown event", { UnknownEvent: [] }],
    ["an empty command", { Stop: [{ harnesses: ["claude"], command: "", timeout: 5 }] }],
    ["both command and hooks", { Stop: [{ harnesses: ["claude"], command: "x", hooks: [{ type: "command", command: "x" }] }] }],
    ["a repeated harness", { Stop: [{ harnesses: ["claude", "claude"], command: "x" }] }],
    ["a bad variable name", { env: { "BAD-NAME": "x" } }],
    ["a non-string variable", { env: { VALID: 3 } }],
    ["a NUL in a variable", { env: { VALID: "a\0b" } }],
    ["a non-HTTP URL", { Stop: [{ harnesses: ["claude"], hooks: [{ type: "http", url: "ftp://example.com" }] }] }],
    ["command fields on an HTTP handler", { Stop: [{ harnesses: ["claude"], hooks: [{ type: "http", url: "https://example.com", command: "true" }] }] }],
    ["HTTP fields on a command handler", { Stop: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "true", headers: {} }] }] }],
    ["an unknown failure policy", { PreToolUse: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", onFailure: "ignore" }] }] }],
    ["an invalid when pattern", { PostToolUse: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", when: { field: "command", pattern: "(" } }] }] }],
    ["a when without a pattern", { PostToolUse: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", when: { field: "command" } }] }] }],
    ["a zero cache ttl", { SessionStart: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", cache: { ttl: 0 } }] }] }],
    ["an unknown cache field", { SessionStart: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", cache: { ttl: 5, scope: "x" } }] }] }],
    ["a zero repeat window", { UserPromptSubmit: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", repeat: { window_seconds: 0 } }] }] }],
    ["a textual repeat window", { UserPromptSubmit: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", repeat: { window_seconds: "x" } }] }] }],
    ["an empty repeat", { UserPromptSubmit: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", repeat: {} }] }] }],
    ["an unknown repeat field", { UserPromptSubmit: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", repeat: { window_seconds: 5, scope: "x" } }] }] }],
    ["a textual ignore_digits", { UserPromptSubmit: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", repeat: { window_seconds: 5, ignore_digits: "yes" } }] }] }],
  ])("rejects %s", (_name, document) => {
    expect(() => parseRegistry(document)).toThrow();
  });

  it("writes out the single-command shorthand", () => {
    const registry = parseRegistry({ Stop: [{ harnesses: ["claude"], command: "x", timeout: 4 }] });
    expect(registry.events["Stop"]?.flatMap(handlersOf)).toEqual([{ type: "command", command: "x", timeout: 4 }]);
  });
});

describe("registry checks", () => {
  it.each(harnesses.flatMap((harness) => eventNames(harness).map((event) => [harness, event] as const)))("accepts a plain %s %s hook exactly when the plugin registers the event", (harness, event) => {
    expect(problems(event, harness, {}).length === 0).toBe(eventContract(harness, event)?.registeredByPlugin);
  });

  it("rejects an event the harness lacks", () => {
    expect(problems("Elicitation", "codex", {})).toEqual(["codex has no Elicitation event"]);
  });

  it("rejects a matcher where the harness ignores it, and an invalid one", () => {
    expect(problems("Stop", "claude", {}, { matcher: "x" })).toHaveLength(1);
    expect(problems("PreToolUse", "codex", {}, { matcher: "(" })).toHaveLength(1);
  });

  it.each(["args", "asyncRewake", "if", "onFailure", "shell"])("rejects the %s field for Codex", (field) => {
    const values: Record<string, unknown> = { args: [], asyncRewake: true, if: "Bash", onFailure: "block", shell: "bash" };
    expect(problems("PreToolUse", "codex", { [field]: values[field] }).join()).toContain(field);
  });

  it("accepts a Windows command for Codex and refuses it for Claude Code", () => {
    expect(problems("Stop", "codex", { commandWindows: "check.cmd" })).toEqual([]);
    expect(problems("Stop", "claude", { commandWindows: "check.cmd" })).toHaveLength(1);
  });

  it("accepts a failure policy for Claude Code", () => {
    expect(problems("PreToolUse", "claude", { onFailure: "continue" })).toEqual([]);
  });

  it.each(harnesses.flatMap((harness) => eventNames(harness).flatMap((event) => (eventContract(harness, event)?.registeredByPlugin === true ? [[harness, event] as const] : []))))("limits a %s %s handler to what a plugin hook can have", (harness, event) => {
    const limit = eventContract(harness, event)?.maxTimeoutSeconds ?? 0;
    expect(problems(event, harness, { timeout: limit })).toEqual([]);
    expect(problems(event, harness, { timeout: limit + 1 }).join()).toContain("limit");
  });

  it("holds the shutdown limits the harnesses publish", () => {
    const published = { claude: ["SessionEnd"], codex: ["SessionEnd", "Interrupt"] } as const;
    const limits = (["claude", "codex"] as const).flatMap((harness) => published[harness].map((event) => eventContract(harness, event)?.maxTimeoutSeconds));
    expect(limits.join(" ")).toBe("1.5 3 3");
  });

  it.each(["PreToolUse", "Stop", "UserPromptSubmit"])("refuses a cache on %s", (event) => {
    expect(problems(event, "claude", { cache: { ttl: 5 } })).toHaveLength(1);
  });

  it.each(["Stop", "PreToolUse"])("refuses repeat suppression on %s", (event) => {
    expect(problems(event, "claude", { repeat: { window_seconds: 5 } })).toHaveLength(1);
  });

  it("allows repeat suppression on prompt context", () => {
    expect(problems("UserPromptSubmit", "claude", { repeat: { window_seconds: 60.5, ignore_digits: true } })).toEqual([]);
    expect(problems("PreInvocation", "antigravity", { repeat: { window_seconds: 60.5, ignore_digits: true } })).toEqual([]);
  });

  it.each(["args", "async", "asyncRewake", "commandWindows", "if", "onFailure", "shell"])("rejects the %s field for Antigravity", (field) => {
    const values: Record<string, unknown> = { args: [], async: true, asyncRewake: true, commandWindows: "x", if: "Bash", onFailure: "block", shell: "bash" };
    expect(problems("PreToolUse", "antigravity", { [field]: values[field] }).join()).toContain(field);
  });

  it.each([{ cache: { ttl: 5 } }, { repeat: { window_seconds: 5 } }])("refuses %o on a background handler", (feature) => {
    expect(problems("SessionStart", "claude", { async: true, ...feature })).toHaveLength(1);
  });

  it("refuses async together with asyncRewake", () => {
    expect(problems("Stop", "claude", { async: true, asyncRewake: true })).toHaveLength(1);
  });

  it("checks only the harnesses a group selects", () => {
    const registry = parseRegistry({ Stop: [{ harnesses: ["claude", "codex"], hooks: [{ type: "command", command: "x", shell: "bash" }] }] });
    expect(checkRegistry(registry).map((problem) => problem.harness)).toEqual(["codex"]);
    expect(checkRegistry(registry, ["claude"])).toEqual([]);
  });
});
