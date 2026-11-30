/* The hook files the plugin registers are written by hand; this holds them to the event tables. */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import { type Harness, eventContract, eventNames, harnesses } from "../src/events.ts";

const FILES: Record<Harness, string> = { claude: "hooks.json", codex: "codex.json" };
const handler = z.object({ type: z.literal("command"), command: z.string(), commandWindows: z.string().optional(), timeout: z.number() });
const document = z.object({ hooks: z.record(z.string(), z.tuple([z.strictObject({ hooks: z.tuple([handler]) })])) });
const entries = (harness: Harness) => document.parse(JSON.parse(readFileSync(new URL(`../hooks/${FILES[harness]}`, import.meta.url), "utf8"))).hooks;

describe("the plugin's hook entries", () => {
  it.each(harnesses)("register exactly the %s events a static entry can carry", (harness) => {
    const registered = eventNames(harness).filter((event) => eventContract(harness, event)?.registeredByPlugin === true);
    expect(new Set(Object.keys(entries(harness)))).toEqual(new Set(registered));
  });

  it.each(harnesses)("give each %s entry the longest budget its event allows", (harness) => {
    for (const [event, [group]] of Object.entries(entries(harness))) {
      const maximum = eventContract(harness, event)?.maxTimeoutSeconds ?? 0;
      /* Claude Code's SessionEnd budget cannot be raised from a plugin, so the entry asks for the general one like the rest. */
      expect(group.hooks[0].timeout, event).toBeGreaterThanOrEqual(maximum);
      if (harness === "codex") expect(group.hooks[0].timeout, event).toBe(maximum);
    }
  });

  it.each(harnesses)("run the same %s command on every event, naming nothing outside the plugin", (harness) => {
    const commands = Object.values(entries(harness)).map(([group]) => JSON.stringify([group.hooks[0].command, group.hooks[0].commandWindows]));
    expect(new Set(commands).size).toBe(1);
    expect(commands[0]).toMatch(/PLUGIN_ROOT/u);
    expect(commands[0]).not.toMatch(/~|\/Users\/|\/home\//u);
  });
});
