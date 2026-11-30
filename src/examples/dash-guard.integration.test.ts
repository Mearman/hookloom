/* The banned characters are written as an escape and as a joined constant, so this file holds neither. */
import { writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import { PatchError, patchChanges } from "./codex-patch.ts";
import { hook } from "./dash-guard.ts";
import { EM_DASH as EM, checkFile, checkProse } from "./dash/check.ts";
import { publishedTexts } from "./dash/commands.ts";

const H = ["-", "-"].join("");
const THIRD_LINE = 3;
const FOURTH_LINE = 4;
/* Typographic quotes, written as code points so that this file stays plain. */
const CURLY = { opening: 0x201c, closing: 0x201d };
const OPENING = String.fromCodePoint(CURLY.opening);
const CLOSING = String.fromCodePoint(CURLY.closing);
const lines = (path: string, text: string) => checkFile(path, text).map(({ line }) => line);
const whats = (findings: readonly { what: string }[]) => findings.map(({ what }) => what);

describe("prose", () => {
  it("finds both patterns", () => {
    expect(whats(checkProse(`one ${EM} two ${H} three`))).toEqual(["em-dash", "spaced double hyphen"]);
  });

  it("ignores inline code, fences, rules, separators and joined hyphens", () => {
    expect(checkProse(`run \`git checkout ${H} .\` and \`a ${EM} b\`\n\`\`\`sh\ngit diff ${H} x\n\`\`\`\nafter`)).toEqual([]);
    expect(checkProse(`---\n| --- | --- |\nfoo${H}bar and ${H}flag`)).toEqual([]);
  });

  it("reports the line and its text", () => {
    expect(checkProse(`fine\nsee \`x\` ${H} here`)[0]).toMatchObject({ line: 2, text: `see \`x\` ${H} here` });
  });
});

describe("source code", () => {
  it.each([
    ["a.sh", `git diff ${H} file\necho "a ${H} b"\n`],
    ["a.ts", `run("vitest ${H} ${H}run");\nconst s = \`x ${H} y\`;\n`],
    ["a.sh", `echo "see # notes ${H} here"\n`],
    ["a.ts", `const url = "http://x ${H} y";\n`],
    ["a.sh", `echo \${#x} ${H} $# ${H} done\n`],
    ["a.py", `# run \`git checkout ${H} .\` first\n`],
    ["a.py", `run(["git", "diff", "${H}", "x"])\nprint("a ${H} b")\n`],
    ["a.py", `f(\n    "a ${H} b"\n)\n`],
  ])("allows the hyphens in %s code and strings", (path, text) => {
    expect(checkFile(path, text)).toEqual([]);
  });

  it.each([
    ["a.sh", `# note ${H} here\ngit diff ${H} file\n`],
    ["a.ts", `f(); // a ${H} b\n`],
    ["a.rs", `fn f<'a>(x: &'a str) -> &'a str { x } // a ${H} b\n`],
    ["a.sql", `select 1; ${H} a ${H} b\n`],
    ["a.lua", `${H}[[ a ${H} b ]]\nx = 1\n`],
    ["tool", `#!/usr/bin/env bash\n# a ${H} b\ngit diff ${H} x\n`],
    ["cloud-init.yaml.tpl", `# a ${H} b\nkey: x ${H} y\n`],
    ["a.py", `def f(:\n    # a ${H} b\n`],
    [".envrc", `# a ${H} b\n`],
  ])("finds the hyphens once in a %s comment", (path, text) => {
    expect(checkFile(path, text)).toHaveLength(1);
  });

  it("numbers a block comment's continuation lines", () => {
    expect(lines("a.ts", `/*\n  first\n  second ${H} third\n*/\nx();\n`)).toEqual([THIRD_LINE]);
  });

  it("finds a Python docstring's later lines but not its code", () => {
    expect(lines("a.py", `def f():\n    """Summary.\n\n    More ${H} detail.\n    """\n    return "a ${H} b"\n`)).toEqual([FOURTH_LINE]);
  });

  it("finds an em-dash anywhere, and only that in unknown files", () => {
    expect(whats(checkFile("a.ts", `const s = "a ${EM} b";\n`))).toEqual(["em-dash"]);
    expect(whats(checkFile("data.json", `{"a": "x ${H} y ${EM} z"}`))).toEqual(["em-dash"]);
  });

  it("checks markup text and comments but not code or attributes", () => {
    const text = `<p title="a ${H} b">one ${H} two</p>\n<!-- c ${H} d -->\n<pre>git diff ${H} x</pre>\n<script>x("a ${H} b")</script>\n`;
    expect(new Set(lines("a.html", text))).toEqual(new Set([1, 2]));
  });
});

describe("published command text", () => {
  const texts = (command: string, cwd = ".") => publishedTexts(command, cwd).map(({ source, text }) => [source, text]);

  it.each([
    ['git commit -m "subject" -m "body"', [["git commit message", "subject"], ["git commit message", "body"]]],
    ["git commit -am 'x'", [["git commit message", "x"]]],
    ["git -C repo commit --message=y", [["git commit message", "y"]]],
    [`git commit -m "subject" ${H} a.py`, [["git commit message", "subject"]]],
    [`git commit -F - <<'EOF'\nfeat: x ${H} y\nEOF`, [["heredoc", `feat: x ${H} y`]]],
    ["git commit -m \"$(cat <<'EOF'\nfeat: x\n\nbody\nEOF\n)\"", [["heredoc", "feat: x\n\nbody"]]],
    [`git add a.py\ngit commit -m "x"\necho -m ${H} y`, [["git commit message", "x"]]],
    [`cd repo && git commit -m "x" && git push ${H} origin`, [["git commit message", "x"]]],
    ['gh issue comment 5 -b "hi"', [["gh issue -b", "hi"]]],
    ['gh api repos/o/r/issues -f title="t" -f state=open', [["gh api field title", "t"]]],
    [`ssh host 'bash -s' <<'EOF'\nkubectl exec x ${H} sh\nEOF\ngit commit -m "x"`, [["git commit message", "x"]]],
  ])("reads %j", (command, expected) => {
    expect(texts(command)).toEqual(expected);
  });

  it.each([`cat > f.sh <<'EOF'\ngit diff ${H} x\nEOF`, "cat > probe.sh <<'EOF'\nfor p in a; do set; done\nEOF\ngh api gists/abc -q .files", "gh pr view 5 --json body", 'git commit -m "unterminated'])("finds nothing published in %j", (command) => {
    expect(texts(command)).toEqual([]);
  });

  it.each([
    `cat > body.md <<'EOF'\nwrong ${H} really\nEOF\ngh issue create --title t --body-file body.md`,
    `tee body.md <<'EOF'\nwrong ${H} really\nEOF\ngh issue create --body-file body.md`,
    `cat > "$DIR/body.md" <<'EOF'\nwrong ${H} really\nEOF\ngh pr create --body-file "$DIR/body.md"`,
    `cat <<'EOF' | gh issue create --title t --body-file -\nwrong ${H} really\nEOF`,
  ])("counts a heredoc that reaches a publishing command: %j", (command) => {
    expect(texts(command)).toContainEqual(["heredoc", `wrong ${H} really`]);
  });

  it("reads a body file", () => {
    const box = sandbox();
    writeFileSync(box.path("body.md"), "from file");
    expect(texts('gh pr create --title "t" --body-file body.md', box.root)).toEqual([["gh pr --title", "t"], ["gh pr --body-file body.md", "from file"]]);
  });
});

describe("rebuilding a Codex patch", () => {
  const patch = (...body: readonly string[]) => ["*** Begin Patch", ...body, "*** End Patch"].join("\n");

  it("adds, updates, moves and deletes files as whole texts", () => {
    const box = sandbox();
    writeFileSync(box.path("a.md"), "one\r\ntwo\r\nthree\r\n");
    writeFileSync(box.path("gone.md"), "bye\n");
    const changes = patchChanges(patch("*** Add File: new.md", "+hello", "*** Update File: a.md", "*** Move to: b.md", "@@", " one", "-two", "+2", "*** Delete File: gone.md"), box.root);
    expect(changes).toEqual([
      { path: "new.md", before: "", after: "hello\n" },
      { path: "b.md", before: "one\r\ntwo\r\nthree\r\n", after: "one\r\n2\r\nthree\r\n" },
      { path: "gone.md", before: "bye\n", after: "" },
    ]);
  });

  it("matches loosely where whitespace and punctuation differ, keeping unchanged lines as they were", () => {
    const box = sandbox();
    writeFileSync(box.path("a.md"), `${OPENING}quoted${CLOSING}  \nlast\n`);
    expect(patchChanges(patch("*** Update File: a.md", "@@", ' "quoted"', "-last", "+end"), box.root)[0]?.after).toBe(`${OPENING}quoted${CLOSING}  \nend\n`);
  });

  it.each([["not a patch"], [patch("*** Update File: missing.md", "@@", "-x")], [patch("*** Rename File: a")]])("refuses %j", (text) => {
    expect(() => patchChanges(text, sandbox().root)).toThrow(PatchError);
  });
});

describe("the guard", () => {
  const denies = async (input: Record<string, unknown>) => JSON.stringify((await hook(input, "claude")) ?? "").includes("deny");
  const call = (tool: string, input: Record<string, unknown>, cwd?: string) => ({ tool_name: tool, tool_input: input, ...(cwd === undefined ? {} : { cwd }) });

  it("refuses an edit that adds one and allows keeping or removing one", async () => {
    const box = sandbox();
    const path = box.path("notes.md");
    writeFileSync(path, `a ${EM} b\nplain\n`);
    expect(await denies(call("Edit", { file_path: path, old_string: "plain", new_string: `plain ${H} more` }))).toBe(true);
    expect(await denies(call("Edit", { file_path: path, old_string: "plain", new_string: "plainer" }))).toBe(false);
    expect(await denies(call("Edit", { file_path: path, old_string: `a ${EM} b`, new_string: "a, b" }))).toBe(false);
  });

  it("judges an edit in the context of the whole file", async () => {
    const box = sandbox();
    writeFileSync(box.path("a.ts"), "/*\n  docs\n*/\n");
    expect(await denies(call("Edit", { file_path: box.path("a.ts"), old_string: "  docs", new_string: `  docs ${H} more` }))).toBe(true);
  });

  it("compares a write with the existing file", async () => {
    const box = sandbox();
    const path = box.path("a.md");
    writeFileSync(path, `x ${H} y\n`);
    expect(await denies(call("Write", { file_path: path, content: `x ${H} y\nz\n` }))).toBe(false);
    expect(await denies(call("Write", { file_path: path, content: `x ${H} y\nz ${H} w\n` }))).toBe(true);
  });

  it("compares a notebook edit with its cell", async () => {
    const box = sandbox();
    const path = box.path("n.ipynb");
    writeFileSync(path, JSON.stringify({ cells: [{ id: "c1", cell_type: "markdown", source: [`a ${EM} b `, `c ${EM} d`] }], metadata: {} }));
    expect(await denies(call("NotebookEdit", { notebook_path: path, cell_id: "c1", new_source: `a ${EM} b` }))).toBe(false);
    expect(await denies(call("NotebookEdit", { notebook_path: path, cell_id: "c1", new_source: `a ${EM} b ${EM} c ${EM} d` }))).toBe(true);
  });

  it("refuses a commit message and allows a pathspec separator", async () => {
    expect(await denies(call("Bash", { command: `git commit -m "feat: a ${H} b"` }, "."))).toBe(true);
    expect(await denies(call("Bash", { command: `git commit -m "feat: a" ${H} f.py` }, "."))).toBe(false);
  });

  it("allows a patch removing one and refuses one adding it to an existing file", async () => {
    const box = sandbox();
    writeFileSync(box.path("a.md"), `x ${H} y\n`);
    const update = (from: string, to: string) => call("apply_patch", { command: `*** Begin Patch\n*** Update File: a.md\n@@\n-${from}\n+${to}\n*** End Patch` }, box.root);
    expect(await denies(update(`x ${H} y`, "x, y"))).toBe(false);
    expect(await denies(update(`x ${H} y`, `x ${H} y ${H} z`))).toBe(true);
  });

  it("judges a Codex patch, and refuses one it cannot rebuild", async () => {
    const box = sandbox();
    const added = `*** Begin Patch\n*** Add File: a.md\n+x ${H} y\n*** End Patch`;
    expect(await denies(call("apply_patch", { command: added }, box.root))).toBe(true);
    expect(await denies(call("apply_patch", { command: "nonsense" }, box.root))).toBe(true);
  });
});
