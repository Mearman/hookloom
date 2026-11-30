/**
 * Rebuilds the file contents a Codex `apply_patch` call would produce, so a hook can judge a patch as whole files before and after.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

export interface FileChange {
  readonly path: string;
  readonly before: string;
  readonly after: string;
}

export class PatchError extends Error {}

/* Codex matches a patch's context exactly first and then ever more loosely. */
const LOOSE_PUNCTUATION: readonly (readonly [RegExp, string])[] = [
  [new RegExp("[\\u2010-\\u2015\\u2212]", "gu"), "-"],
  [new RegExp("[\\u2018-\\u201B]", "gu"), "'"],
  [new RegExp("[\\u201C-\\u201F]", "gu"), '"'],
  [new RegExp("[\\u00A0\\u2002-\\u200A\\u202F\\u205F\\u3000]", "gu"), " "],
];
const NORMALISERS: readonly ((line: string) => string)[] = [
  (line) => line,
  (line) => line.trimEnd(),
  (line) => line.trim(),
  (line) => LOOSE_PUNCTUATION.reduce((text, [pattern, plain]) => text.replaceAll(pattern, plain), line.trim()),
];

function seek(lines: readonly string[], pattern: readonly string[], start: number, atEnd = false): number | undefined {
  if (pattern.length === 0) return start;
  const first = atEnd ? Math.max(start, lines.length - pattern.length) : start;
  for (const normalise of NORMALISERS) {
    for (let position = first; position <= lines.length - pattern.length; position += 1) {
      if (pattern.every((expected, offset) => normalise(lines[position + offset] ?? "") === normalise(expected))) return position;
    }
  }

  return undefined;
}

interface Hunk {
  readonly anchor: string | undefined;
  readonly old: string[];
  readonly replacement: string[];
  /** Where each unchanged line sits in the old and new text, so its original bytes are kept. */
  readonly kept: (readonly [number, number])[];
  readonly atEnd: boolean;
}

class Patch {
  private readonly lines: readonly string[];

  private index = 1;

  private readonly staged = new Map<string, string | undefined>();

  private readonly cwd: string;

  readonly changes: FileChange[] = [];

  constructor(text: string, cwd: string) {
    this.cwd = cwd;
    this.lines = text.replace(/\r?\n$/u, "").split(/\r?\n/u);
    if (this.lines[0] !== "*** Begin Patch" || this.lines.at(-1) !== "*** End Patch") throw new PatchError("invalid patch envelope");
  }

  apply(): readonly FileChange[] {
    while (this.index < this.lines.length - 1) {
      const header = this.take();
      if (header.startsWith("*** Add File: ")) this.add(header.slice("*** Add File: ".length));
      else if (header.startsWith("*** Delete File: ")) this.remove(header.slice("*** Delete File: ".length));
      else if (header.startsWith("*** Update File: ")) this.update(header.slice("*** Update File: ".length));
      else throw new PatchError("unsupported patch operation");
    }

    return this.changes;
  }

  private get next(): string | undefined {
    return this.index < this.lines.length - 1 ? this.lines[this.index] : undefined;
  }

  private take(): string {
    const line = this.lines[this.index] ?? "";
    this.index += 1;

    return line;
  }

  private read(name: string): string | undefined {
    const path = resolve(this.cwd, name);
    if (this.staged.has(path)) return this.staged.get(path);
    try {
      return readFileSync(path, "utf8");
    } catch (error) {
      if (error instanceof Error && "code" in error && error.code === "ENOENT") return undefined;
      throw error;
    }
  }

  private existing(name: string): string {
    const content = this.read(name);
    if (content === undefined) throw new PatchError(`${name} does not exist`);

    return content;
  }

  private add(name: string): void {
    const added: string[] = [];
    while (this.next !== undefined && !this.next.startsWith("*** ")) {
      const line = this.take();
      if (!line.startsWith("+")) throw new PatchError("invalid added file line");
      added.push(line.slice(1));
    }
    const after = added.length === 0 ? "" : `${added.join("\n")}\n`;
    this.changes.push({ path: name, before: this.read(name) ?? "", after });
    this.staged.set(resolve(this.cwd, name), after);
  }

  private remove(name: string): void {
    this.changes.push({ path: name, before: this.existing(name), after: "" });
    this.staged.set(resolve(this.cwd, name), undefined);
  }

  private hunk(first: boolean): Hunk {
    let marker = this.next ?? "";
    if (marker.startsWith("@@")) this.index += 1;
    else if (first && /^[ +-]/u.test(marker)) marker = "@@";
    else throw new PatchError("invalid patch hunk header");
    const old: string[] = [];
    const replacement: string[] = [];
    const kept: (readonly [number, number])[] = [];
    while (this.next !== undefined && !this.next.startsWith("@@") && !this.next.startsWith("*** ")) {
      const line = this.take();
      const kind = line[0];
      if (kind !== " " && kind !== "+" && kind !== "-") throw new PatchError("invalid patch hunk line");
      if (kind === " ") kept.push([old.length, replacement.length]);
      if (kind !== "+") old.push(line.slice(1));
      if (kind !== "-") replacement.push(line.slice(1));
    }
    const atEnd = this.next === "*** End of File";
    if (atEnd) this.index += 1;

    return { anchor: marker === "@@" ? undefined : marker.replace(/^@@ /u, ""), old, replacement, kept, atEnd };
  }

  private update(name: string): void {
    const before = this.existing(name);
    const rows = before.split(/(?<=\n)/u).filter((row) => row !== "");
    const original = rows.map((row) => row.replace(/\r?\n$/u, ""));
    const ending = rows.find((row) => row.endsWith("\n"))?.endsWith("\r\n") === true ? "\r\n" : "\n";
    const complete = rows.map((row) => (row.endsWith("\n") ? row : row + ending));
    const output: string[] = [];
    let position = 0;
    let target = name;
    if (this.next?.startsWith("*** Move to: ") === true) target = this.take().slice("*** Move to: ".length);
    for (let first = true; this.next !== undefined && !this.next.startsWith("*** "); first = false) {
      const { anchor, old, replacement, kept, atEnd } = this.hunk(first);
      if (anchor !== undefined) {
        const found = seek(original, [anchor], position);
        if (found === undefined) throw new PatchError("patch anchor does not match");
        output.push(...complete.slice(position, found + 1));
        position = found + 1;
      }
      const locate = (): number | undefined => seek(original, old, position, atEnd) ?? (atEnd ? seek(original, old, position) : undefined);
      let match = old.length === 0 ? original.length : locate();
      /* A hunk may end in an empty line standing for the file's final newline. */
      if (match === undefined && old.at(-1) === "") {
        old.pop();
        if (replacement.at(-1) === "") replacement.pop();
        match = locate();
      }
      if (match === undefined) throw new PatchError("patch context does not match");
      const written = replacement.map((line) => line + ending);
      for (const [from, to] of kept) {
        const source = from < old.length && to < written.length ? complete[match + from] : undefined;
        if (source !== undefined) written[to] = source;
      }
      output.push(...complete.slice(position, match), ...written);
      position = match + old.length;
    }
    output.push(...complete.slice(position));
    const after = output.join("");
    this.changes.push({ path: target, before, after });
    if (target !== name) this.staged.set(resolve(this.cwd, name), undefined);
    this.staged.set(resolve(this.cwd, target), after);
  }
}

/**
 * The paths a patch affects with their text before and after.
 * @throws PatchError when the patch cannot be rebuilt against the files as they are.
 */
export function patchChanges(patch: string, cwd: string): readonly FileChange[] {
  return new Patch(patch, cwd).apply();
}
