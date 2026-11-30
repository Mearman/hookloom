/**
 * The comment and string delimiters of each language, enough to tell comments apart from code and string literals.
 */

export interface Syntax {
  readonly lineComments: readonly string[];
  readonly blockComments: readonly (readonly [string, string])[];
  /** Each opening quote, with whether a backslash escapes inside it. */
  readonly strings: Readonly<Record<string, boolean>>;
  /** Quotes whose strings may span lines; any other ends with its line even when unterminated, so one stray quote cannot hide the rest of a file. */
  readonly multiline: readonly string[];
  /** A single quote opens a string only when it closes within a few characters, so a Rust lifetime is left alone. */
  readonly characterLiterals?: boolean;
  /** A line comment marker counts only at the start of a line or after a space, as `#` does in shell. */
  readonly commentNeedsSpace?: boolean;
}

const QUOTES = { '"': true, "'": true };
const SLASHES = { lineComments: ["//"], blockComments: [["/*", "*/"]] } as const;
const none = { lineComments: [], blockComments: [], strings: {}, multiline: [] };

const cLike: Syntax = { ...SLASHES, strings: QUOTES, multiline: [], characterLiterals: true };
const go: Syntax = { ...SLASHES, strings: { "`": false, ...QUOTES }, multiline: ["`"], characterLiterals: true };
const tripleQuoted: Syntax = { ...SLASHES, strings: { '"""': true, ...QUOTES }, multiline: ['"""'], characterLiterals: true };
const dart: Syntax = { ...SLASHES, strings: { '"""': true, "'''": true, ...QUOTES }, multiline: ['"""', "'''"] };
const javascript: Syntax = { ...SLASHES, strings: { "`": true, ...QUOTES }, multiline: ["`"] };
const css: Syntax = { ...none, blockComments: [["/*", "*/"]], strings: QUOTES };
const scss: Syntax = { ...SLASHES, strings: QUOTES, multiline: [] };
const php: Syntax = { lineComments: ["//", "#"], blockComments: [["/*", "*/"]], strings: QUOTES, multiline: ['"', "'"] };
const shell: Syntax = { ...none, lineComments: ["#"], strings: { '"': true, "'": false }, multiline: ['"', "'"], commentNeedsSpace: true };
const hash: Syntax = { ...none, lineComments: ["#"], strings: QUOTES, commentNeedsSpace: true };
export const python: Syntax = { ...none, lineComments: ["#"], strings: { '"""': true, "'''": true, ...QUOTES }, multiline: ['"""', "'''"] };
const nix: Syntax = { lineComments: ["#"], blockComments: [["/*", "*/"]], strings: { "''": false, '"': true }, multiline: ["''", '"'], commentNeedsSpace: true };
const ini: Syntax = { ...none, lineComments: ["#", ";"], commentNeedsSpace: true };
const sql: Syntax = { lineComments: ["--"], blockComments: [["/*", "*/"]], strings: { "'": false, '"': false }, multiline: ["'", '"'] };
const lua: Syntax = { lineComments: ["--"], blockComments: [["--[[", "]]"]], strings: { "[[": false, ...QUOTES }, multiline: ["[["] };
const haskell: Syntax = { lineComments: ["--"], blockComments: [["{-", "-}"]], strings: { '"': true }, multiline: [], characterLiterals: true };
const lisp: Syntax = { lineComments: [";"], blockComments: [["#|", "|#"]], strings: { '"': true }, multiline: ['"'] };
const erlang: Syntax = { ...none, lineComments: ["%"], strings: { '"': true }, characterLiterals: true };
const vim: Syntax = { ...none, lineComments: ['"'], commentNeedsSpace: true };

function group(syntax: Syntax, extensions: string): Record<string, Syntax> {
  return Object.fromEntries(extensions.split(" ").map((extension) => [extension, syntax]));
}

export const byExtension: Readonly<Record<string, Syntax>> = {
  ...group(cLike, ".c .h .cpp .hpp .cc .cxx .hh .m .mm .java .cs .rs .zig .proto .glsl .hlsl .wgsl"),
  ...group(go, ".go"),
  ...group(tripleQuoted, ".kt .kts .swift .scala .sc .groovy .gradle"),
  ...group(dart, ".dart"),
  ...group(javascript, ".ts .tsx .js .jsx .mjs .cjs .mts .cts .jsonc .json5"),
  ...group(css, ".css"),
  ...group(scss, ".scss .less .sass"),
  ...group(php, ".php"),
  ...group(shell, ".sh .bash .zsh .fish .ksh .bats .envrc"),
  ...group(hash, ".rb .yaml .yml .toml .r .pl .pm .tf .tfvars .hcl .cmake .mk .mak .dockerfile .containerfile .nu .jl .ex .exs .cr .awk .sed .ps1 .psm1 .gitignore .gitattributes .editorconfig .properties .cfg .conf .coffee .tcl"),
  ...group(nix, ".nix"),
  ...group(ini, ".ini .desktop .service"),
  ...group(sql, ".sql"),
  ...group(lua, ".lua"),
  ...group(haskell, ".hs .lhs .elm .purs"),
  ...group(lisp, ".lisp .lsp .cl .el .scm .ss .rkt .clj .cljs .cljc .edn .fnl .asm .s"),
  ...group(erlang, ".erl .hrl"),
  ...group(vim, ".vim"),
};

/** Files known by their whole name. */
export const byName: Readonly<Record<string, Syntax>> = group(hash, "Makefile makefile GNUmakefile Dockerfile Containerfile Gemfile Rakefile Brewfile Vagrantfile Procfile CODEOWNERS .gitignore .gitattributes .dockerignore .npmrc .editorconfig .bashrc .zshrc .profile .bash_profile .zprofile .zshenv");

/** Interpreters named on a first line, matched by prefix. */
export const byInterpreter: readonly (readonly [string, Syntax])[] = [
  ...["sh", "bash", "zsh", "dash", "ksh", "fish"].map((name) => [name, shell] as const),
  ...["node", "deno", "bun", "tsx"].map((name) => [name, javascript] as const),
  ...["ruby", "perl", "Rscript"].map((name) => [name, hash] as const),
];
