import { describe, expect, it } from "vitest";
import { listedPlugin } from "./harnesses.ts";

const ours = { id: "hookloom@hookloom", version: "1.0.0", installPath: "/plugins/hookloom", enabled: true };

describe("reading a harness's plugin list", () => {
  it("finds the plugin among Claude Code entries that lack the fields it has", () => {
    const listing = [{ id: "built-in@claude", enabled: true }, ours, { id: "other@market", version: "2", enabled: false }];
    expect(listedPlugin("claude", listing, {})).toEqual({ version: "1.0.0", directory: "/plugins/hookloom" });
  });

  it("finds the plugin among Codex entries that lack the fields it has", () => {
    const listing = { installed: [{ pluginId: "other@market" }, { pluginId: "hookloom@hookloom", version: "1.0.0", enabled: true }], available: [] };
    expect(listedPlugin("codex", listing, { CODEX_HOME: "/codex" })?.version).toBe("1.0.0");
  });

  it("reports a disabled or absent plugin as not installed", () => {
    expect(listedPlugin("claude", [{ ...ours, enabled: false }], {})).toBeUndefined();
    expect(listedPlugin("codex", { installed: [] }, {})).toBeUndefined();
  });

  it("fails on a listing it cannot read", () => {
    expect(() => listedPlugin("claude", { plugins: [] }, {})).toThrow();
    expect(() => listedPlugin("claude", [{ id: "hookloom@hookloom", enabled: true }], {})).toThrow();
  });
});
