/* Patch semantics: what a Codex apply_patch call leaves in each file. */
import { writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import { patchChanges } from "./codex-patch.ts";

/* Written as a code point so that this file stays plain. */
const EM_DASH = String.fromCodePoint(Number.parseInt("2014", 16));
const patch = (...body: readonly string[]) => ["*** Begin Patch", ...body, "*** End Patch", ""].join("\n");
const update = (...body: readonly string[]) => patch("*** Update File: a.md", ...body);

function apply(before: string | undefined, text: string) {
  const box = sandbox();
  if (before !== undefined) writeFileSync(box.path("a.md"), before);

  return patchChanges(text, box.root);
}

const result = (before: string, text: string) => apply(before, text)[0]?.after;

describe("rebuilding a patched file", () => {
  it("applies later operations on a path to the earlier result", () => {
    expect(apply(undefined, patch("*** Add File: a.md", "+old", "*** Update File: a.md", "@@", "-old", "+new"))).toEqual([
      { path: "a.md", before: "", after: "old\n" },
      { path: "a.md", before: "old\n", after: "new\n" },
    ]);
  });

  it("lets an added file replace existing content", () => {
    expect(apply("old\n", patch("*** Add File: a.md", "+new"))).toEqual([{ path: "a.md", before: "old\n", after: "new\n" }]);
  });

  it("keeps mixed line endings in context and writes new lines in the first style", () => {
    expect(result("one\r\ntwo\n", update("@@", "-two", "+TWO"))).toBe("one\r\nTWO\r\n");
  });

  it("ends an updated file that had no final newline with one", () => {
    expect(result("old", update("@@", "-old", "+new"))).toBe("new\n");
  });

  it("allows the first hunk to omit its marker", () => {
    expect(result("old\n", update("-old", "+new"))).toBe("new\n");
  });

  it("drops an empty context line at the end of a file", () => {
    expect(result("old\n", update("@@", "-old", "+new", " "))).toBe("new\n");
  });

  it("keeps an unchanged line as it was when context matches loosely", () => {
    expect(result("  context  \nold\n", update("@@", " context", "-old", "+new"))).toBe("  context  \nnew\n");
  });

  it("matches context that differs only in Unicode punctuation", () => {
    expect(result(`a${EM_DASH}b\nold\n`, update("@@", " a-b", "-old", "+new"))).toBe(`a${EM_DASH}b\nnew\n`);
  });

  it("appends a hunk that only inserts", () => {
    expect(apply("first\nsecond\n", update("@@", "+third"))).toEqual([{ path: "a.md", before: "first\nsecond\n", after: "first\nsecond\nthird\n" }]);
  });

  it("takes the last matching region for a hunk at the end of the file", () => {
    expect(result("same\nmiddle\nsame\n", update("@@", "-same", "+changed", "*** End of File"))).toBe("same\nmiddle\nchanged\n");
  });

  it("keeps what precedes a hunk's anchor", () => {
    expect(result("first\nanchor\nold\n", update("@@ anchor", "-old", "+new"))).toBe("first\nanchor\nnew\n");
  });
});
