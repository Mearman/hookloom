/**
 * Rejoins one file, wholly or only where an edit added text, choosing the rules from its name.
 */
import { readFileSync, statSync, writeFileSync } from "node:fs";
import { basename, sep } from "node:path";
import { rejoinBlockComments, rejoinLineComments } from "./comments.ts";
import { rejoinDocstrings } from "./docstrings.ts";
import { Fences, type Rejoined, contentWords } from "./lines.ts";
import { rejoinMarkdown } from "./markdown.ts";
import { verbatimLines } from "./verbatim.ts";

const MARKDOWN: ReadonlySet<string> = new Set([".md", ".markdown", ".mdx", ".txt"]);

function group(prefix: string, extensions: string): Record<string, string> {
  return Object.fromEntries(extensions.split(" ").map((extension) => [extension, prefix]));
}

const COMMENT_PREFIXES: Readonly<Record<string, string>> = {
  ...group("//", ".ts .tsx .js .jsx .mjs .cjs .go .rs .java .c .h .cpp .hpp .cc .swift .kt .kts .scala .dart .zig"),
  ...group("#", ".py .rb .sh .bash .zsh .yaml .yml .toml .r .pl .tf .hcl"),
  ...group("--", ".sql .lua .hs"),
  ...group(";", ".lisp .clj .cljs .el .asm .s"),
  ...group("%", ".tex .erl"),
};

/* Requirement files are line lists that look like wrapped prose. */
const REQUIREMENTS = /^(requirements|constraints)(-[\p{L}\p{N}_.]+)?\.txt$/iu;
/* A template suffix says nothing about the comment syntax beneath it. */
const TEMPLATES: ReadonlySet<string> = new Set([".tpl", ".j2", ".jinja", ".jinja2", ".mustache", ".hbs", ".ejs", ".tmpl"]);
const SKIPPED_DIRECTORIES: ReadonlySet<string> = new Set(["node_modules", ".git", "vendor", "dist", "build", ".venv", "__pycache__"]);

const CONVENTIONAL_SUBJECT = /^(?:(?:feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(?:\([^()\n]+\))?!?: \S.*|(?:Merge|Revert) \S.*)$/u;
const MESSAGE_WORDS: ReadonlySet<string> = new Set(["commit", "msg", "message", "editmsg", "body", "draft", "final", "merge", "tag"]);
const MESSAGE_NAMES: ReadonlySet<string> = new Set(["msg", "merge msg", "tag editmsg", "commit editmsg"]);

/** A name's suffixes, each with its dot; a leading dot starts a name, not a suffix. */
function suffixes(name: string): readonly string[] {
  return name.replace(/^\.+/u, "").split(".").slice(1).map((part) => `.${part}`);
}

/** Whether a file is a commit message, whose body breaks lines on purpose: by its shape, or by a name git or a person gives one. */
export function isCommitMessage(name: string, text: string): boolean {
  const stem = name.slice(0, name.length - (suffixes(name).at(-1) ?? "").length);
  const words = stem.toLowerCase().split(/[-_.\s]+/u).filter((word) => word !== "");
  const named = words.filter((word) => !/^\d+$/u.test(word));
  if (MESSAGE_NAMES.has(words.join(" ")) || (named.includes("commit") && named.every((word) => MESSAGE_WORDS.has(word)))) return true;
  const [subject = "", second] = text.split("\n");

  return CONVENTIONAL_SUBJECT.test(subject) && (second === undefined || second.trim() === "");
}

/** Rejoins a text as the extension requires; one with no rules is unchanged. */
export function rejoin(text: string, extension: string): Rejoined {
  if (MARKDOWN.has(extension)) return rejoinMarkdown(text);
  const prefix = COMMENT_PREFIXES[extension];
  if (prefix === undefined) return { text, changed: 0 };
  const steps: ((current: string) => Rejoined)[] = [
    ...(extension === ".py" ? [rejoinDocstrings] : []),
    ...(prefix === "//" ? [(current: string) => rejoinBlockComments(current, verbatimLines(current, extension))] : []),
    (current) => rejoinLineComments(current, prefix, verbatimLines(current, extension)),
  ];

  return steps.reduce<Rejoined>(
    (done, step) => {
      const next = step(done.text);

      return { text: next.text, changed: done.changed + next.changed };
    },
    { text, changed: 0 },
  );
}

function occurrences(text: string, needle: string): readonly number[] {
  const found: number[] = [];
  for (let index = text.indexOf(needle); index !== -1; index = text.indexOf(needle, index + 1)) found.push(index);

  return found;
}

/** Whether any occurrence of a fragment starts inside an open fence, which the fragment alone cannot show. */
export function insideFence(text: string, needle: string): boolean {
  return occurrences(text, needle).some((index) => {
    const fences = new Fences();
    for (const line of text.slice(0, index).split("\n")) fences.step(line);

    return fences.inside;
  });
}

/** The offset just past a leading frontmatter block, or `undefined` when there is none. */
export function frontmatterEnd(text: string): number | undefined {
  const lines = text.split("\n");
  if (lines[0]?.trim() !== "---") return undefined;
  const close = lines.findIndex((line, index) => index > 0 && line.trim() === "---");

  return close === -1 ? undefined : lines.slice(0, close + 1).reduce((offset, line) => offset + line.length + 1, 0);
}

export function insideFrontmatter(text: string, needle: string): boolean {
  const end = frontmatterEnd(text);

  return end !== undefined && occurrences(text, needle).some((index) => index < end);
}

function insideVerbatim(text: string, needle: string, extension: string): boolean {
  const verbatim = verbatimLines(text, extension);
  const span = needle.split("\n").length;

  return occurrences(text, needle).some((index) => {
    const first = text.slice(0, index).split("\n").length - 1;

    return Array.from({ length: span }, (_value, offset) => first + offset).some((line) => verbatim.has(line));
  });
}

const BEFORE_LAST = -2;

const sameWords = (before: string, after: string): boolean => JSON.stringify(contentWords(before)) === JSON.stringify(contentWords(after));

export type Edit =
  /** The whole file was written. */
  | { readonly kind: "whole" }
  /** Only these fragments were added; `everywhere` when each replaced every occurrence. */
  | { readonly kind: "regions"; readonly regions: readonly string[]; readonly everywhere: boolean };

function rejoinRegions(text: string, extension: string, edit: Extract<Edit, { kind: "regions" }>): Rejoined {
  return edit.regions.reduce<Rejoined>(
    (done, region) => {
      const current = done.text;
      if (!current.includes(region)) return done;
      if (MARKDOWN.has(extension) && (insideFence(current, region) || insideFrontmatter(current, region))) return done;
      if (COMMENT_PREFIXES[extension] !== undefined && insideVerbatim(current, region, extension)) return done;
      const result = rejoin(region, extension);
      if (result.changed === 0 || result.text === region) return done;
      const next = edit.everywhere ? current.replaceAll(region, () => result.text) : current.replace(region, () => result.text);

      return { text: next, changed: done.changed + result.changed };
    },
    { text, changed: 0 },
  );
}

/** Rejoins a file in place and says what happened, or `undefined` when nothing did. A change that would lose or alter a word is not written. */
export function rejoinFile(path: string, edit: Edit): string | undefined {
  if (statSync(path, { throwIfNoEntry: false })?.isFile() !== true) return undefined;
  if (path.split(sep).some((part) => SKIPPED_DIRECTORIES.has(part))) return undefined;
  const name = basename(path);
  const all = suffixes(name).map((suffix) => suffix.toLowerCase());
  /* A `.snippet` file holds example text meant to be read exactly as written. */
  if (all.includes(".snippet") || REQUIREMENTS.test(name)) return undefined;
  let extension = all.at(-1) ?? "";
  if (TEMPLATES.has(extension)) extension = all.at(BEFORE_LAST) ?? extension;
  const bytes = readFileSync(path, "utf8");
  /* Binary or otherwise undecodable content is left alone. */
  if (bytes.includes("\uFFFD") || bytes.includes("\0")) return undefined;
  const windowsEndings = bytes.includes("\r\n");
  const text = bytes.replaceAll("\r\n", "\n");
  if (MARKDOWN.has(extension) && isCommitMessage(name, text)) return undefined;
  if (edit.kind === "regions" && edit.regions.length === 0) return undefined;
  const result = edit.kind === "whole" ? rejoin(text, extension) : rejoinRegions(text, extension, edit);
  if (result.changed === 0 || result.text === text) return undefined;
  if (!sameWords(text, result.text)) return edit.kind === "whole" ? `dewrap: skipped ${path} (content safety check failed, no changes applied)` : undefined;
  writeFileSync(path, windowsEndings ? result.text.replaceAll("\n", "\r\n") : result.text);
  const where = edit.kind === "whole" ? "" : "the edited region of ";

  return `dewrap: joined ${String(result.changed)} hard-wrapped line(s) in ${where}${name}`;
}
