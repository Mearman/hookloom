/* Guards the public repository against details of the machine it was written on. */
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/* A home directory spelt out, which only ever describes one person's machine. Built from parts so this file does not match itself. */
const homeDirectory = new RegExp(["/(?:Users|home)", "/(?!runner\\b|user\\b|me\\b)[a-z][a-z0-9_-]*/"].join(""), "u");

const tracked = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" }).split("\0").filter((file) => file !== "" && file !== "pnpm-lock.yaml");

describe("published files", () => {
  it("name no home directory of a real person", () => {
    const offenders = tracked.filter((file) => homeDirectory.test(readFileSync(file, "utf8")));
    expect(offenders).toEqual([]);
  });
});
