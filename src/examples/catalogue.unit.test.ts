import { describe, expect, it } from "vitest";
import { examples } from "./catalogue.ts";

function starts(name: string, command: string): boolean {
  const patterns = examples.find((example) => example.name === name)?.registrations.flatMap(({ commandPattern }) => commandPattern ?? []) ?? [];

  return patterns.some((pattern) => new RegExp(pattern, "u").test(command));
}

describe("which commands start an advisory example", () => {
  it.each(["cat notes.txt", "grep -rn pattern src", "ls -la"])("starts no fetch nudge for %j", (command) => {
    expect(starts("blocked-fetch", command)).toBe(false);
  });

  it.each(["curl -sI https://example.com", "wget https://example.com", "cd x && curl y"])("starts the fetch nudge for %j", (command) => {
    expect(starts("blocked-fetch", command)).toBe(true);
  });

  it.each(["github-rate-limit", "private-reference-guard", "issue-comment-guard"])("starts %s for a gh command and not an unrelated one", (name) => {
    expect(starts(name, "gh pr view 1")).toBe(true);
    expect(starts(name, "ls -la")).toBe(false);
  });
});
