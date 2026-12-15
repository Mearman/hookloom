/* The hook files the plugin registers are written by hand; this holds them to the event tables. */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import { type Harness, eventContract, eventNames, harnesses } from "../src/events.ts";

const FILES: Record<Exclude<Harness, "antigravity">, string> = { claude: "hooks.json", codex: "codex.json" };
const handlerSchema = z.object({ type: z.literal("command"), command: z.string(), commandWindows: z.string().optional(), timeout: z.number() });
type HandlerEntry = z.infer<typeof handlerSchema>;
const claudeOrCodex = z.object({ hooks: z.record(z.string(), z.tuple([z.strictObject({ hooks: z.tuple([handlerSchema]) })])) });
const antigravityToolGroup = z.strictObject({ matcher: z.literal("*"), hooks: z.tuple([handlerSchema]) });
const antigravityEvent = z.union([z.tuple([handlerSchema]), z.tuple([antigravityToolGroup])]);
const antigravityDocument = z.object({ hookloom: z.record(z.string(), antigravityEvent) });
const ANTIGRAVITY_TOOL_EVENTS: ReadonlySet<string> = new Set(["PreToolUse", "PostToolUse"]);

function entries(harness: Harness): Record<string, readonly HandlerEntry[]> {
  if (harness === "antigravity") {
    const parsed = antigravityDocument.parse(JSON.parse(readFileSync(new URL("../hooks.json", import.meta.url), "utf8"))).hookloom;

    return Object.fromEntries(
      Object.entries(parsed).map(([event, [entry]]) => {
        if ("hooks" in entry) {
          expect(ANTIGRAVITY_TOOL_EVENTS.has(event), event).toBe(true);

          return [event, entry.hooks];
        }
        expect(ANTIGRAVITY_TOOL_EVENTS.has(event), event).toBe(false);

        return [event, [entry]];
      }),
    );
  }
  const parsed = claudeOrCodex.parse(JSON.parse(readFileSync(new URL(`../hooks/${FILES[harness]}`, import.meta.url), "utf8"))).hooks;

  return Object.fromEntries(Object.entries(parsed).map(([event, [group]]) => [event, group.hooks]));
}

describe("the plugin's hook entries", () => {
  it.each(harnesses)("register exactly the %s events a static entry can carry", (harness) => {
    const registered = eventNames(harness).filter((event) => eventContract(harness, event)?.registeredByPlugin === true);
    expect(new Set(Object.keys(entries(harness)))).toEqual(new Set(registered));
  });

  it.each(harnesses)("give each %s entry the longest budget its event allows", (harness) => {
    for (const [event, [handler]] of Object.entries(entries(harness))) {
      const maximum = eventContract(harness, event)?.maxTimeoutSeconds ?? 0;
      /* Claude Code's SessionEnd budget cannot be raised from a plugin, so the entry asks for the general one like the rest. */
      expect(handler?.timeout, event).toBeGreaterThanOrEqual(maximum);
      if (harness === "codex") expect(handler?.timeout, event).toBe(maximum);
    }
  });

  it.each(harnesses)("run the same %s command on every event, naming nothing outside the plugin", (harness) => {
    const commands = Object.values(entries(harness)).map(([handler]) => JSON.stringify([handler?.command, handler?.commandWindows]));
    expect(new Set(commands).size).toBe(1);
    if (harness === "antigravity") {
      expect(commands[0]).toMatch(/\.\/launcher\/hook\.sh/u);
      expect(commands[0]).toMatch(/\.\/dist\/dispatcher\.mjs/u);
      expect(commands[0]).not.toMatch(/PLUGIN_ROOT/u);
    } else {
      expect(commands[0]).toMatch(/PLUGIN_ROOT/u);
    }
    expect(commands[0]).not.toMatch(/~|\/Users\/|\/home\//u);
  });
});
