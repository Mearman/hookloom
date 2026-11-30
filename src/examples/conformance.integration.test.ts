/* Calls the original implementations' test suites made to the examples' parsers and judgements, with what they answered, replayed against these. */
import { readFileSync, writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import { sandbox } from "../../test/support/sandbox.ts";
import { blocked } from "./blocked-fetch.ts";
import { leftOpen } from "./browser-close.ts";
import { checkFile, checkProse } from "./dash/check.ts";
import { publishedTexts } from "./dash/commands.ts";
import { rateLimited } from "./github-rate-limit.ts";
import { toolOutput } from "./hook.ts";
import { commentTargets, unanswered } from "./issue-comment-guard.ts";
import { references } from "./private-references.ts";
import { repositoryChange } from "./repository-metadata.ts";

const from = z.object({ from: z.string() });
const finding = z.object({ line: z.number(), text: z.string(), what: z.enum(["em-dash", "spaced double hyphen"]) });
const commandOutput = from.extend({ command: z.string(), output: z.string() });

const cases = z
  .object({
    blockedFetch: z.array(from.extend({ tool: z.string(), input: z.record(z.string(), z.unknown()), response: z.unknown(), result: z.boolean() })),
    checkFile: z.array(from.extend({ path: z.string(), text: z.string(), result: z.array(finding) })),
    checkProse: z.array(from.extend({ text: z.string(), result: z.array(finding) })),
    commentTargets: z.array(from.extend({ command: z.string(), result: z.array(z.object({ number: z.number(), repository: z.string().optional() })) })),
    leftBrowserOpen: z.array(from.extend({ tools: z.array(z.string()), result: z.boolean() })),
    publishedTexts: z.array(from.extend({ command: z.string(), files: z.record(z.string(), z.string()), result: z.array(z.object({ source: z.string(), text: z.string() })) })),
    rateLimited: z.array(commandOutput.extend({ result: z.object({ subcommand: z.string(), rest: z.boolean() }).nullable() })),
    references: z.array(from.extend({ text: z.string(), owners: z.array(z.string()), result: z.array(z.string()) })),
    repositoryChange: z.array(commandOutput.extend({ result: z.object({ what: z.string(), repository: z.string() }).nullable() })),
    unanswered: z.array(
      from.extend({
        facts: z.object({ repository: z.string(), number: z.number(), currentUser: z.string(), author: z.string(), pullRequest: z.boolean(), commenters: z.array(z.object({ login: z.string(), type: z.string() })) }),
        result: z.boolean(),
      }),
    ),
  })
  .parse(JSON.parse(readFileSync(new URL("../../test/conformance/examples.json", import.meta.url), "utf8")));

describe("the dash guard", () => {
  it.each(cases.checkProse)("reads prose: $from", ({ text, result }) => {
    expect(checkProse(text)).toEqual(result);
  });
  it.each(cases.checkFile)("reads a file: $from, $path", ({ path, text, result }) => {
    expect(checkFile(path, text)).toEqual(result);
  });
  it.each(cases.publishedTexts)("reads a command: $from", ({ command, files, result }) => {
    const box = sandbox();
    for (const [name, content] of Object.entries(files)) writeFileSync(box.path(name), content);
    expect(publishedTexts(command, box.root)).toEqual(result);
  });
});

describe("the nudges", () => {
  it.each(cases.rateLimited)("rate limit: $from", ({ command, output, result }) => {
    expect(rateLimited(command, output) ?? null).toEqual(result);
  });
  it.each(cases.repositoryChange)("repository change: $from", ({ command, output, result }) => {
    expect(repositoryChange(command, output) ?? null).toEqual(result);
  });
  it.each(cases.blockedFetch)("blocked fetch: $from", ({ tool, input, response, result }) => {
    const command = typeof input["command"] === "string" ? input["command"] : undefined;
    expect(blocked(tool, command, toolOutput({ tool_response: response }))).toBe(result);
  });
});

describe("the guards", () => {
  it.each(cases.commentTargets)("comment targets: $from", ({ command, result }) => {
    expect(commentTargets(command)).toEqual(result);
  });
  it.each(cases.unanswered)("an unanswered issue: $from", ({ facts, result }) => {
    expect(unanswered(facts)).toBe(result);
  });
  it.each(cases.references)("references: $from", ({ text, owners, result }) => {
    expect(references(text, owners)).toEqual(result);
  });
  it.each(cases.leftBrowserOpen)("a browser left open: $from", ({ tools, result }) => {
    expect(leftOpen(tools)).toBe(result);
  });
});
