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

  it("knows no event the harness does not publish", () => {
    expect(eventContract("codex", "TeammateIdle")).toBeUndefined();
    expect(eventContract("claude", "toString")).toBeUndefined();
  });
});
