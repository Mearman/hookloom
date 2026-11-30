/**
 * Finds the lines of a source file that begin inside a string, template literal, here-document or YAML block scalar, where a line that looks like a comment is data.
 */

interface Rules {
  readonly line: string;
  readonly block?: readonly [string, string];
  /** Quotes whose strings end with their line. */
  readonly single: string;
  /** Quotes whose strings may span lines. */
  readonly multi: string;
  readonly triple: readonly string[];
  readonly template?: boolean;
  readonly heredoc?: boolean;
  /** Delimiters inside which a backslash is literal. */
  readonly literal?: readonly string[];
  readonly rust?: boolean;
  readonly luaClose?: boolean;
}

type Frame =
  | { readonly kind: "block"; readonly closer: string }
  | { readonly kind: "string"; readonly closer: string; readonly literal: boolean }
  | { readonly kind: "template" }
  | { readonly kind: "expression"; readonly depth: number }
  | { readonly kind: "heredoc"; readonly terminator: string; readonly style: string };

const HEREDOC = /<<([~-]?)\s*(?:'([A-Za-z_]\w*)'|"([A-Za-z_]\w*)"|\\?([A-Za-z_]\w*))/uy;
const RUST_CHARACTER = /'(?:\\.[^']*|[^'\\])'/uy;
const RUST_RAW = /r(#*)"/uy;
const BLOCK_SCALAR = /^(\s*)(?:-\s+)*(?:[^\s#][^#]*?:\s+)?[|>][+-]?\d*\s*(?:#.*)?$/u;

const slashes = { line: "//", block: ["/*", "*/"] } as const;
const javascript: Rules = { ...slashes, single: "\"'", multi: "", triple: [], template: true };
const c: Rules = { ...slashes, single: "\"'", multi: "", triple: [] };
const tripleC: Rules = { ...c, triple: ['"""'] };
const hash: Rules = { line: "#", single: "", multi: "\"'", triple: [], heredoc: true };
const lisp: Rules = { line: ";", single: "", multi: '"', triple: [] };

function group(rules: Rules, extensions: string): Record<string, Rules> {
  return Object.fromEntries(extensions.split(" ").map((extension) => [extension, rules]));
}

const RULES: Readonly<Record<string, Rules>> = {
  ...group(javascript, ".ts .tsx .js .jsx .mjs .cjs"),
  ...group(c, ".c .h .cpp .hpp .cc .zig"),
  ...group(tripleC, ".java .kt .kts .scala .swift"),
  ...group({ ...c, triple: ['"""', "'''"] }, ".dart"),
  ...group({ ...c, multi: "`", literal: ["`"] }, ".go"),
  ...group({ ...slashes, single: "", multi: '"', triple: [], rust: true }, ".rs"),
  ...group({ line: "#", single: "\"'", multi: "", triple: ['"""', "'''"] }, ".py"),
  ...group({ ...hash, literal: ["'"] }, ".sh .bash .zsh"),
  ...group(hash, ".rb .pl .tf .hcl"),
  ...group({ line: "#", single: "\"'", multi: "", triple: ['"""', "'''"], literal: ["'", "'''"] }, ".toml"),
  ...group({ line: "--", block: ["/*", "*/"], single: "", multi: "'", triple: [], literal: ["'"] }, ".sql"),
  ...group({ line: "--", single: "\"'", multi: "", triple: ["[["], luaClose: true }, ".lua"),
  ...group(lisp, ".lisp .clj .cljs .el"),
};

function blockScalarLines(lines: readonly string[]): ReadonlySet<number> {
  const verbatim = new Set<number>();
  for (let index = 0; index < lines.length; ) {
    const match = BLOCK_SCALAR.exec(lines[index] ?? "");
    index += 1;
    if (match === null) continue;
    const base = (match[1] ?? "").length;
    for (let line = lines[index]; line !== undefined && (line.trim() === "" || line.length - line.trimStart().length > base); line = lines[index]) {
      verbatim.add(index);
      index += 1;
    }
  }

  return verbatim;
}

/* Where a string body from `index` ends, or `undefined` when it continues on the next line. */
function closes(line: string, index: number, closer: string, escapes: boolean): number | undefined {
  for (let position = index; position < line.length; ) {
    if (escapes && line[position] === "\\") position += 2;
    else if (line.startsWith(closer, position)) return position + closer.length;
    else position += 1;
  }

  return undefined;
}

/* Matches a sticky pattern at one position. */
function sticky(pattern: Readonly<RegExp>, line: string, index: number): RegExpExecArray | null {
  const positioned = new RegExp(pattern);
  positioned.lastIndex = index;

  return positioned.exec(line);
}

class Lexer {
  /* Here-documents opened on the line being read, which start after it. */
  private readonly pending: Frame[] = [];

  readonly stack: Frame[] = [];

  private readonly rules: Rules;

  constructor(rules: Rules) {
    this.rules = rules;
  }

  /** Reads one line, then opens the here-documents it started. */
  line(line: string): void {
    for (let index: number | undefined = 0; index !== undefined && index < line.length; ) index = this.token(line, index);
    this.stack.push(...this.pending.splice(0).toReversed());
  }

  /* Takes one token at `index` and returns where the next begins, or `undefined` when nothing more on the line matters. */
  private token(line: string, index: number): number | undefined {
    const top = this.stack.at(-1);
    if (top?.kind === "block") {
      const end = line.indexOf(top.closer, index);
      if (end === -1) return undefined;
      this.stack.pop();

      return end + top.closer.length;
    }
    if (top?.kind === "string") {
      const end = closes(line, index, top.closer, !top.literal && this.rules.literal?.includes(top.closer) !== true);
      if (end !== undefined) this.stack.pop();

      return end;
    }
    if (top?.kind === "template") {
      if (line[index] === "\\") return index + 2;
      if (line[index] === "`") {
        this.stack.pop();

        return index + 1;
      }
      if (!line.startsWith("${", index)) return index + 1;
      this.stack.push({ kind: "expression", depth: 0 });

      return index + "${".length;
    }

    return this.code(line, index);
  }

  private code(line: string, index: number): number | undefined {
    const { rules, stack } = this;
    const character = line.charAt(index);
    const top = stack.at(-1);
    if (line.startsWith(rules.line, index) && (rules.line !== "#" || index === 0 || " \t;|&(".includes(line.charAt(index - 1)) || rules.heredoc !== true)) return undefined;
    if (rules.block !== undefined && line.startsWith(rules.block[0], index)) {
      stack.push({ kind: "block", closer: rules.block[1] });

      return index + rules.block[0].length;
    }
    if (rules.rust === true) {
      const raw = sticky(RUST_RAW, line, index);
      if (raw !== null && (index === 0 || !/[\p{L}\p{N}_]/u.test(line.charAt(index - 1)))) {
        stack.push({ kind: "string", closer: `"${raw[1] ?? ""}`, literal: true });

        return index + raw[0].length;
      }
      const literal = sticky(RUST_CHARACTER, line, index);
      if (literal !== null) return index + literal[0].length;
    }
    const triple = rules.triple.find((candidate) => line.startsWith(candidate, index));
    if (triple !== undefined) {
      stack.push({ kind: "string", closer: rules.luaClose === true ? "]]" : triple, literal: false });

      return index + triple.length;
    }
    if (top?.kind === "expression") {
      if (character === "{") stack[stack.length - 1] = { kind: "expression", depth: top.depth + 1 };
      else if (character === "}") {
        if (top.depth === 0) stack.pop();
        else stack[stack.length - 1] = { kind: "expression", depth: top.depth - 1 };
      }
    }
    if (character === "`" && rules.template === true) {
      stack.push({ kind: "template" });

      return index + 1;
    }
    if (rules.multi.includes(character)) {
      stack.push({ kind: "string", closer: character, literal: false });

      return index + 1;
    }
    if (rules.single.includes(character)) return closes(line, index + 1, character, true) ?? line.length;
    if (character === "\\") return index + 2;
    if (rules.heredoc !== true || !line.startsWith("<<", index) || line.startsWith("<<<", index)) return index + 1;
    const heredoc = sticky(HEREDOC, line, index);
    if (heredoc === null) return index + "<<".length;
    this.pending.push({ kind: "heredoc", terminator: heredoc[2] ?? heredoc[3] ?? heredoc[4] ?? "", style: heredoc[1] ?? "" });

    return index + heredoc[0].length;
  }
}

/** The zero-based indexes of the verbatim lines; none for a language without rules. An unterminated construct protects every later line. */
export function verbatimLines(text: string, extension: string): ReadonlySet<number> {
  const lines = text.split("\n");
  if (extension === ".yaml" || extension === ".yml") return blockScalarLines(lines);
  const rules = RULES[extension];
  const verbatim = new Set<number>();
  if (rules === undefined) return verbatim;
  const lexer = new Lexer(rules);
  for (const [index, line] of lines.entries()) {
    const top = lexer.stack.at(-1);
    if (top?.kind === "string" || top?.kind === "template" || top?.kind === "heredoc") verbatim.add(index);
    if (top?.kind === "heredoc") {
      const candidate = top.style === "~" ? line.trim() : top.style === "" ? line : line.replace(/^\t+/u, "");
      if (candidate === top.terminator) lexer.stack.pop();
    } else {
      lexer.line(line);
    }
  }

  return verbatim;
}
