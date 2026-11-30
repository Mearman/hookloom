/**
 * Before a tool call, refuses to put the name of a private repository into a public one, through a file edit, a commit message or a `gh` write. Prefixing the command with `PRIVATE_REF_OK=1` lets a deliberate reference through.
 */
import { existsSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { type Payload, stringField, toolInput } from "../dispatch/payload.ts";
import { cacheDirectory } from "../paths.ts";
import { type Answer, type Hook, deny, main, shellCommand } from "./hook.ts";
import { ESCAPE, Lookups, addedPrivateReferences, existingDirectory, gh, originRepository, repositoryWrites } from "./private-references.ts";

interface Change {
  readonly target: string;
  readonly added: string;
  readonly previous: string;
}

function previousContent(path: string): string {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return "";
  }
}

function fileChange(tool: string, input: Readonly<Record<string, unknown>>): { path: string; previous: string; added: string } | undefined {
  const path = input["file_path"] ?? input["notebook_path"];
  if (typeof path !== "string") return undefined;
  const text = (name: string): string => (typeof input[name] === "string" ? input[name] : "");
  if (tool === "Write") return { path, previous: previousContent(path), added: text("content") };
  if (tool === "Edit") return { path, previous: text("old_string"), added: text("new_string") };

  return tool === "NotebookEdit" ? { path, previous: "", added: text("new_source") } : undefined;
}

function changes(input: Payload): readonly Change[] {
  const cwd = stringField(input, "cwd") ?? process.cwd();
  const command = shellCommand(input);
  if (stringField(input, "tool_name") === "Bash" && command !== undefined) {
    return repositoryWrites(command, cwd).map(({ target, files }) => ({ target, added: `${files}\n${command}`, previous: "" }));
  }
  const change = fileChange(stringField(input, "tool_name") ?? "", toolInput(input));
  if (change === undefined) return [];
  const target = originRepository(existingDirectory(change.path, (directory) => existsSync(directory) && statSync(directory).isDirectory()));

  return target === undefined ? [] : [{ target, added: change.added, previous: change.previous }];
}

export function explanation(repositories: readonly string[], target: string): string {
  const plural = repositories.length === 1 ? "is a private repository" : "are private repositories";

  return `It adds a reference to ${repositories.join(", ")}, which ${plural}, to ${target}, which is public. A public repository, issue, pull request or commit must not name a private one: the name alone tells a reader the project exists. Describe the work without the repository's name or link, or put the text where it belongs in the private repository. If naming it is deliberate, run the command again with \`${ESCAPE}=1\` in front.`;
}

/** The refusal for a tool call that would leak a private repository's name, using the given lookups. */
export function guard(input: Payload, lookups: Lookups): Answer {
  for (const change of changes(input)) {
    const added = addedPrivateReferences(change, lookups);
    if (added.length > 0) return deny(explanation(added, change.target));
  }

  return undefined;
}

export const hook: Hook = (input) => guard(input, new Lookups(gh, join(cacheDirectory(process.env), "examples", "repository-visibility.json")));

if (import.meta.main) await main(hook);
