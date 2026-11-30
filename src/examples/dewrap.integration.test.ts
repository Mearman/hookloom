/* Every call the original implementation's test suite made, with what it answered, replayed against this one. */
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import { sandbox } from "../../test/support/sandbox.ts";
import { hook } from "./dewrap.ts";
import { rejoinBlockComments, rejoinLineComments } from "./dewrap/comments.ts";
import { isDocstringPosition, rejoinDocstrings } from "./dewrap/docstrings.ts";
import { frontmatterEnd, insideFence, insideFrontmatter, rejoin } from "./dewrap/file.ts";
import { type Rejoined, contentWords, looksLikeCode } from "./dewrap/lines.ts";
import { rejoinMarkdown } from "./dewrap/markdown.ts";
import { verbatimLines } from "./dewrap/verbatim.ts";

const base = z.object({ from: z.string() });
const text = base.extend({ text: z.string() });
const rejoined = text.extend({ result: z.string(), changed: z.number() });
const found = text.extend({ needle: z.string(), result: z.boolean() });
const program = base.extend({
  tool: z.string().nullish(),
  input: z.record(z.string(), z.unknown()),
  response: z.unknown().optional(),
  files: z.array(z.object({ path: z.string(), before: z.string(), after: z.string() })),
  output: z.string(),
});

const cases = z
  .object({
    dewrap_markdown: z.array(rejoined),
    dewrap_comments: z.array(rejoined.extend({ prefix: z.string(), verbatim: z.array(z.number()) })),
    dewrap_block_comments: z.array(rejoined.extend({ verbatim: z.array(z.number()) })),
    dewrap_docstrings: z.array(rejoined),
    _dewrap_fragment: z.array(rejoined.extend({ extension: z.string() })),
    verbatim_lines: z.array(text.extend({ extension: z.string(), result: z.array(z.number()) })),
    looks_like_code: z.array(text.extend({ result: z.boolean() })),
    content_words: z.array(text.extend({ result: z.array(z.string()) })),
    _is_docstring_position: z.array(base.extend({ text: z.string().nullable(), result: z.boolean() })),
    _any_occurrence_inside_fence: z.array(found),
    _any_occurrence_inside_frontmatter: z.array(found),
    _frontmatter_end_offset: z.array(text.extend({ result: z.number().nullable() })),
    program: z.array(program),
  })
  .parse(JSON.parse(readFileSync(new URL("../../test/conformance/dewrap.json", import.meta.url), "utf8")));

const expectRejoined = (actual: Rejoined, expected: z.infer<typeof rejoined>) => {
  expect(actual).toEqual({ text: expected.result, changed: expected.changed });
};

describe("rejoining text", () => {
  it.each(cases.dewrap_markdown)("Markdown: $from", (expected) => {
    expectRejoined(rejoinMarkdown(expected.text), expected);
  });
  it.each(cases.dewrap_comments)("line comments: $from", (expected) => {
    expectRejoined(rejoinLineComments(expected.text, expected.prefix, new Set(expected.verbatim)), expected);
  });
  it.each(cases.dewrap_block_comments)("block comments: $from", (expected) => {
    expectRejoined(rejoinBlockComments(expected.text, new Set(expected.verbatim)), expected);
  });
  it.each(cases.dewrap_docstrings)("docstrings: $from", (expected) => {
    expectRejoined(rejoinDocstrings(expected.text), expected);
  });
  it.each(cases._dewrap_fragment)("a fragment: $from", (expected) => {
    expectRejoined(rejoin(expected.text, expected.extension), expected);
  });
});

describe("recognising text", () => {
  it.each(cases.verbatim_lines)("verbatim lines: $from", ({ text: source, extension, result }) => {
    expect([...verbatimLines(source, extension)].toSorted((left, right) => left - right)).toEqual(result);
  });
  it.each(cases.looks_like_code)("code in a comment ($from): $text", ({ text: source, result }) => {
    expect(looksLikeCode(source)).toBe(result);
  });
  it.each(cases.content_words)("content words: $from", ({ text: source, result }) => {
    expect(contentWords(source)).toEqual(result);
  });
  it.each(cases._is_docstring_position)("a docstring position: $from", ({ text: previous, result }) => {
    expect(isDocstringPosition(previous ?? undefined)).toBe(result);
  });
  it.each(cases._any_occurrence_inside_fence)("inside a fence: $from", ({ text: source, needle, result }) => {
    expect(insideFence(source, needle)).toBe(result);
  });
  it.each(cases._any_occurrence_inside_frontmatter)("inside frontmatter: $from", ({ text: source, needle, result }) => {
    expect(insideFrontmatter(source, needle)).toBe(result);
  });
  it.each(cases._frontmatter_end_offset)("the end of frontmatter: $from", ({ text: source, result }) => {
    expect(frontmatterEnd(source) ?? null).toBe(result);
  });
});

describe("the hook", () => {
  it.each(cases.program)("$from", async ({ tool, input, response, files, output }) => {
    const box = sandbox();
    for (const file of files) {
      mkdirSync(dirname(join(box.root, file.path)), { recursive: true });
      writeFileSync(join(box.root, file.path), file.before);
    }
    const [first] = files;
    const toolInput = typeof input["command"] === "string" || first === undefined ? input : { ...input, file_path: join(box.root, first.path) };
    const answer = await hook({ tool_name: tool, tool_input: toolInput, tool_response: response, cwd: box.root }, "claude");
    for (const file of files) expect(readFileSync(join(box.root, file.path), "utf8")).toBe(file.after);
    const expected = output.trim() === "" ? undefined : (z.object({ systemMessage: z.string() }).parse(JSON.parse(output)).systemMessage);
    expect(answer?.["systemMessage"]).toBe(expected);
  });

  it("keeps a file's Windows line endings", async () => {
    const box = sandbox();
    writeFileSync(box.path("a.md"), "one\r\ntwo\r\n");
    await hook({ tool_name: "Write", tool_input: { file_path: box.path("a.md") } }, "claude");
    expect(box.text("a.md")).toBe("one two\r\n");
  });
});
