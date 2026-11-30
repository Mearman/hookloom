/**
 * Splits a shell command line into the simple commands a permission rule is compared with, as Claude Code describes at https://code.claude.com/docs/en/permissions#compound-commands.
 */
import { z } from "zod";

export interface SplitCommand {
  /** The text of every simple command, including those nested in subshells and substitutions, without leading assignments, control keywords or wrapper programs. */
  readonly commands: readonly string[];
  /** The same commands as the words a program receives, with quotes and escapes removed. */
  readonly words: readonly (readonly string[])[];
  /** For each command, the assignments, keywords and wrapper programs written before it. */
  readonly prefixes: readonly (readonly string[])[];
  /** Whether the line expands a variable or substitutes a command's output, so its text does not show everything that runs. */
  readonly expands: boolean;
}

const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*\+?=/u;
const KEYWORDS: ReadonlySet<string> = new Set(["!", "{", "}", "if", "then", "elif", "else", "fi", "while", "until", "do", "done"]);
/* Programs that run their arguments as the command, each with the options and operands that precede it. */
const WRAPPERS: ReadonlyMap<string, (rest: readonly string[]) => number | undefined> = new Map([
  ["time", skipOptions],
  ["nohup", skipOptions],
  ["noglob", skipOptions],
  ["builtin", skipOptions],
  ["stdbuf", skipOptions],
  ["command", (rest) => (rest[0] === "-v" || rest[0] === "-V" ? undefined : skipOptions(rest))],
  ["nice", (rest) => (rest[0] === "-n" ? 2 : skipOptions(rest))],
  ["timeout", skipTimeout],
  ["xargs", (rest) => (rest[0]?.startsWith("-") === true ? undefined : 0)],
]);

function skipOptions(rest: readonly string[]): number {
  const index = rest.findIndex((word) => !word.startsWith("-"));

  return index === -1 ? rest.length : index;
}

function skipTimeout(rest: readonly string[]): number {
  let index = 0;
  while (rest[index]?.startsWith("-") === true) index += rest[index] === "-s" || rest[index] === "-k" ? 2 : 1;

  /* The operand after the options is the duration. */
  return index + 1;
}

class Unsplittable extends Error {}

interface Word {
  readonly start: number;
  readonly end: number;
}

class Scanner {
  readonly commands: string[] = [];

  readonly words: string[][] = [];

  readonly prefixes: string[][] = [];

  expands = false;

  private position = 0;

  private readonly source: string;

  constructor(source: string) {
    this.source = source;
  }

  /** Reads commands until the end of the source, or until the closing character of a substitution or subshell. */
  scan(closing?: ")" | "`"): void {
    let words: Word[] = [];
    let wordStart: number | undefined;
    let pendingOperator = false;
    const heredocs: string[] = [];
    const endWord = (): void => {
      if (wordStart !== undefined) words.push({ start: wordStart, end: this.position });
      wordStart = undefined;
    };
    const endCommand = (): void => {
      endWord();
      this.emit(words);
      if (words.length > 0) pendingOperator = false;
      words = [];
    };

    while (this.position < this.source.length) {
      const character = this.source[this.position];
      const next = this.source[this.position + 1];
      if (character === closing) {
        endCommand();
        if (pendingOperator) throw new Unsplittable();
        this.position += 1;

        return;
      }
      if (character === " " || character === "\t" || character === "\r") {
        endWord();
        this.position += 1;
      } else if (character === "#" && wordStart === undefined) {
        const newline = this.source.indexOf("\n", this.position);
        this.position = newline === -1 ? this.source.length : newline;
      } else if (character === "\n") {
        endCommand();
        this.position += 1;
        for (const delimiter of heredocs.splice(0)) this.skipHeredoc(delimiter);
      } else if (this.source.startsWith("<<<", this.position)) {
        /* A here-string: the word after it is ordinary, and no body follows. */
        wordStart ??= this.position;
        this.position += "<<<".length;
      } else if (character === "<" && next === "<") {
        endWord();
        heredocs.push(this.heredocDelimiter());
      } else if ((character === "&" && next === ">") || ((character === ">" || character === "<") && next === "&")) {
        wordStart ??= this.position;
        this.position += 2;
      } else if (character === ";" || character === "&" || character === "|") {
        endCommand();
        const double = (character === "&" && next === "&") || (character === "|" && next === "|");
        pendingOperator = double;
        this.position += double || (character === "|" && next === "&") ? 2 : 1;
      } else if (character === "(") {
        endCommand();
        this.position += 1;
        this.scan(")");
        /* The subshell is the command an `&&` or `||` before it was waiting for. */
        pendingOperator = false;
      } else if (character === ")") {
        /* A case pattern closes with a parenthesis that opened nothing. */
        endCommand();
        this.position += 1;
      } else {
        wordStart ??= this.position;
        this.word(character ?? "");
      }
    }
    if (closing !== undefined) throw new Unsplittable();
    endCommand();
    if (pendingOperator) throw new Unsplittable();
  }

  private word(character: string): void {
    if (character === "\\") this.position += 2;
    else if (character === "'") this.skipTo("'");
    else if (character === '"') this.doubleQuoted();
    else if (character === "$" && this.source[this.position + 1] === "'") this.ansiQuoted();
    else if (!this.expansion()) this.position += 1;
  }

  /** Consumes a substitution or variable at the current position, reporting whether there was one. */
  private expansion(): boolean {
    const character = this.source[this.position];
    const next = this.source[this.position + 1];
    if (character === "`") {
      this.expands = true;
      this.position += 1;
      this.scan("`");

      return true;
    }
    if (character !== "$" || next === undefined) return false;
    if (next === "(") {
      if (this.arithmetic()) return true;
      this.expands = true;
      this.position += 2;
      this.scan(")");

      return true;
    }
    if (/[A-Za-z_{0-9@*?#!]/u.test(next)) this.expands = true;

    return false;
  }

  /* Consumes `$(( ... ))`, where `<<` shifts bits and opens no here-document. Anything not closing with `))` is a substitution holding a subshell and is left to be read as one. */
  private arithmetic(): boolean {
    if (!this.source.startsWith("$((", this.position)) return false;
    const start = this.position;
    const found = this.commands.length;
    this.position += "$((".length;
    let depth = 0;
    while (this.position < this.source.length) {
      const character = this.source[this.position];
      if (character === "(") depth += 1;
      else if (character === ")" && depth > 0) depth -= 1;
      else if (character === ")") break;
      if (!this.expansion()) this.position += 1;
    }
    if (this.source.startsWith("))", this.position)) {
      this.position += "))".length;
      this.expands = true;

      return true;
    }
    this.position = start;
    for (const list of [this.commands, this.words, this.prefixes]) list.length = found;

    return false;
  }

  private skipTo(quote: string): void {
    const end = this.source.indexOf(quote, this.position + 1);
    if (end === -1) throw new Unsplittable();
    this.position = end + 1;
  }

  /* Inside `$'...'` a backslash escapes the next character, so an escaped quote does not close the word. */
  private ansiQuoted(): void {
    this.position += "$'".length;
    while (this.position < this.source.length) {
      const character = this.source[this.position];
      this.position += character === "\\" ? 2 : 1;
      if (character === "'") return;
    }
    throw new Unsplittable();
  }

  private doubleQuoted(): void {
    this.position += 1;
    while (this.position < this.source.length) {
      const character = this.source[this.position];
      if (character === '"') {
        this.position += 1;

        return;
      }
      if (character === "\\") this.position += 2;
      else if (!this.expansion()) this.position += 1;
    }
    throw new Unsplittable();
  }

  private heredocDelimiter(): string {
    const match = /^<<-?[ \t]*(["']?)([^\s"';&|<>()]+)\1/u.exec(this.source.slice(this.position));
    const delimiter = match?.[2];
    if (match === null || delimiter === undefined) throw new Unsplittable();
    this.position += match[0].length;

    return delimiter.replace(/^\\/u, "");
  }

  private skipHeredoc(delimiter: string): void {
    while (this.position < this.source.length) {
      const newline = this.source.indexOf("\n", this.position);
      const end = newline === -1 ? this.source.length : newline;
      const line = this.source.slice(this.position, end).replace(/^\t+/u, "");
      this.position = end + 1;
      if (line === delimiter) return;
    }
  }

  private emit(words: readonly Word[]): void {
    const texts = words.map((word) => this.source.slice(word.start, word.end));
    let index = 0;
    for (;;) {
      const text = texts[index];
      if (text === undefined) return;
      if (KEYWORDS.has(text) || ASSIGNMENT.test(text)) {
        index += 1;
        continue;
      }
      const skip = WRAPPERS.get(text)?.(texts.slice(index + 1));
      if (skip === undefined || index + 1 + skip >= texts.length) break;
      index += 1 + skip;
    }
    const first = words[index];
    const last = words.at(-1);
    if (first === undefined || last === undefined) return;
    this.commands.push(this.source.slice(first.start, last.end));
    this.words.push(texts.slice(index).map(unquoted));
    this.prefixes.push(texts.slice(0, index).map(unquoted));
  }
}

/* The escapes of `$'...'` that name another character; any other escaped character that needs escaping stands for itself. */
const ANSI_ESCAPES: ReadonlyMap<string, string> = new Map([
  ["n", "\n"],
  ["t", "\t"],
  ["r", "\r"],
  ["'", "'"],
  ['"', '"'],
  ["\\", "\\"],
]);

function ansiText(body: string): string {
  return body.replaceAll(/\\(.)/gsu, (sequence, character: string) => ANSI_ESCAPES.get(character) ?? sequence);
}

/* A word as the program receives it: quotes removed and escapes applied. Expansions are left as written. */
function unquoted(word: string): string {
  return word.replaceAll(/\$'(?<ansi>(?:\\.|[^'\\])*)'|'(?<single>[^']*)'|"(?<double>(?:\\.|[^"\\])*)"|\\(?<escaped>.)/gsu, (...found) => {
    const { ansi, single, double, escaped } = z.object({ ansi: z.string().optional(), single: z.string().optional(), double: z.string().optional(), escaped: z.string().optional() }).parse(found.at(-1));
    if (ansi !== undefined) return ansiText(ansi);

    return single ?? double?.replaceAll(/\\([$`"\\\n])/gu, "$1") ?? escaped ?? "";
  });
}

/** The simple commands of a command line, or `undefined` when it cannot be split. */
export function splitCommand(command: string): SplitCommand | undefined {
  const scanner = new Scanner(command);
  try {
    scanner.scan();
  } catch (error) {
    if (error instanceof Unsplittable) return undefined;
    throw error;
  }

  return { commands: scanner.commands, words: scanner.words, prefixes: scanner.prefixes, expands: scanner.expands };
}
