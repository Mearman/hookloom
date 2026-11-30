import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import { harnesses } from "./events.ts";
import { matchesMatcher } from "./matcher.ts";

const cases = z
  .array(z.strictObject({ harness: z.enum(harnesses), event: z.string(), matcher: z.string(), values: z.array(z.string()).min(1), expected: z.boolean(), why: z.string() }))
  .parse(JSON.parse(readFileSync(new URL("../test/conformance/matchers.json", import.meta.url), "utf8")));

describe("matcher conformance", () => {
  it.each(cases)("$harness $event $matcher on $values: $why", ({ harness, event, matcher, values, expected }) => {
    expect(matchesMatcher(harness, event, matcher, values)).toBe(expected);
  });
});
