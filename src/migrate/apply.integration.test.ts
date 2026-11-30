import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import { type Locations, apply, plan, rollback } from "./apply.ts";
import { LockedError } from "../lock.ts";

const NOW = new Date("2000-01-01T00:00:00.000Z");
const both = ["claude", "codex"] as const;
const mine = { hooks: [{ type: "command", command: "mine" }] };
const prompt = { hooks: [{ type: "prompt", prompt: "ok?" }] };

function setup() {
  const box = sandbox();
  const locations: Locations = { state: box.path("state"), registry: box.path("registry.json"), native: { claude: box.path("settings.json"), codex: box.path("hooks.json") } };
  /* Formatting a person might choose, which an exact restore has to reproduce. */
  const settings = `{ "model": "example",\n  "hooks": ${JSON.stringify({ Stop: [mine, prompt] })} }\n`;
  const codex = JSON.stringify({ hooks: { Stop: [mine] } });
  writeFileSync(locations.native.claude, settings);
  writeFileSync(locations.native.codex, codex);
  const read = (path: string): unknown => JSON.parse(readFileSync(path, "utf8"));

  return { box, locations, settings, codex, read };
}

describe("applying a migration", () => {
  it("changes nothing while planning", () => {
    const { locations, settings } = setup();
    expect(plan(locations, both).plans.map(({ moved }) => moved.length)).toEqual([1, 1]);
    expect(readFileSync(locations.native.claude, "utf8")).toBe(settings);
    expect(existsSync(locations.registry)).toBe(false);
  });

  it("moves hooks into the registry and keeps every other setting", () => {
    const { locations, read } = setup();
    apply(locations, both, NOW);
    expect(read(locations.native.claude)).toEqual({ model: "example", hooks: { Stop: [prompt] } });
    expect(read(locations.native.codex)).toEqual({ hooks: {} });
    expect(read(locations.registry)).toMatchObject({ hooks: { Stop: [{ harnesses: ["claude"], ...mine }, { harnesses: ["codex"], ...mine }] } });
  });

  it("does nothing a second time", () => {
    const { locations } = setup();
    apply(locations, both, NOW);
    expect(apply(locations, both, new Date())).toBeUndefined();
  });

  it("adds to an existing registry in either form without duplicating a group", () => {
    for (const registry of [{ hooks: { Stop: [{ harnesses: ["claude"], ...mine }] } }, { Stop: [{ harnesses: ["claude"], ...mine }] }]) {
      const { locations, read } = setup();
      writeFileSync(locations.registry, JSON.stringify(registry));
      apply(locations, ["claude"], NOW);
      expect(read(locations.registry)).toEqual(registry);
    }
  });

  it("restores every file byte for byte, and removes a registry it created", () => {
    const { locations, settings, codex } = setup();
    const name = apply(locations, both, NOW);
    expect(rollback(locations).name).toBe(name);
    expect(readFileSync(locations.native.claude, "utf8")).toBe(settings);
    expect(readFileSync(locations.native.codex, "utf8")).toBe(codex);
    expect(existsSync(locations.registry)).toBe(false);
    expect(() => rollback(locations)).toThrow("no migration");
  });

  it("keeps changes made since and undoes only the migration", () => {
    const { locations, read } = setup();
    apply(locations, ["claude"], NOW);
    writeFileSync(locations.native.claude, JSON.stringify({ model: "changed", hooks: { Stop: [prompt] } }));
    const later = { harnesses: ["claude"], command: "added later" };
    const registry = JSON.parse(readFileSync(locations.registry, "utf8")) as { hooks: { Stop: unknown[] } };
    registry.hooks.Stop.push(later);
    writeFileSync(locations.registry, JSON.stringify(registry));
    expect(rollback(locations).files.map(({ how }) => how)).toEqual(["merged", "merged"]);
    expect(read(locations.native.claude)).toEqual({ model: "changed", hooks: { Stop: [prompt, mine] } });
    expect(read(locations.registry)).toMatchObject({ hooks: { Stop: [later] } });
  });

  it("rolls back an interrupted migration that wrote only some files", () => {
    const { locations, settings, codex } = setup();
    apply(locations, both, NOW);
    writeFileSync(locations.native.codex, codex);
    const files = rollback(locations).files;
    expect(files.map(({ how }) => how)).toEqual(["restored", "restored", "untouched"]);
    expect(readFileSync(locations.native.claude, "utf8")).toBe(settings);
  });

  it("refuses to run while another migration holds the lock", () => {
    const { locations } = setup();
    mkdirSync(join(locations.state, "lock"), { recursive: true });
    expect(() => apply(locations, both, NOW)).toThrow(LockedError);
  });

  it("writes nothing when the result would not run", () => {
    const { locations, settings } = setup();
    writeFileSync(locations.registry, JSON.stringify({ Stop: [{ harnesses: ["claude"], hooks: [{ type: "command", command: "x", cache: { ttl: 5 } }] }] }));
    expect(() => apply(locations, ["claude"], NOW)).toThrow("would not run");
    expect(readFileSync(locations.native.claude, "utf8")).toBe(settings);
  });
});
