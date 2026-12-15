import { describe, expect, it } from "vitest";
import { describeHandler, planImport } from "./plan.ts";

const command = (extra: Record<string, unknown> = {}) => ({ type: "command", command: "check", ...extra });

function reasons(harness: "claude" | "codex", event: string, handler: Record<string, unknown>, matcher?: string): string[] {
  return planImport(harness, { [event]: [{ ...(matcher === undefined ? {} : { matcher }), hooks: [handler] }] }).staying.map((entry) => entry.reason);
}

describe("planning an import", () => {
  it("moves command and HTTP hooks, keeping their matcher and options", () => {
    const hooks = [command({ timeout: 5, statusMessage: "x" }), { type: "http", url: "https://example.com/hook" }];
    const plan = planImport("claude", { PreToolUse: [{ matcher: "Bash", hooks }] });
    expect(plan.moved).toEqual([{ event: "PreToolUse", group: { harnesses: ["claude"], matcher: "Bash", hooks } }]);
    expect(plan.remaining).toEqual({});
    expect(plan.staying).toEqual([]);
  });

  it("splits a group, leaving what cannot move where it was", () => {
    const prompt = { type: "prompt", prompt: "ok?" };
    const plan = planImport("claude", { Stop: [{ hooks: [command(), prompt] }] });
    expect(plan.moved.map(({ group }) => group)).toEqual([{ harnesses: ["claude"], hooks: [command()] }]);
    expect(plan.remaining).toEqual({ Stop: [{ hooks: [prompt] }] });
  });

  it("keeps events in order and untouched groups as they were", () => {
    const unknown = { hooks: [command()], note: "mine" };
    expect(planImport("claude", { Stop: [unknown] }).remaining).toEqual({ Stop: [unknown] });
  });

  it.each(["prompt", "agent", "mcp_tool"])("leaves %s hooks native", (type) => {
    expect(reasons("claude", "PreToolUse", { type })).toEqual(["hookloom runs command and HTTP hooks only"]);
  });

  it.each([
    ["claude", "FileChanged", command(), "does not register"],
    ["claude", "WorktreeCreate", command(), "does not register"],
    ["claude", "SessionEnd", command({ timeout: 30 }), "limit"],
    ["claude", "Stop", command({ asyncRewake: true }), "asyncRewake"],
    ["claude", "NoSuchEvent", command(), "does not know"],
    ["claude", "Stop", command({ once: true }), "field"],
    ["codex", "Interrupt", command({ timeout: 4 }), "limit"],
  ] as const)("leaves a %s %s hook native: %o", (harness, event, handler, reason) => {
    expect(reasons(harness, event, handler).join()).toContain(reason);
  });

  it("leaves a model switch matcher native but moves one without", () => {
    expect(reasons("claude", "PreModelSwitch", command(), "claude-opus-5")).toHaveLength(1);
    expect(reasons("claude", "PreModelSwitch", command())).toEqual([]);
  });

  it("drops a matcher where the harness ignores it", () => {
    expect(planImport("claude", { Stop: [{ matcher: "x", hooks: [command()] }] }).moved[0]?.group).not.toHaveProperty("matcher");
  });

  it("describes a handler without its headers or URL path", () => {
    expect(describeHandler({ type: "http", url: "https://example.com/secret-path", headers: { Authorization: "x" } })).toBe("http hook to example.com");
  });

  it("refuses a hooks object it cannot read", () => {
    expect(() => planImport("claude", { Stop: "x" })).toThrow(TypeError);
    expect(() => planImport("antigravity", { reminder: { PreInvocation: "x" } })).toThrow(TypeError);
  });

  it("plans Antigravity named hooks, defaulting omitted type and keeping disabled specs", () => {
    const plan = planImport("antigravity", {
      lint: { PostToolUse: [{ matcher: "run_command", hooks: [{ command: "./lint.sh", timeout: 10 }] }] },
      reminder: { enabled: true, PreInvocation: [{ command: "./remind.sh" }] },
      gate: { enabled: false, PreToolUse: [{ matcher: "*", hooks: [{ command: "./gate.sh" }] }] },
    });
    expect(plan.moved).toEqual([
      { event: "PostToolUse", group: { harnesses: ["antigravity"], matcher: "run_command", hooks: [{ type: "command", command: "./lint.sh", timeout: 10 }] } },
      { event: "PreInvocation", group: { harnesses: ["antigravity"], hooks: [{ type: "command", command: "./remind.sh" }] } },
    ]);
    expect(plan.remaining).toEqual({
      gate: { enabled: false, PreToolUse: [{ matcher: "*", hooks: [{ command: "./gate.sh" }] }] },
    });
    expect(plan.staying.map((item) => item.reason)).toEqual(["the hook is disabled"]);
  });
});
