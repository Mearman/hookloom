import { describe, expect, it } from "vitest";
import { installCommands, listedPlugin, nativeHookFiles, programName } from "./harnesses.ts";

const ours = { id: "hookloom@hookloom", version: "1.0.0", installPath: "/plugins/hookloom", enabled: true };
const antigravityOurs = { name: "hookloom", version: "1.0.0", path: "/gemini/plugins/hookloom", enabled: true };

describe("reading a harness's plugin list", () => {
  it("finds the plugin among Claude Code entries that lack the fields it has", () => {
    const listing = [{ id: "built-in@claude", enabled: true }, ours, { id: "other@market", version: "2", enabled: false }];
    expect(listedPlugin("claude", listing, {})).toEqual({ version: "1.0.0", directory: "/plugins/hookloom" });
  });

  it("finds the plugin among Codex entries that lack the fields it has", () => {
    const listing = { installed: [{ pluginId: "other@market" }, { pluginId: "hookloom@hookloom", version: "1.0.0", enabled: true }], available: [] };
    expect(listedPlugin("codex", listing, { CODEX_HOME: "/codex" })?.version).toBe("1.0.0");
  });

  it("finds the plugin among Antigravity entries", () => {
    const listing = [{ name: "swarm", enabled: true }, antigravityOurs];
    expect(listedPlugin("antigravity", listing, {})).toEqual({ version: "1.0.0", directory: "/gemini/plugins/hookloom" });
  });

  it("reports a disabled or absent plugin as not installed", () => {
    expect(listedPlugin("claude", [{ ...ours, enabled: false }], {})).toBeUndefined();
    expect(listedPlugin("codex", { installed: [] }, {})).toBeUndefined();
    expect(listedPlugin("antigravity", [{ ...antigravityOurs, enabled: false }], {})).toBeUndefined();
  });

  it("fails on a listing it cannot read", () => {
    expect(() => listedPlugin("claude", { plugins: [] }, {})).toThrow();
    expect(() => listedPlugin("claude", [{ id: "hookloom@hookloom", enabled: true }], {})).toThrow();
    expect(() => listedPlugin("antigravity", { plugins: [] }, {})).toThrow();
  });

  it("maps Antigravity to the agy program, config hooks file and plugin install source", () => {
    expect(programName("antigravity")).toBe("agy");
    expect(nativeHookFiles({ ANTIGRAVITY_CONFIG_DIR: "/agy-config" }).antigravity).toMatch(/[/\\]agy-config[/\\]hooks\.json$/u);
    expect(installCommands("antigravity", "https://github.com/Mearman/hookloom")).toEqual([["plugin", "install", "https://github.com/Mearman/hookloom"]]);
  });
});
