/**
 * Recognising what a line is, shared by the prose, comment and docstring rejoiners.
 */

const FENCE = /^(\s*)(```+|~~~+)/u;
const HEADING = /^\s{0,3}#{1,6}(\s|$)/u;
const RULE = /^\s{0,3}([-*_=])(\s*\1){2,}\s*$/u;
export const LIST_ITEM = /^(\s*)([-*+]|\d+[.)])\s+/u;
/**
 * A footnote definition (`[^1]: text`) or a reference link definition (`[label]: url`).
 */
export const LABEL_DEFINITION = /^\[\^?[^\]]+\]:\s*/u;
const SPEAKER_LABEL = /^\*\*[^*\n]{1,60}:\*\*/u;
const BLOCKQUOTE = /^\s{0,3}>/u;
/* A tag, comment or doctype opening a line. Prose rarely does, and flattening real markup costs more than leaving a rare autolink wrapped. */
const HTML_TAG = /^\s*<\/?[a-zA-Z!]/u;
/* The closing delimiter of a multi-line HTML comment has no `<` to recognise it by. */
const HTML_COMMENT_CLOSE = /^\s*-->/u;
/* A display-math delimiter alone on its line opens or closes a block as a code fence does. */
const MATH_FENCE = /^\s*(\$\$|\\\[|\\\]|\\(?:begin|end)\{(?:align|alignat|equation|gather|multline|eqnarray|cases)\*?\})\s*$/u;
/**
 * Two or more trailing spaces, or a backslash, force a line break inside a paragraph, which has to survive.
 */
export const HARD_BREAK = /(?: {2,}|\\)$/u;
const TAB_WIDTH = 4;

/** Whether a line stands alone and never joins its neighbours. */
export function isStructural(line: string): boolean {
  return line.trim() === "" || HEADING.test(line) || RULE.test(line) || BLOCKQUOTE.test(line) || HTML_TAG.test(line) || HTML_COMMENT_CLOSE.test(line) || line.includes("|");
}

/** Whether a line begins an entry that may continue onto later lines but never joins the entry before it. */
export function startsEntry(line: string): boolean {
  return LIST_ITEM.test(line) || LABEL_DEFINITION.test(line) || SPEAKER_LABEL.test(line);
}

export function isFenceMarker(line: string): boolean {
  return FENCE.test(line) || MATH_FENCE.test(line);
}

/** Follows fenced regions line by line. A code fence is closed only by a run of the same character at least as long; a math fence opens only outside a code fence. */
export class Fences {
  private code: { readonly character: string; readonly length: number } | undefined;

  private math = false;

  get inside(): boolean {
    return this.math || this.code !== undefined;
  }

  /** Takes the next line and says whether it opened or closed a fence. */
  step(line: string): boolean {
    if (this.code !== undefined) {
      const run = /^\s*([`~]+)\s*$/u.exec(line)?.[1] ?? "";
      const { character, length } = this.code;
      if (run.length < length || run !== character.repeat(run.length)) return false;
      this.code = undefined;

      return true;
    }
    if (this.math) {
      this.math = !MATH_FENCE.test(line);

      return !this.math;
    }
    const run = FENCE.exec(line)?.[2];
    if (run !== undefined) {
      this.code = { character: run.charAt(0), length: run.length };

      return true;
    }
    this.math = MATH_FENCE.test(line);

    return this.math;
  }
}

/** The columns of a line's leading white space, a tab advancing to the next multiple of four. */
export function indentColumns(line: string): number {
  let columns = 0;
  for (const character of /^[ \t]*/u.exec(line)?.[0] ?? "") columns += character === "\t" ? TAB_WIDTH - (columns % TAB_WIDTH) : 1;

  return columns;
}

/** The indentation that makes a line indented code. */
export const CODE_INDENT = TAB_WIDTH;

/**
 * Recognises Markdown's indented code: indented four or more columns past the body's base, and not interrupting a paragraph. Inside a list item the threshold moves to the item's content column plus four. Every line outside fences is fed in order.
 */
export class IndentedCode {
  private afterBreak = true;

  private listColumn: number | undefined;

  /** `text` is the line without indentation, empty for a blank line, and `columns` its indentation relative to the body. */
  feed(text: string, columns: number): boolean {
    if (text === "") {
      this.afterBreak = true;

      return false;
    }
    if (this.afterBreak && columns >= (this.listColumn ?? 0) + CODE_INDENT) return true;
    const item = LIST_ITEM.exec(text);
    if (item !== null) this.listColumn = columns + item[0].length;
    else if (columns === 0 && this.afterBreak) this.listColumn = undefined;
    this.afterBreak = isStructural(text) || isFenceMarker(text);

    return false;
  }
}

const CODE_END = /(?:[{([\\]|=>)$/u;
const CODE_START = /^(?:[})\]]|\$ |(?:const|let|var)\s+[\p{L}\p{N}_$]+\s*[=:;,]|def\s+[\p{L}\p{N}_]+\(.*\):$|class\s+[\p{L}\p{N}_]+\(.*\):$|from\s+[\p{L}\p{N}_.]+\s+import\b|import\s+(?:.+\s+from\s+)?["'])/u;
const CODE_ASSIGNMENT = /^[\p{L}\p{N}_$.[\]'"-]+\s=\s?\S/u;
const CODE_CALL = /^[\p{L}\p{N}_$.]+\(/u;
const CODE_CALL_EVIDENCE = /[;,{"'`]|=>|\)$|^[^)]*$/u;
const SHELL_COMMAND = /^(?:sudo\s+)?(?:git|docker|npm|pnpm|npx|cd|echo|curl|ssh|kubectl|python3?|node|cp|mv|rm|ls|cat|mkdir|chmod|export)\s+(?:-\S|\$\S|[./~]\S*\/|["'])/u;

/** Whether a comment's text reads as commented-out code. Deliberately broad: a missed join leaves a wrapped line alone, while a wrong one corrupts code. */
export function looksLikeCode(text: string): boolean {
  if (CODE_END.test(text) || CODE_START.test(text) || CODE_ASSIGNMENT.test(text) || text.includes("=>") || SHELL_COMMAND.test(text)) return true;

  return CODE_CALL.test(text) && CODE_CALL_EVIDENCE.test(text);
}

const LEADER = /^\s*(?:#{1,6}(?=\s|$)|\/\/|--(?=\s|$)|;|%|#|[-*+](?=\s|$)|\d+[.)](?=\s|$)|>)\s*/u;

/** The words of a text without each line's leading marker: the same before and after a rejoining that lost nothing. */
export function contentWords(text: string): readonly string[] {
  return text.split("\n").flatMap((line) => line.replace(LEADER, "").split(/\s+/u).filter((word) => word !== ""));
}

export interface Rejoined {
  readonly text: string;
  /** How many line breaks were removed. */
  readonly changed: number;
}
