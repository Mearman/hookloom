/* npm rewrites a manifest it does not like while publishing, with a warning; these hold the manifest to the form it publishes unchanged. */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { z } from "zod";

const manifest = z.object({ bin: z.record(z.string(), z.string()) }).parse(JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")));

describe("the package manifest", () => {
  it.each(Object.entries(manifest.bin))("names the %s program as npm records it", (_name, path) => {
    expect(path).not.toMatch(/^\.?\//u);
  });
});
