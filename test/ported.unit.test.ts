/* The record of what became of every test in the implementation this package was ported from: carried over (with the test that now holds the behaviour), superseded by this design, or omitted with its behaviour. This holds each carried-over entry to a test that exists. */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { z } from "zod";

const entry = z.union([z.strictObject({ in: z.string(), as: z.string() }), z.strictObject({ superseded: z.string().min(1) }), z.strictObject({ omitted: z.string().min(1) })]);
const record = z.record(z.string(), z.record(z.string(), entry)).parse(JSON.parse(readFileSync(new URL("ported.json", import.meta.url), "utf8")));
const carried = Object.entries(record).flatMap(([suite, tests]) => Object.entries(tests).flatMap(([name, kept]) => ("in" in kept ? [{ suite, name, file: kept.in, title: kept.as }] : [])));

describe("the ported tests", () => {
  it.each(carried)("$suite $name is held by a test in $file", ({ file, title }) => {
    const source = readFileSync(new URL(`../${file}`, import.meta.url), "utf8");
    expect(source.includes(JSON.stringify(title)) || source.includes(`"${title}"`) || source.includes(`'${title}'`)).toBe(true);
  });
});
