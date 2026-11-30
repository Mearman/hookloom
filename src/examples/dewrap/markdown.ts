/**
 * Joins the hard-wrapped paragraphs of a Markdown or plain-text document, leaving frontmatter, fences, raw HTML, code and structural lines alone.
 */
import { Fences, HARD_BREAK, IndentedCode, LABEL_DEFINITION, LIST_ITEM, type Rejoined, indentColumns, isFenceMarker, isStructural, startsEntry } from "./lines.ts";

/* HTML elements whose content is never reflowed by a renderer, so its line breaks always matter. */
const RAW_OPEN = /^\s*<(pre|script|style|textarea)\b/iu;
const RAW_CLOSE = /<\/(pre|script|style|textarea)\s*>/iu;

/** The number of leading lines that are YAML frontmatter, delimiters included. */
function frontmatterLines(lines: readonly string[]): number {
  if (lines[0]?.trim() !== "---") return 0;
  const close = lines.findIndex((line, index) => index > 0 && line.trim() === "---");

  return close === -1 ? lines.length : close + 1;
}

function joined(block: readonly string[]): string {
  const [first = ""] = block;
  const marker = LIST_ITEM.exec(first) ?? LABEL_DEFINITION.exec(first);
  const prefix = marker === null ? (/^\s*/u.exec(first)?.[0] ?? "") : first.slice(0, marker[0].length);
  const parts = [marker === null ? first.trim() : first.slice(marker[0].length).trim(), ...block.slice(1).map((line) => line.trim())];
  /* A hard break can only end the block, and is put back so the line still renders as a break. */
  const hardBreak = HARD_BREAK.exec(block.at(-1) ?? "")?.[0] ?? "";

  return prefix + parts.filter((part) => part !== "").join(" ") + hardBreak;
}

export function rejoinMarkdown(text: string): Rejoined {
  const lines = text.split("\n");
  let index = frontmatterLines(lines);
  const output = lines.slice(0, index);
  let changed = 0;
  const fences = new Fences();
  const code = new IndentedCode();
  let raw = false;
  while (index < lines.length) {
    const line = lines[index] ?? "";
    index += 1;
    if (raw) {
      output.push(line);
      raw = !RAW_CLOSE.test(line);
    } else if (RAW_OPEN.test(line) && !RAW_CLOSE.test(line)) {
      raw = true;
      output.push(line);
    } else if (fences.step(line)) {
      code.feed(line.trim(), indentColumns(line));
      output.push(line);
    } else if (fences.inside || code.feed(line.trim(), indentColumns(line)) || isStructural(line)) {
      output.push(line);
    } else {
      const block = [line];
      while (index < lines.length && !HARD_BREAK.test(block.at(-1) ?? "")) {
        const next = lines[index] ?? "";
        if (isFenceMarker(next) || isStructural(next) || startsEntry(next)) break;
        block.push(next);
        index += 1;
      }
      output.push(block.length > 1 ? joined(block) : line);
      changed += block.length - 1;
    }
  }

  return { text: output.join("\n"), changed };
}
