import { describe, expect, it } from "vitest";
import { type Outcome, combine } from "./combine.ts";
import { type Result, silent } from "./result.ts";

const outcome = (result: Partial<Result>, extra: Partial<Outcome> = {}): Outcome => ({ result: { ...silent, ...result }, background: false, restricted: false, ...extra });
const json = (value: unknown, extra: Partial<Outcome> = {}) => outcome({ stdout: JSON.stringify(value) }, extra);
const permission = (permissionDecision: string, reason: string, more: Record<string, unknown> = {}) => ({ hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision, permissionDecisionReason: reason, ...more } });
const parsed = (stdout: string): unknown => JSON.parse(stdout);

describe("combining results", () => {
  it.each([
    ["allow", "ask"],
    ["ask", "defer"],
    ["defer", "deny"],
    ["allow", "deny"],
  ])("lets %s yield to %s, keeping only the winning reason", (weaker, stronger) => {
    for (const pair of [[weaker, stronger], [stronger, weaker]]) {
      const response = combine("claude", "PreToolUse", pair.map((decision) => json(permission(decision, decision))));
      expect(parsed(response.stdout)).toEqual(permission(stronger, stronger));
    }
  });

  it("denies a permission request if any handler does", () => {
    const request = (behavior: string) => json({ hookSpecificOutput: { hookEventName: "PermissionRequest", decision: { behavior } } });
    expect(combine("claude", "PermissionRequest", [request("deny"), request("allow")]).stdout).toContain('"deny"');
  });

  it("replaces a rewritten input whole", () => {
    const response = combine("claude", "PreToolUse", [json(permission("allow", "a", { updatedInput: { a: 1 } })), json(permission("allow", "a", { updatedInput: { b: 2 } }))]);
    expect(response.stdout).toContain('"updatedInput":{"b":2}');
  });

  it("stops if any handler asks to", () => {
    expect(parsed(combine("claude", "Stop", [json({ continue: true }), json({ continue: false, stopReason: "done" })]).stdout)).toEqual({ continue: false, stopReason: "done" });
  });

  it("joins context and plain text", () => {
    const context = json({ hookSpecificOutput: { hookEventName: "SessionStart", additionalContext: "one" } });
    expect(combine("claude", "SessionStart", [context, outcome({ stdout: "two\n" })]).stdout).toContain('"additionalContext":"one\\ntwo"');
    expect(combine("claude", "SessionStart", [outcome({ stdout: "a\n" }), outcome({ stdout: "b\n" })]).stdout).toBe("a\nb\n");
  });

  it("drops plain text beside JSON on an event that ignores it", () => {
    expect(combine("claude", "PreToolUse", [json(permission("deny", "no")), outcome({ stdout: "debug" })]).stdout).not.toContain("debug");
  });

  it("blocks with the blocking handlers' messages", () => {
    const response = combine("claude", "PreToolUse", [json(permission("allow", "ok")), outcome({ code: 2, stderr: "blocked\n" })]);
    expect(response).toEqual({ code: 2, stdout: "", stderr: "blocked\n" });
  });

  it("keeps a denial when another handler fails", () => {
    const response = combine("claude", "PreToolUse", [json(permission("deny", "no")), outcome({ code: 1, stderr: "crash\n" })]);
    expect(response.code).toBe(0);
    expect(response.stdout).toContain('"deny"');
  });

  it("reports a failure when nothing else was said", () => {
    expect(combine("claude", "PreToolUse", [outcome({ code: 3, stderr: "crash\n" })])).toEqual({ code: 3, stdout: "", stderr: "crash\n" });
  });

  it.each([
    ["exits abnormally", { code: 1 }],
    ["times out", { code: 124, failed: true, timedOut: true }],
    ["prints unreadable JSON", { stdout: "{oops" }],
  ])("blocks a tool call when a handler told to block %s", (_name, result) => {
    expect(combine("claude", "PreToolUse", [outcome(result, { onFailure: "block" })]).code).toBe(2);
    expect(combine("claude", "PreToolUse", [outcome(result)]).code).not.toBe(2);
  });

  it("lets a blocking verdict stand under a continue policy", () => {
    expect(combine("claude", "PreToolUse", [outcome({ code: 2, stderr: "no" }, { onFailure: "continue" })]).code).toBe(2);
    expect(combine("claude", "PreToolUse", [outcome({ code: 1 }, { onFailure: "continue" })]).code).toBe(0);
  });

  it("denies a permission request whose handler fails", () => {
    const response = combine("claude", "PermissionRequest", [outcome({ code: 1, stderr: "x" }, { onFailure: "block" })]);
    expect(response.stdout).toContain('"behavior":"deny"');
  });

  it.each(["Stop", "SubagentStop", "TaskCompleted", "TeammateIdle"])("ignores a block policy on %s", (event) => {
    expect(combine("claude", event, [outcome({ code: 1 }, { onFailure: "block" })]).code).toBe(1);
  });

  it("blocks a model switch that times out", () => {
    expect(combine("claude", "PreModelSwitch", [outcome({ code: 124, failed: true, timedOut: true })]).code).toBe(2);
  });

  it("ignores a restricted handler's permission and rewritten input but not its denial", () => {
    const allowed = json(permission("allow", "ok", { updatedInput: { a: 1 } }), { restricted: true });
    expect(combine("claude", "PreToolUse", [allowed]).stdout).not.toMatch(/allow|updatedInput/u);
    expect(combine("claude", "PreToolUse", [json(permission("deny", "no"), { restricted: true })]).stdout).toContain('"deny"');
  });

  it.each([
    ["allow", "ask"],
    ["ask", "force_ask"],
    ["force_ask", "deny"],
  ])("combines Antigravity PreToolUse decisions from %s to %s with exit 0", (weaker, stronger) => {
    const response = combine("antigravity", "PreToolUse", [
      json({ decision: weaker, reason: "weaker", permissionOverrides: ["a"], overwrite: { CommandLine: "ls", Cwd: "/a" } }),
      json({ decision: stronger, reason: "stronger", permissionOverrides: ["a", "b"], overwrite: { CommandLine: "ls -la" } }),
      outcome({ code: 1, stderr: "boom\n" }),
    ]);
    expect(response.code).toBe(0);
    expect(parsed(response.stdout)).toEqual({
      decision: stronger,
      reason: "stronger",
      permissionOverrides: ["a", "b"],
      overwrite: { CommandLine: "ls -la", Cwd: "/a" },
    });
  });

  it("normalises Antigravity legacy PreToolUse deny fields", () => {
    const response = combine("antigravity", "PreToolUse", [json({ allowTool: false, denyReason: "legacy block" })]);
    expect(response.code).toBe(0);
    expect(parsed(response.stdout)).toEqual({ decision: "deny", reason: "legacy block" });
  });

  it("uses the last Antigravity PostToolUse overwriteResult and ignores empty outputs", () => {
    const response = combine("antigravity", "PostToolUse", [json({}), json({ overwriteResult: "first" }), json({ overwriteResult: "" })]);
    expect(response.code).toBe(0);
    expect(parsed(response.stdout)).toEqual({ overwriteResult: "" });
    expect(combine("antigravity", "PostToolUse", [json({})])).toEqual({ code: 0, stdout: "", stderr: "" });
  });

  it("concatenates injectSteps and takes the strictest terminationBehavior on Antigravity invocations", () => {
    const step1 = { systemMessage: { systemMessage: "one" } };
    const step2 = { userMessage: "two" };
    const pre = combine("antigravity", "PreInvocation", [json({ injectSteps: [step1] }), json({ injectSteps: [step2], terminationBehavior: "terminate" })]);
    expect(pre.code).toBe(0);
    expect(parsed(pre.stdout)).toEqual({ injectSteps: [step1, step2], terminationBehavior: "terminate" });
    const post = combine("antigravity", "PostInvocation", [json({ terminationBehavior: "force_continue" }), json({ terminationBehavior: "terminate" })]);
    expect(post.code).toBe(0);
    expect(parsed(post.stdout)).toEqual({ terminationBehavior: "terminate" });
    const session = combine("antigravity", "SessionStart", [json({ injectSteps: [step1] }), json({ injectSteps: [step2] })]);
    expect(session.code).toBe(0);
    expect(parsed(session.stdout)).toEqual({ injectSteps: [step1, step2] });
  });

  it("combines Antigravity Stop continue decisions and deduplicates reasons", () => {
    const response = combine("antigravity", "Stop", [
      json({ decision: "allow" }),
      json({ decision: "continue", reason: "keep going" }),
      json({ decision: "continue", reason: "keep going" }),
      json({ decision: "continue", reason: "check tests" }),
    ]);
    expect(response.code).toBe(0);
    expect(parsed(response.stdout)).toEqual({ decision: "continue", reason: "keep going\ncheck tests" });
  });
});
