/**
 * Finds an em-dash (U+2014), or a double hyphen with spaces either side used as a dash.
 *
 * What counts depends on where the text lives. In prose both count, outside fenced and inline code, so commands can still be quoted. In source code an em-dash counts anywhere and the double hyphen only in comments and Python docstrings, because elsewhere it is usually syntax. In HTML-like markup both count in text and comments only. In any other file only the em-dash counts.
 */
import { basename, extname } from "node:path";
import { type Syntax, byExtension, byInterpreter, byName, python } from "./syntax.ts";

/* Written as a code point so that this file holds none itself. */
const EM_DASH_CODE_POINT = 0x2014;
export const EM_DASH = String.fromCodePoint(EM_DASH_CODE_POINT);
/* Exactly two hyphens with white space on both sides, so a longer rule or table separator never matches. */
const SPACED_DOUBLE_HYPHEN = /(?<=\s)--(?=\s)/gu;
const FENCE = /^\s*(?:```+|~~~+)/u;
const INLINE_CODE = /(`+)(?:(?!\1).)+?\1/gu;
const PROSE_EXTENSIONS: ReadonlySet<string> = new Set([".md", ".markdown", ".mdx", ".mdc", ".txt", ".rst", ".adoc", ".asciidoc", ".org", ".tex", ".textile", ".wiki"]);
const PROSE_NAMES: ReadonlySet<string> = new Set(["README", "LICENSE", "LICENCE", "NOTICE", "AUTHORS", "CONTRIBUTORS", "CHANGELOG", "CHANGES", "HISTORY", "COPYING", "TODO", "COMMIT_EDITMSG", "MERGE_MSG", "TAG_EDITMSG", "SQUASH_MSG", "EDIT_DESCRIPTION"]);
const MARKUP_EXTENSIONS: ReadonlySet<string> = new Set([".html", ".htm", ".xhtml", ".xml", ".svg", ".vue", ".svelte", ".astro", ".xsl", ".xslt", ".plist"]);
/* A template suffix says nothing about the language beneath it, so the suffix before it decides. */
const TEMPLATE_EXTENSIONS: ReadonlySet<string> = new Set([".tpl", ".j2", ".jinja", ".jinja2", ".mustache", ".hbs", ".ejs", ".tmpl", ".erb", ".liquid"]);
const PYTHON_EXTENSIONS: ReadonlySet<string> = new Set([".py", ".pyi", ".pyw"]);
const CHARACTER_LITERAL = /'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])'/uy;

export type Pattern = "em-dash" | "spaced double hyphen";

export interface Finding {
  readonly line: number;
  readonly text: string;
  readonly what: Pattern;
}

interface Segment {
  readonly line: number;
  readonly text: string;
}

function found(count: number, line: number, text: string, what: Pattern): readonly Finding[] {
  return Array.from({ length: count }, () => ({ line, text: text.trim(), what }));
}

const withoutInlineCode = (text: string): string => text.replaceAll(INLINE_CODE, "");

function hyphens({ line, text }: Segment): readonly Finding[] {
  return found(withoutInlineCode(text).match(SPACED_DOUBLE_HYPHEN)?.length ?? 0, line, text, "spaced double hyphen");
}

function emDashes({ line, text }: Segment, skipInlineCode: boolean): readonly Finding[] {
  return found((skipInlineCode ? withoutInlineCode(text) : text).split(EM_DASH).length - 1, line, text, "em-dash");
}

function numbered(text: string, first = 1): readonly Segment[] {
  return text.split(/\r?\n/u).map((line, offset) => ({ line: first + offset, text: line }));
}

/** Both patterns anywhere in prose, outside code blocks and spans. */
export function checkProse(text: string): readonly Finding[] {
  let fenced = false;

  return numbered(text).flatMap((segment) => {
    if (FENCE.test(segment.text)) {
      fenced = !fenced;

      return [];
    }

    return fenced ? [] : [...emDashes(segment, true), ...hyphens(segment)];
  });
}

function lineAt(text: string, offset: number): number {
  return text.slice(0, offset).split("\n").length;
}

function skipString(text: string, start: number, quote: string, syntax: Syntax): number {
  const closer = quote === "[[" ? "]]" : quote;
  let position = start + quote.length;
  while (position < text.length) {
    if (syntax.strings[quote] === true && text[position] === "\\") {
      position += 2;
      continue;
    }
    if (text.startsWith(closer, position)) return position + closer.length;
    if (text[position] === "\n" && !syntax.multiline.includes(quote)) return position;
    position += 1;
  }

  return text.length;
}

function escaped(text: string): string {
  return text.replaceAll(/[.*+?^${}()|[\]\\]/gu, "\\$&");
}

interface Lexed {
  readonly comments: readonly Segment[];
  /** The span of every string literal. */
  readonly strings: readonly (readonly [number, number])[];
}

function lex(text: string, syntax: Syntax): Lexed {
  const comments: Segment[] = [];
  const strings: (readonly [number, number])[] = [];
  const openers = [...Object.keys(syntax.strings), ...syntax.blockComments.map(([open]) => open), ...syntax.lineComments].toSorted((left, right) => right.length - left.length);
  if (openers.length === 0) return { comments, strings };
  const opening = new RegExp(openers.map(escaped).join("|"), "gu");
  const comment = (start: number, end: number): void => {
    comments.push(...numbered(text.slice(start, end), lineAt(text, start)));
  };
  let position = 0;
  for (;;) {
    opening.lastIndex = position;
    const match = opening.exec(text);
    if (match === null) return { comments, strings };
    const start = match.index;
    position = start + 1;
    /* Every delimiter that fits here, longest first, so `--[[` wins over `--` and a marker needing a space falls through to the next. */
    for (const opener of openers.filter((candidate) => text.startsWith(candidate, start))) {
      const closer = syntax.blockComments.find(([open]) => open === opener)?.[1];
      if (closer !== undefined) {
        const close = text.indexOf(closer, start + opener.length);
        const end = close === -1 ? text.length : close;
        comment(start + opener.length, end);
        position = end + closer.length;
      } else if (syntax.lineComments.includes(opener)) {
        if (syntax.commentNeedsSpace === true && start > 0 && !/\s/u.test(text[start - 1] ?? "")) continue;
        const newline = text.indexOf("\n", start);
        const end = newline === -1 ? text.length : newline;
        comment(start + opener.length, end);
        position = end;
      } else if (opener === "'" && syntax.characterLiterals === true) {
        CHARACTER_LITERAL.lastIndex = start;
        position = CHARACTER_LITERAL.test(text) ? CHARACTER_LITERAL.lastIndex : start + 1;
      } else {
        position = skipString(text, start, opener, syntax);
        strings.push([start, position]);
      }
      break;
    }
  }
}

/* A docstring is a string literal that is a whole statement: nothing but indentation before it on its line, outside any bracket, and nothing but a comment after it. */
function docstrings(text: string, strings: Lexed["strings"]): readonly Segment[] {
  return strings.flatMap(([start, end]) => {
    const lineStart = text.lastIndexOf("\n", start - 1) + 1;
    const before = text.slice(0, start);
    const code = strings.filter(([, finish]) => finish <= start).reduceRight((rest, [from, to]) => rest.slice(0, from) + rest.slice(to), before).replaceAll(/#[^\n]*/gu, "");
    const depth = (code.match(/[([{]/gu)?.length ?? 0) - (code.match(/[)\]}]/gu)?.length ?? 0);
    const prefix = text.slice(lineStart, start);
    const after = /^[^\n]*/u.exec(text.slice(end))?.[0] ?? "";
    const whole = /^\s*[rRbBuUfF]{0,2}$/u.test(prefix) && depth === 0 && /^\s*(?:#.*)?$/u.test(after) && !/\\\r?\n$/u.test(text.slice(0, lineStart));

    return whole ? numbered(text.slice(start, end), lineAt(text, start)) : [];
  });
}

function blank(text: string, pattern: Readonly<RegExp>): string {
  return text.replaceAll(pattern, (match) => match.replaceAll(/[^\n]/gu, " "));
}

function checkMarkup(text: string): readonly Finding[] {
  const comments = [...text.matchAll(/<!--([\s\S]*?)-->/gu)].flatMap((match) => numbered(match[1] ?? "", lineAt(text, match.index + "<!--".length)));
  const visible = blank(blank(blank(text, /<!--[\s\S]*?-->/gu), /<(script|style|pre|code|textarea)\b[\s\S]*?<\/\1\s*>/giu), /<[^>]*>/gu);

  const segments = [...comments, ...numbered(visible)];

  return [...segments.flatMap((segment) => emDashes(segment, true)), ...segments.flatMap(hyphens)];
}

type Kind = "prose" | "markup" | "python" | "other" | Syntax;

function kindOf(path: string, text: string): Kind {
  const name = basename(path);
  let extension = extname(name).toLowerCase();
  if (TEMPLATE_EXTENSIONS.has(extension) && extname(name.slice(0, -extension.length)) !== "") extension = extname(name.slice(0, -extension.length)).toLowerCase();
  /* A name that is only a suffix, such as `.envrc`, is that suffix. */
  if (extension === "" && name.startsWith(".")) extension = name.toLowerCase();
  if (PROSE_EXTENSIONS.has(extension) || PROSE_NAMES.has(name.toUpperCase())) return "prose";
  if (MARKUP_EXTENSIONS.has(extension)) return "markup";
  if (PYTHON_EXTENSIONS.has(extension)) return "python";
  const known = byExtension[extension] ?? byName[name];
  if (known !== undefined) return known;
  const interpreter = /^#!\s*(?:\/usr\/bin\/env\s+(?:-\S+\s+)*)?(\S+)/u.exec(text)?.[1]?.split("/").at(-1);
  if (interpreter === undefined) return "other";
  if (interpreter.startsWith("python")) return "python";

  return byInterpreter.find(([prefix]) => interpreter.startsWith(prefix))?.[1] ?? "other";
}

/** The findings in a whole file, by the rules its name, or failing that its first line, selects. */
export function checkFile(path: string, text: string): readonly Finding[] {
  const kind = kindOf(path, text);
  if (kind === "prose") return checkProse(text);
  if (kind === "markup") return checkMarkup(text);
  const everywhere = numbered(text).flatMap((segment) => emDashes(segment, false));
  if (kind === "other") return everywhere;
  const lexed = lex(text, kind === "python" ? python : kind);
  const commented = kind === "python" ? [...lexed.comments, ...docstrings(text, lexed.strings)] : lexed.comments;

  return [...everywhere, ...commented.flatMap(hyphens)];
}

const SHOWN_LINES = 10;
const SHOWN_CHARACTERS = 160;

export function describeFindings(findings: readonly Finding[]): string {
  const distinct = [...new Map(findings.map((finding) => [JSON.stringify(finding), finding])).values()];
  const shown = distinct.slice(0, SHOWN_LINES).map(({ line, what, text }) => `  line ${String(line)} (${what}): ${text.slice(0, SHOWN_CHARACTERS)}`);

  return [...shown, ...(distinct.length > SHOWN_LINES ? [`  ...and ${String(distinct.length - SHOWN_LINES)} more`] : [])].join("\n");
}
