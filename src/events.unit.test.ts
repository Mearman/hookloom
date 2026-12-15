import { describe, expect, it } from "vitest";
import { GENERAL_TIMEOUT_SECONDS, eventContract, eventNames, harnesses } from "./events.ts";

describe("event contracts", () => {
  it.each(harnesses)("gives every %s event a default within its maximum", (harness) => {
    for (const event of eventNames(harness)) {
      const contract = eventContract(harness, event);
      expect(contract?.defaultTimeoutSeconds).toBeGreaterThan(0);
      expect(contract?.defaultTimeoutSeconds).toBeLessThanOrEqual(contract?.maxTimeoutSeconds ?? 0);
      expect(contract?.maxTimeoutSeconds).toBeLessThanOrEqual(GENERAL_TIMEOUT_SECONDS);
    }
  });

  it("registers every event except those a static plugin entry cannot carry", () => {
    const unregistered = harnesses.flatMap((harness) => eventNames(harness).filter((event) => eventContract(harness, event)?.registeredByPlugin !== true));
    expect(unregistered).toEqual(["FileChanged", "WorktreeCreate", "WorktreeRemove"]);
  });

  it("holds the published default budgets that differ from the general one", () => {
    const shorter = harnesses.flatMap((harness) =>
      eventNames(harness).flatMap((event) => {
        const seconds = eventContract(harness, event)?.defaultTimeoutSeconds ?? GENERAL_TIMEOUT_SECONDS;

        return seconds === GENERAL_TIMEOUT_SECONDS ? [] : [`${harness} ${event} ${String(seconds)}`];
      }),
    );
    expect(new Set(shorter)).toEqual(
      new Set([
        "claude UserPromptSubmit 30",
        "claude MessageDisplay 10",
        "claude PreModelSwitch 30",
        "claude PostModelSwitch 30",
        "claude SessionEnd 1.5",
        "codex Interrupt 1",
        "codex SessionEnd 1",
        "antigravity SessionStart 30",
        "antigravity PreToolUse 30",
        "antigravity PostToolUse 30",
        "antigravity PreInvocation 30",
        "antigravity PostInvocation 30",
        "antigravity Stop 30",
      ]),
    );
  });

  it("knows no event the harness does not publish", () => {
    expect(eventContract("codex", "TeammateIdle")).toBeUndefined();
    expect(eventContract("antigravity", "UserPromptSubmit")).toBeUndefined();
    expect(eventContract("antigravity", "PreInvocation")?.decides).toBe(true);
    expect(eventContract("claude", "toString")).toBeUndefined();
  });
});
