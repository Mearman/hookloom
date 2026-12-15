import { describe, expect, it } from "vitest";
import type { Harness } from "../events.ts";
import { parseRegistry } from "../registry/schema.ts";
import { selectHandlers } from "./select.ts";

const directories = { cwd: "/work", home: "/home/user", settings: "/home/user/.claude" };

function select(event: string, groups: readonly unknown[], payload: Record<string, unknown>, harness: Harness = "claude") {
  return selectHandlers(parseRegistry({ [event]: groups }), { harness, event, payload, directories });
}

const group = (matcher: string, handler: Record<string, unknown> = {}) => ({ harnesses: ["claude", "codex"], matcher, hooks: [{ type: "command", command: "x", ...handler }] });
const monitor = { tool_name: "Monitor", tool_input: { command: "tail -f log", description: "watch", persistent: true } };

describe("selecting handlers", () => {
  it("keeps every handler of a matching group, in order", () => {
    const hooks = [{ type: "command", command: "a", timeout: 30 }, { type: "command", command: "b" }];
    expect(select("Stop", [{ harnesses: ["claude"], hooks }], {}).map(({ handler }) => handler)).toEqual(hooks);
    expect(select("Stop", [{ harnesses: ["claude"], hooks }], {}, "codex")).toEqual([]);
  });

  it("selects an apply_patch call by Codex's aliases", () => {
    expect(select("PreToolUse", [group("Edit|Write")], { tool_name: "apply_patch" }, "codex")).toHaveLength(1);
    expect(select("PreToolUse", [group("Edit|Write")], { tool_name: "apply_patch" })).toHaveLength(0);
  });

  it("ignores a context-window suffix on a model", () => {
    expect(select("PreModelSwitch", [group("claude-opus-5")], { to_model: "claude-opus-5[1m]" })).toHaveLength(1);
  });

  it("fails when a matcher has nothing to compare", () => {
    expect(() => select("PreToolUse", [group("Bash")], {})).toThrow("tool_name");
  });

  it("presents a Monitor command to a Bash matcher as a restricted Bash call", () => {
    const [selection] = select("PreToolUse", [group("Bash")], monitor);
    expect(selection?.input).toMatchObject({ tool_name: "Bash", tool_input: { command: "tail -f log", description: "watch" } });
    expect(selection?.restricted).toBe(true);
  });

  it("gives a matcher naming Monitor the Monitor call", () => {
    const [selection] = select("PreToolUse", [group("Bash|Monitor")], monitor);
    expect(selection?.input).toBe(monitor);
    expect(selection?.restricted).toBe(false);
  });

  it("restricts a Monitor call selected by a Bash rule", () => {
    const [selection] = select("PreToolUse", [group("Bash|Monitor", { if: "Bash(tail *)" })], monitor);
    expect(selection?.input).toBe(monitor);
    expect(selection?.restricted).toBe(true);
  });

  it("does not run a Bash matcher's Monitor rule, a WebSocket watch or a finished Monitor call", () => {
    expect(select("PreToolUse", [group("Bash", { if: "Monitor(tail *)" })], monitor)).toEqual([]);
    expect(select("PreToolUse", [group("Bash")], { tool_name: "Monitor", tool_input: { ws: {} } })).toEqual([]);
    expect(select("PostToolUse", [group("Bash")], monitor)).toEqual([]);
  });

  it("starts a handler only when its when pattern matches", () => {
    const groups = [group("Bash", { when: { field: "command", pattern: "\\bssh\\b" } })];
    const count = (command: string | undefined) => select("PostToolUse", groups, { tool_name: "Bash", tool_input: command === undefined ? {} : { command } }).length;
    expect([count("timeout 5 ssh host true"), count("ls -la"), count("echo sshd"), count(undefined)]).toEqual([1, 0, 0, 0]);
  });

  it("selects Antigravity tool calls by toolCall.name and filters on toolCall.args", () => {
    const groups = [{ harnesses: ["antigravity"], matcher: "run_command", hooks: [{ type: "command", command: "x", when: { field: "CommandLine", pattern: "\\bgit\\b" } }] }];
    expect(select("PreToolUse", groups, { toolCall: { id: "t1", name: "run_command", args: { CommandLine: "git status" } } }, "antigravity")).toHaveLength(1);
    expect(select("PreToolUse", groups, { toolCall: { id: "t2", name: "run_command", args: { CommandLine: "ls -la" } } }, "antigravity")).toEqual([]);
    expect(select("PreToolUse", groups, { toolCall: { id: "t3", name: "view_file", args: { CommandLine: "git status" } } }, "antigravity")).toEqual([]);
  });
});
