/**
 * Evaluates the permission rule a handler's `if` field holds against a tool call, following https://code.claude.com/docs/en/permissions and the hook-specific behaviour at https://code.claude.com/docs/en/hooks.
 */
import { posix } from "node:path";
import { type Payload, stringField, toolInput } from "./payload.ts";
import { splitCommand } from "./shell.ts";

export interface PermissionRule {
  readonly tool: string;
  /** The text between the parentheses; absent for a bare tool name. */
  readonly specifier?: string;
}

export interface Directories {
  readonly cwd: string;
  readonly home: string;
  /** Where a pattern beginning with a single slash is anchored for a rule from user settings. */
  readonly settings: string;
}

const COMMAND_TOOLS: ReadonlySet<string> = new Set(["Bash", "Monitor", "PowerShell"]);
/* Edit rules cover every built-in tool that edits files; Read rules cover reading. */
const FILE_TOOLS: ReadonlyMap<string, ReadonlySet<string>> = new Map([
  ["Edit", new Set(["Edit", "Write", "NotebookEdit", "MultiEdit"])],
  ["Read", new Set(["Read"])],
]);
/* Tools whose primary content a parameter rule cannot name, and whose path rules Claude Code never matches. */
const PATH_RULES_NEVER_MATCHED: ReadonlySet<string> = new Set(["Write", "NotebookEdit", "MultiEdit", "Glob", "Grep"]);
const PARAMETER = /^\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(.*)$/u;

export function parsePermissionRule(rule: string): PermissionRule | undefined {
  const match = /^([^()\s]+)(?:\((.*)\))?$/su.exec(rule);
  const tool = match?.[1];
  if (tool === undefined) return undefined;
  const specifier = match?.[2];

  return specifier === undefined || specifier === "*" ? { tool } : { tool, specifier };
}

/** Why a rule cannot be evaluated, or `undefined` when it can. */
export function permissionRuleProblem(rule: string): string | undefined {
  const parsed = parsePermissionRule(rule);
  if (parsed === undefined) return `${JSON.stringify(rule)} is not a permission rule`;
  const { tool, specifier } = parsed;
  if (specifier === undefined || COMMAND_TOOLS.has(tool) || FILE_TOOLS.has(tool)) return undefined;
  if (PATH_RULES_NEVER_MATCHED.has(tool)) return `Claude Code never matches a ${tool}(...) path rule; write an Edit or Read rule`;
  if (tool.startsWith("mcp__")) return "Claude Code skips an MCP rule that has parentheses";
  if (!PARAMETER.test(specifier)) return `cannot evaluate the specifier of a ${tool} rule`;

  return undefined;
}

function escaped(text: string): string {
  return text.replaceAll(/[.*+?^${}()|[\]\\]/gu, "\\$&");
}

/** Whether `text` matches a pattern in which `*` stands for any text. */
function wildcard(pattern: string, text: string): boolean {
  return new RegExp(`^${pattern.split("*").map(escaped).join(".*")}$`, "su").test(text);
}

function commandMatches(specifier: string, command: string): boolean {
  const pattern = specifier.endsWith(":*") ? `${specifier.slice(0, -":*".length)} *` : specifier;
  /* A single trailing wildcard after a space also matches the bare command. */
  const bare = pattern.endsWith(" *") && pattern.indexOf("*") === pattern.length - 1 ? pattern.slice(0, -" *".length) : undefined;

  return command === bare || wildcard(pattern, command);
}

function commandRuleMatches(specifier: string, command: string): boolean {
  const split = splitCommand(command);
  /* The filter only saves a process start, so a line that cannot be analysed runs the hook. */
  if (split === undefined) return true;
  const namesMoreThanTheProgram = specifier.replace(/(?: \*|:\*)$/u, "").includes(" ");
  if (split.expands && namesMoreThanTheProgram) return true;

  return split.commands.some((simple) => commandMatches(specifier, simple));
}

function globSource(pattern: string): string {
  return pattern
    .split(/(\*\*\/|\*\*|\*|\?)/u)
    .map((part) => {
      if (part === "**/") return "(?:[^/]*/)*";
      if (part === "**") return ".*";
      if (part === "*") return "[^/]*";

      return part === "?" ? "[^/]" : escaped(part);
    })
    .join("");
}

/* Windows paths are compared in POSIX form: `C:\Users` is `/c/Users`. */
function posixPath(path: string): string {
  return path.replaceAll("\\", "/").replace(/^([A-Za-z]):/u, (_drive, letter: string) => `/${letter.toLowerCase()}`);
}

function pathMatches(specifier: string, path: string, directories: Directories): boolean {
  const target = posix.resolve(posixPath(directories.cwd), posixPath(path));
  let anchor = posixPath(directories.cwd);
  let pattern = specifier;
  if (specifier.startsWith("//")) {
    anchor = "";
    pattern = specifier.slice("//".length);
  } else if (specifier.startsWith("~/")) {
    anchor = posixPath(directories.home);
    pattern = specifier.slice("~/".length);
  } else if (specifier.startsWith("/")) {
    anchor = posixPath(directories.settings);
    pattern = specifier.slice("/".length);
  } else if (specifier.startsWith("./")) {
    pattern = specifier.slice("./".length);
  }
  /* As in gitignore syntax, a bare name matches at any depth, and a matched directory covers what is under it. */
  const anyDepth = !specifier.startsWith("./") && !specifier.startsWith("/") && !specifier.startsWith("~/") && !pattern.includes("/") ? "(?:[^/]*/)*" : "";
  const prefix = escaped(anchor.replace(/\/$/u, ""));

  return new RegExp(`^${prefix}/${anyDepth}${globSource(pattern.replace(/\/$/u, ""))}(?:/.*)?$`, "su").test(target);
}

function parameterMatches(specifier: string, payload: Payload, tool: string): boolean {
  const match = PARAMETER.exec(specifier);
  const [name, expected] = [match?.[1], match?.[2]?.trim()];
  if (name === undefined || expected === undefined) return false;
  const input = toolInput(payload);
  if (tool === "WebFetch" && name === "domain") {
    const url = input["url"];

    return typeof url === "string" && URL.canParse(url) && wildcard(expected, new URL(url).hostname);
  }
  const value = input[name];

  return (typeof value === "string" || typeof value === "number" || typeof value === "boolean") && wildcard(expected, String(value));
}

/** Whether a tool call satisfies a rule. A payload that describes no tool call satisfies none. */
export function permissionRuleMatches(rule: PermissionRule, payload: Payload, directories: Directories): boolean {
  const tool = stringField(payload, "tool_name");
  if (tool === undefined) return false;
  const covered = FILE_TOOLS.get(rule.tool);
  const named = rule.tool.includes("*") ? wildcard(rule.tool, tool) : tool === rule.tool;
  if (rule.specifier === undefined) return named;
  const input = toolInput(payload);
  if (COMMAND_TOOLS.has(rule.tool)) {
    const command = input["command"];

    return named && typeof command === "string" && commandRuleMatches(rule.specifier, command);
  }
  if (covered !== undefined) {
    const path = input["file_path"] ?? input["notebook_path"];

    return covered.has(tool) && typeof path === "string" && pathMatches(rule.specifier, path, directories);
  }

  return named && parameterMatches(rule.specifier, payload, tool);
}
