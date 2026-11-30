import { describe, expect, it } from "vitest";
import { parsePermissionRule, permissionRuleMatches, permissionRuleProblem } from "./permission-rule.ts";

const directories = { cwd: "/work/project", home: "/home/user", settings: "/home/user/.claude" };

function matches(rule: string, tool: string, input: Record<string, unknown>): boolean {
  const parsed = parsePermissionRule(rule);
  if (parsed === undefined) throw new Error(rule);

  return permissionRuleMatches(parsed, { tool_name: tool, tool_input: input }, directories);
}

describe("command rules", () => {
  /* The rows published for permission wildcards and for how a hook's if field treats Bash. */
  it.each([
    ["npm run build", "npm run build", true],
    ["npm run build", "npm run build --watch", false],
    ["npm run *", "npm run build", true],
    ["npm run *", "npm run", true],
    ["npm run *", "npm install", false],
    ["git log * main", "git log --oneline main", true],
    ["git log * main", "git log main", false],
    ["git * main", "git push origin main", true],
    ["git * main", "git log", false],
    ["* --version", "node --version", true],
    ["* --version", "node -v", false],
    ["ls *", "ls", true],
    ["ls *", "lsof", false],
    ["ls*", "lsof", true],
    ["ls:*", "ls -la", true],
    ["git:* push", "git push", false],
    ["* --help *", "npm --help x", true],
    ["* --help *", "npm --help", false],
    ["git *", "FOO=bar git push", true],
    ["git *", "npm test && git push", true],
    ["rm *", "echo $(rm -rf /)", true],
    ["rm *", "echo $(date)", false],
    ["git push *", "echo $(date)", true],
    ["rm *", "echo 'unterminated", true],
  ])("Bash(%s) on %j is %s", (pattern, command, expected) => {
    expect(matches(`Bash(${pattern})`, "Bash", { command })).toBe(expected);
  });

  it("matches a bare tool and an all-commands rule", () => {
    expect(matches("Bash", "Bash", { command: "x" })).toBe(true);
    expect(matches("Bash(*)", "Bash", { command: "x" })).toBe(true);
    expect(matches("Bash", "Read", {})).toBe(false);
  });

  it("matches nothing without a tool call", () => {
    expect(permissionRuleMatches({ tool: "Bash" }, {}, directories)).toBe(false);
  });
});

describe("file rules", () => {
  it.each([
    ["*.ts", "/work/project/a.ts", true],
    ["*.ts", "/work/project/src/deep/a.ts", true],
    ["*.ts", "/work/project/a.tsx", false],
    [".env", "/work/project/pkg/.env", true],
    [".env", "/work/other/.env", false],
    ["src/**", "/work/project/src/app.ts", true],
    ["src/**", "/work/project/vendor/src/lib.js", false],
    ["**/src/**", "/work/project/vendor/src/lib.js", true],
    ["src/*.ts", "/work/project/src/deep/a.ts", false],
    ["./.env", "/work/project/.env", true],
    ["./.env", "/work/project/pkg/.env", false],
    ["//work/other/**", "/work/other/x", true],
    ["~/notes/*.md", "/home/user/notes/a.md", true],
    ["/rules/**", "/home/user/.claude/rules/a.md", true],
    ["/rules/**", "/work/project/rules/a.md", false],
  ])("Edit(%s) on %s is %s", (pattern, path, expected) => {
    expect(matches(`Edit(${pattern})`, "Edit", { file_path: path })).toBe(expected);
  });

  it("covers every editing tool with an Edit rule", () => {
    expect(matches("Edit(*.ts)", "Write", { file_path: "a.ts" })).toBe(true);
    expect(matches("Edit(*.ipynb)", "NotebookEdit", { notebook_path: "a.ipynb" })).toBe(true);
    expect(matches("Edit(*.ts)", "Read", { file_path: "a.ts" })).toBe(false);
    expect(matches("Read(*.ts)", "Read", { file_path: "a.ts" })).toBe(true);
  });

  it("reads a Windows path in POSIX form", () => {
    expect(permissionRuleMatches({ tool: "Edit", specifier: "//c/**/.env" }, { tool_name: "Edit", tool_input: { file_path: "C:\\Users\\a\\.env" } }, directories)).toBe(true);
  });
});

describe("parameter rules", () => {
  it("matches a named input and a fetch domain", () => {
    expect(matches("Agent(model:opus)", "Agent", { model: "opus" })).toBe(true);
    expect(matches("Agent(model:*)", "Agent", {})).toBe(false);
    expect(matches("WebFetch(domain:example.com)", "WebFetch", { url: "https://example.com/a" })).toBe(true);
    expect(matches("WebFetch(domain:example.com)", "WebFetch", { url: "https://example.org/" })).toBe(false);
    expect(matches("mcp__*", "mcp__a__b", {})).toBe(true);
  });

  it.each(["Write(src/**)", "mcp__a__b(x)", "Grep(a)", "Agent(opus)", "two words"])("reports that %s cannot be evaluated", (rule) => {
    expect(permissionRuleProblem(rule)).toBeDefined();
  });

  it.each(["Bash(git *)", "Edit(*.ts)", "Read", "Agent(model:opus)", "Monitor(tail *)"])("accepts %s", (rule) => {
    expect(permissionRuleProblem(rule)).toBeUndefined();
  });
});
