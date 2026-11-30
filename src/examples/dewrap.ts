/**
 * After an edit, joins hard-wrapped Markdown paragraphs and comment blocks into single lines, only where the edit added text. A heuristic, so it skips whatever it cannot be sure of and never writes a change that would alter a word.
 */
import { resolve } from "node:path";
import { readFileSync, statSync } from "node:fs";
import { type Payload, stringField, toolInput } from "../dispatch/payload.ts";
import { type Edit, rejoinFile } from "./dewrap/file.ts";
import { type Answer, type Hook, shellCommand } from "./hook.ts";

/** The consecutive added lines of each file a Codex patch writes. */
function addedRegions(patch: string): ReadonlyMap<string, readonly string[]> {
  const regions = new Map<string, string[]>();
  let name: string | undefined;
  let added: string[] = [];
  const flush = (): void => {
    if (name !== undefined && added.length > 0) regions.set(name, [...(regions.get(name) ?? []), added.join("\n")]);
    added = [];
  };
  for (const line of patch.split(/\r?\n/u).slice(1, -1)) {
    const header = /^\*\*\* (Add File|Update File|Delete File|Move to): (.*)$/u.exec(line);
    if (header !== null) {
      flush();
      name = header[1] === "Delete File" ? undefined : header[2];
    } else if (line.startsWith("+") && name !== undefined) {
      added.push(line.slice(1));
    } else {
      flush();
    }
  }
  flush();

  return regions;
}

function afterPatch(input: Payload, patch: string): readonly string[] {
  const response = input["tool_response"];
  if (typeof response !== "string") return ["dewrap: cannot determine whether the patch succeeded; inspect its added prose manually"];
  if (!response.startsWith("Success") && !response.startsWith("Exit code: 0\n")) return [];
  const cwd = stringField(input, "cwd") ?? ".";

  return [...addedRegions(patch)].flatMap(([name, regions]) => {
    const path = resolve(cwd, name);
    if (statSync(path, { throwIfNoEntry: false })?.isFile() !== true) return [`dewrap: ${name} is unavailable after the patch; inspect its added prose manually`];
    const content = readFileSync(path, "utf8").replaceAll("\r\n", "\n");
    const times = (region: string): number => content.split(region).length - 1;
    const present = regions.filter((region) => region !== "");
    const unique = present.filter((region) => times(region) === 1);
    const messages = [
      ...(present.some((region) => times(region) > 1) ? [`dewrap: could not identify the edited occurrence in ${name}; inspect the added prose manually`] : []),
      ...(present.some((region) => times(region) === 0) ? [`dewrap: could not find an added region in ${name}; inspect the added prose manually`] : []),
    ];
    const done = unique.length === 0 ? undefined : rejoinFile(path, { kind: "regions", regions: unique, everywhere: false });

    return done === undefined ? messages : [...messages, done];
  });
}

function editOf(tool: string, input: Readonly<Record<string, unknown>>): Edit {
  const added = (value: unknown): readonly string[] => (typeof value === "string" && value !== "" ? [value] : []);
  if (tool === "Edit") return { kind: "regions", regions: added(input["new_string"]), everywhere: input["replace_all"] === true };
  if (tool !== "MultiEdit") return { kind: "whole" };
  const edits: readonly unknown[] = Array.isArray(input["edits"]) ? input["edits"] : [];

  return { kind: "regions", regions: edits.flatMap((edit) => (typeof edit === "object" && edit !== null && "new_string" in edit ? added(edit.new_string) : [])), everywhere: input["replace_all"] === true };
}

function report(messages: readonly string[]): Answer {
  return messages.length === 0 ? undefined : { systemMessage: messages.join("\n") };
}

export const hook: Hook = (input) => {
  const tool = stringField(input, "tool_name") ?? "";
  if (tool === "apply_patch") return report(afterPatch(input, shellCommand(input) ?? ""));
  const { file_path: path } = toolInput(input);
  if (typeof path !== "string") return undefined;
  const message = rejoinFile(resolve(stringField(input, "cwd") ?? ".", path), editOf(tool, toolInput(input)));

  return report(message === undefined ? [] : [message]);
};
