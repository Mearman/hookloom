/**
 * Joins wrapped prose in line comments and in `*`-led block comments.
 */
import { CODE_INDENT, Fences, IndentedCode, LIST_ITEM, type Rejoined, indentColumns, isFenceMarker, isStructural, looksLikeCode, startsEntry } from "./lines.ts";

const TAG = /^@[\p{L}\p{N}_]/u;
const SEPARATOR = /^[-=*_#]{3,}$/u;
/* cloud-init requires exactly this first line, which would otherwise read as a comment. */
const CLOUD_CONFIG = /^#cloud-config\b/u;
/* Inline script metadata is TOML held in comments. */
const SCRIPT_METADATA_FENCE = /^#\s*\/\/\//u;
/* Batch scheduler directives are one per line. */
const DIRECTIVE = /^[A-Z][A-Z0-9_]+\s+(?:-{1,2}\S|\$)/u;
const BLOCK_OPEN = /^(\s*)(\/\*\*?)(?:\s+(\S.*))?$/u;
const BLOCK_CLOSE = /^\s*\*\/\s*$/u;
const STAR_LINE = /^(\s*)\*(\s?)(.*)$/u;

interface StarLine {
  readonly indent: string;
  readonly content: string;
  /** The text after the star and its separating space, keeping its own indentation. */
  readonly raw: string;
}

const starred = (indent: string, content: string): string => (content === "" ? `${indent}*` : `${indent}* ${content}`);

/* Everything that ends a run of prose inside a block comment. */
function endsRun(content: string): boolean {
  return isStructural(content) || SEPARATOR.test(content) || TAG.test(content) || startsEntry(content) || isFenceMarker(content) || looksLikeCode(content);
}

function rejoinBody(body: readonly StarLine[]): { readonly lines: string[]; readonly changed: number } {
  const lines: string[] = [];
  let changed = 0;
  const fences = new Fences();
  const code = new IndentedCode();
  let example = false;
  for (let index = 0; index < body.length; ) {
    const { indent, content, raw } = body[index] ?? { indent: "", content: "", raw: "" };
    index += 1;
    /* Everything under `@example`, up to the next tag, is sample code. */
    if (content.startsWith("@example")) example = true;
    else if (example && TAG.test(content)) example = false;
    if (example) {
      lines.push(starred(indent, raw));
    } else if (fences.step(content)) {
      code.feed(content, indentColumns(raw));
      lines.push(starred(indent, content));
    } else if (fences.inside || isStructural(content) || SEPARATOR.test(content)) {
      if (!fences.inside) code.feed(content, indentColumns(raw));
      lines.push(starred(indent, content));
    } else if (code.feed(content, indentColumns(raw)) || looksLikeCode(content)) {
      lines.push(starred(indent, raw));
    } else {
      const block = [content];
      for (let next = body[index]; next?.indent === indent && !endsRun(next.content); next = body[index]) {
        block.push(next.content);
        index += 1;
      }
      lines.push(starred(indent, block.length > 1 ? block.join(" ") : content));
      changed += block.length - 1;
    }
  }

  return { lines, changed };
}

/* The lines of a well-formed block comment's body and where it closes, or `undefined`. */
function blockBody(lines: readonly string[], start: number): { readonly body: readonly StarLine[]; readonly close: number } | undefined {
  const body: StarLine[] = [];
  for (let index = start; index < lines.length; index += 1) {
    const line = lines[index] ?? "";
    if (BLOCK_CLOSE.test(line)) return { body, close: index };
    const star = STAR_LINE.exec(line);
    if (star === null) return undefined;
    const [, indent = "", , text = ""] = star;
    body.push({ indent, content: text.trim(), raw: text.trimEnd() });
  }

  return undefined;
}

export function rejoinBlockComments(text: string, verbatim: ReadonlySet<number> = new Set()): Rejoined {
  const lines = text.split("\n");
  const output: string[] = [];
  let changed = 0;
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index] ?? "";
    const open = BLOCK_OPEN.exec(line);
    /* A comment closed on its opening line has nothing to join. */
    const block = open === null || line.includes("*/") || verbatim.has(index) ? undefined : blockBody(lines, index + 1);
    if (open === null || block === undefined) {
      output.push(line);
      continue;
    }
    const [, indent = "", marker = "", first = ""] = open;
    const opening = first.trim();
    if (opening === "") {
      const merged = rejoinBody(block.body);
      output.push(line, ...merged.lines);
      changed += merged.changed;
    } else {
      /* A first sentence on the opening line joins the paragraph that follows it. */
      const starIndent = block.body[0]?.indent ?? `${indent} `;
      const merged = rejoinBody([{ indent: starIndent, content: opening, raw: opening }, ...block.body]);
      const [head = "", ...rest] = merged.lines;
      const content = STAR_LINE.exec(head)?.[3] ?? head;
      output.push(content === "" ? `${indent}${marker}` : `${indent}${marker} ${content}`, ...rest);
      changed += merged.changed + 1;
    }
    output.push(lines[block.close] ?? "");
    index = block.close;
  }

  return { text: output.join("\n"), changed };
}

interface Comment {
  readonly indent: string;
  /** The one space between the marker and the text, or empty. */
  readonly space: string;
  readonly content: string;
  /** The text without any extra marker. */
  readonly words: string;
  /** An extra documentation marker attached to the comment marker, such as the third slash of `///`. */
  readonly extra: string;
}

/* A doubled marker counts only when attached to the comment marker; after a space it is content. `#` is never doubled: `##` is a heading inside a comment. */
function splitMarker(content: string, prefix: string, space: string): { readonly words: string; readonly extra: string } {
  const trimmed = content.trim();
  if (prefix === "#" || space !== "") return { words: trimmed, extra: "" };
  if (prefix === "//" && trimmed.startsWith("!")) return { words: trimmed.slice(1).trimStart(), extra: "!" };
  const repeated = prefix.charAt(prefix.length - 1);
  let count = 0;
  while (trimmed[count] === repeated) count += 1;

  return count === 0 ? { words: trimmed, extra: "" } : { words: trimmed.slice(count).trimStart(), extra: repeated.repeat(count) };
}

/* Four or more columns after the marker and its separating space make a Markdown code line. */
function isIndentedCode({ content, space, extra }: Comment): boolean {
  if (space === "\t") return true;
  let rest = content.slice(extra.length);
  if (extra !== "" && rest.startsWith(" ")) rest = rest.slice(1);

  return rest.trim() !== "" && indentColumns(rest) >= CODE_INDENT;
}

export function rejoinLineComments(text: string, prefix: string, verbatim: ReadonlySet<number> = new Set()): Rejoined {
  const pattern = new RegExp(`^(\\s*)${prefix.replaceAll(/[.*+?^$()|[\]{}\\/]/gu, "\\$&")}(\\s?)(.*)$`, "u");
  const lines = text.split("\n");
  const output: string[] = [];
  let changed = 0;
  let metadata = false;
  const fences = new Fences();
  const parse = (line: string): Comment | undefined => {
    const match = pattern.exec(line);
    if (match === null) return undefined;
    const [, indent = "", space = "", content = ""] = match;

    return { indent, space, content, ...splitMarker(content, prefix, space) };
  };
  const special = (line: string): boolean => line.startsWith("#!") || CLOUD_CONFIG.test(line) || SCRIPT_METADATA_FENCE.test(line);
  const isDirective = (words: string): boolean => prefix === "#" && DIRECTIVE.test(words);
  const continuation = (index: number, first: Comment): string | undefined => {
    const line = lines[index];
    if (line === undefined || verbatim.has(index) || special(line.trim())) return undefined;
    const next = parse(line);
    if (next?.indent !== first.indent || next.extra !== first.extra) return undefined;
    const { words } = next;
    const ends = isIndentedCode(next) || looksLikeCode(words) || isStructural(words) || TAG.test(words) || SEPARATOR.test(words) || startsEntry(words) || isFenceMarker(words) || isDirective(words);

    return ends ? undefined : words;
  };

  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index] ?? "";
    const stripped = line.trim();
    if (!verbatim.has(index) && SCRIPT_METADATA_FENCE.test(stripped)) {
      metadata = !metadata;
      output.push(line);
      continue;
    }
    const comment = verbatim.has(index) || metadata || stripped.startsWith("#!") || CLOUD_CONFIG.test(stripped) ? undefined : parse(line);
    if (comment === undefined || fences.step(comment.words) || fences.inside) {
      output.push(line);
      continue;
    }
    const { words, content, indent, extra } = comment;
    if (isIndentedCode(comment) || looksLikeCode(words) || isStructural(words) || TAG.test(words) || SEPARATOR.test(words) || LIST_ITEM.test(content) || isDirective(words)) {
      output.push(line);
      continue;
    }
    const block = [words];
    for (let next = continuation(index + 1, comment); next !== undefined; next = continuation(index + block.length, comment)) block.push(next);
    output.push(block.length > 1 ? `${indent}${prefix}${extra} ${block.join(" ")}` : line);
    changed += block.length - 1;
    index += block.length - 1;
  }

  return { text: output.join("\n"), changed };
}
