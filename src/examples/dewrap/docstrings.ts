/**
 * Joins wrapped prose inside Python docstrings. A triple-quoted region is touched only when it opens its line (with an optional `r`, `b` or `u` prefix) where a docstring can stand, so other multi-line strings are left alone.
 */
import { Fences, IndentedCode, type Rejoined, indentColumns, isFenceMarker, isStructural, looksLikeCode, startsEntry } from "./lines.ts";

const DOCTEST = /^\s*(>>>|\.\.\.)/u;
const OPENER = /^(\s*)([rRbBuU]{0,2})("""|''')(.*)$/u;

type Item = { readonly kind: "blank" } | { readonly kind: "line"; readonly indent: string; readonly content: string; readonly raw: string };
type Output = { readonly kind: "blank" } | { readonly kind: "text"; readonly indent: string; readonly text: string } | { readonly kind: "as-is"; readonly raw: string };

/**
 * A docstring is the first statement of a module, class or function: nothing precedes it, or a header ending in a colon, or a comment.
 */
export function isDocstringPosition(previous: string | undefined): boolean {
  if (previous === undefined) return true;
  const trimmed = previous.trimEnd();

  return trimmed.endsWith(":") || trimmed.trimStart().startsWith("#");
}

function standsAlone(raw: string): boolean {
  const text = raw.trim();

  return DOCTEST.test(raw) || looksLikeCode(text) || isFenceMarker(raw) || startsEntry(text) || isStructural(text);
}

function merge(items: readonly Item[], base: number): Output[] {
  const output: Output[] = [];
  let run: { indent: string; words: string[] } | undefined;
  const flush = (): void => {
    if (run !== undefined) output.push({ kind: "text", indent: run.indent, text: run.words.join(" ") });
    run = undefined;
  };
  const fences = new Fences();
  const code = new IndentedCode();
  for (const item of items) {
    if (item.kind === "blank") {
      code.feed("", 0);
      flush();
      output.push(item);
      continue;
    }
    const { indent, content, raw } = item;
    const columns = Math.max(0, indentColumns(raw) - base);
    const marker = fences.step(raw);
    if (marker) code.feed(content, columns);
    if (marker || fences.inside || code.feed(content, columns) || standsAlone(raw)) {
      flush();
      output.push({ kind: "as-is", raw });
    } else if (run?.indent === indent) {
      run.words.push(content);
    } else {
      flush();
      run = { indent, words: [content] };
    }
  }
  flush();

  return output;
}

function render(item: Output): string {
  if (item.kind === "blank") return "";

  return item.kind === "as-is" ? item.raw : `${item.indent}${item.text}`;
}

const indentOf = (line: string): string => /^\s*/u.exec(line)?.[0] ?? "";

/* The rewritten lines of one docstring, from its opening line to its closing one. */
function rewrite(opener: RegExpExecArray, inside: readonly string[], closing: string): readonly string[] {
  const [, indent = "", prefix = "", quote = "", trailing = ""] = opener;
  const before = closing.slice(0, closing.indexOf(quote));
  const closingIndent = indentOf(closing);
  const [openerText, closerText] = [trailing.trim() !== "", before.trim() !== ""];
  const items = inside.map((raw): Item => (raw.trim() === "" ? { kind: "blank" } : { kind: "line", indent: indentOf(raw), content: raw.trim(), raw }));
  const body = merge(items, indentColumns(indent));
  const start = `${indent}${prefix}${quote}`;
  /* Two physical lines, both carrying text, join directly. */
  if (openerText && closerText && body.length === 0) return [`${start}${trailing.trimEnd()} ${before.trim()}${quote}`];

  const output: string[] = [];
  const [first] = body;
  if (openerText && first?.kind === "text" && first.indent === indent) {
    output.push(`${start}${trailing.trimEnd()} ${first.text}`);
    body.shift();
  } else {
    output.push(openerText ? `${start}${trailing.trimEnd()}` : start);
  }
  const last = body.at(-1);
  if (closerText && last?.kind === "text" && last.indent === closingIndent) {
    body.pop();

    return [...output, ...body.map(render), `${closingIndent}${last.text} ${before.trim()}${quote}`];
  }

  return [...output, ...body.map(render), `${closingIndent}${closerText ? before.trim() : ""}${quote}`];
}

export function rejoinDocstrings(text: string): Rejoined {
  const lines = text.split("\n");
  const output: string[] = [];
  let changed = 0;
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index] ?? "";
    const opener = OPENER.exec(line);
    const quote = opener?.[3] ?? "";
    const applies = opener !== null && !(opener[4] ?? "").trimEnd().endsWith(quote) && isDocstringPosition(lines.slice(0, index).findLast((previous) => previous.trim() !== ""));
    const close = applies ? lines.findIndex((candidate, at) => at > index && candidate.includes(quote)) : -1;
    if (opener === null || close === -1) {
      output.push(line);
      continue;
    }
    const rewritten = rewrite(opener, lines.slice(index + 1, close), lines[close] ?? "");
    output.push(...rewritten);
    changed += close - index + 1 - rewritten.length;
    index = close;
  }

  return { text: output.join("\n"), changed };
}
