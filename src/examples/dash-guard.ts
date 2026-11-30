/**
 * Before a tool call, refuses a change that adds an em-dash, or a spaced double hyphen used as one.
 *
 * A file edit is judged as the whole file before and after, so only an increase is refused: a file already holding either can still be edited, and removing them is always allowed. A shell command is judged by the commit messages and GitHub text it would publish, where any occurrence is new by definition.
 */
import { readFileSync, statSync } from "node:fs";
import { type Payload, isRecord, stringField, toolInput } from "../dispatch/payload.ts";
import { patchChanges } from "./codex-patch.ts";
import { type Finding, checkFile, checkProse, describeFindings } from "./dash/check.ts";
import { publishedTexts } from "./dash/commands.ts";
import { type Answer, type Hook, deny, shellCommand } from "./hook.ts";

const ADVICE = "Rewrite the affected sentences as plain prose (a full stop, comma, colon or parentheses) and retry.";
const NOTEBOOK_EXTENSIONS: Readonly<Record<string, string>> = { python: ".py", r: ".r", julia: ".jl", javascript: ".js", typescript: ".ts", bash: ".sh" };

interface Change {
  readonly path: string;
  readonly before: string;
  readonly after: string;
}

function existing(path: string): string | undefined {
  return statSync(path, { throwIfNoEntry: false })?.isFile() === true ? readFileSync(path, "utf8") : undefined;
}

/** The findings a change adds: those whose line and pattern are new to the file. */
export function addedFindings({ path, before, after }: Change): readonly Finding[] {
  const now = checkFile(path, after);
  const then = checkFile(path, before);
  if (now.length <= then.length) return [];
  const key = ({ text, what }: Finding): string => JSON.stringify([text, what]);
  const remaining = new Map<string, number>();
  for (const finding of then) remaining.set(key(finding), (remaining.get(key(finding)) ?? 0) + 1);
  const added = now.filter((finding) => {
    const left = remaining.get(key(finding)) ?? 0;
    remaining.set(key(finding), left - 1);

    return left <= 0;
  });

  /* Moving an occurrence while adding another can leave no new line, and then every occurrence is shown. */
  return added.length > 0 ? added : now;
}

function notebookChange(input: Readonly<Record<string, unknown>>, path: string): Change {
  const after = typeof input["new_source"] === "string" ? input["new_source"] : "";
  let cellType = typeof input["cell_type"] === "string" ? input["cell_type"] : "";
  let before = "";
  let language = "python";
  let notebook: unknown;
  try {
    notebook = JSON.parse(readFileSync(path, "utf8"));
  } catch {
    notebook = undefined;
  }
  if (isRecord(notebook)) {
    const metadata = notebook["metadata"];
    const information = isRecord(metadata) ? metadata["language_info"] : undefined;
    if (isRecord(information) && typeof information["name"] === "string") language = information["name"];
    const cells: unknown = notebook["cells"];
    const cell: unknown = Array.isArray(cells) && (input["edit_mode"] ?? "replace") === "replace" ? cells.find((candidate) => isRecord(candidate) && candidate["id"] === input["cell_id"]) : undefined;
    if (isRecord(cell)) {
      const source: unknown = cell["source"];
      before = Array.isArray(source) ? source.join("") : typeof source === "string" ? source : "";
      if (cellType === "" && typeof cell["cell_type"] === "string") cellType = cell["cell_type"];
    }
  }
  const extension = cellType === "markdown" ? ".md" : (NOTEBOOK_EXTENSIONS[language.toLowerCase()] ?? ".py");

  return { path: `cell${extension}`, before, after };
}

function fileChange(tool: string, input: Readonly<Record<string, unknown>>): Change | undefined {
  const text = (name: string): string => (typeof input[name] === "string" ? input[name] : "");
  const path = text(tool === "NotebookEdit" ? "notebook_path" : "file_path");
  if (path === "") return undefined;
  if (tool === "Write") return { path, before: existing(path) ?? "", after: text("content") };
  if (tool === "NotebookEdit") return input["edit_mode"] === "delete" ? undefined : notebookChange(input, path);
  if (tool !== "Edit") return undefined;
  const [old, replacement] = [text("old_string"), text("new_string")];
  const content = existing(path);
  /* The two fragments stand in for a file that cannot be read or lacks the old text. */
  if (content?.includes(old) !== true) return { path, before: old, after: replacement };

  return { path, before: content, after: input["replace_all"] === true ? content.replaceAll(old, () => replacement) : content.replace(old, () => replacement) };
}

function refusal(what: string, details: string): Answer {
  return deny(`${what} an em-dash or a spaced double hyphen used as a dash, both of which are banned in written output. ${ADVICE}${details}`);
}

function judgePatch(input: Payload, command: string): Answer {
  let changes;
  try {
    changes = patchChanges(command, stringField(input, "cwd") ?? ".");
  } catch (error) {
    return deny(`Cannot inspect the patch for prohibited prose: ${error instanceof Error ? error.message : String(error)}`);
  }
  const findings = changes.flatMap(addedFindings);

  return findings.length === 0 ? undefined : refusal("This change adds", ` Lines involved:\n${describeFindings(findings)}`);
}

export const hook: Hook = (input) => {
  const tool = stringField(input, "tool_name") ?? "";
  const command = shellCommand(input);
  if (tool === "apply_patch") return judgePatch(input, command ?? "");
  if (tool === "Bash") {
    const flagged = publishedTexts(command ?? "", stringField(input, "cwd") ?? ".").flatMap(({ source, text }) => {
      const findings = checkProse(text);

      return findings.length === 0 ? [] : [`${source}:\n${describeFindings(findings)}`];
    });

    return flagged.length === 0 ? undefined : refusal("This command publishes text containing", `\n${flagged.join("\n")}`);
  }
  const change = fileChange(tool, toolInput(input));
  const added = change === undefined ? [] : addedFindings(change);

  return added.length === 0 ? undefined : refusal("This change adds", ` Lines involved:\n${describeFindings(added)}`);
};
