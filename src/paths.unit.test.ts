import { homedir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { registryPath } from "./paths.ts";

describe("naming the registry", () => {
  it.each([
    ["~/hooks/registry.json", join(homedir(), "hooks", "registry.json")],
    ["/etc/hookloom/registry.json", "/etc/hookloom/registry.json"],
    ["relative/registry.json", "relative/registry.json"],
    ["~other/registry.json", "~other/registry.json"],
  ])("reads HOOKLOOM_REGISTRY=%s as %s", (value, path) => {
    expect(registryPath({ HOOKLOOM_REGISTRY: value })).toBe(path);
  });

  it("falls back to the configuration directory", () => {
    expect(registryPath({ APPDATA: "/configuration", XDG_CONFIG_HOME: "/configuration" })).toBe(join("/configuration", "hookloom", "registry.json"));
  });
});
