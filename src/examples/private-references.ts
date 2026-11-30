/**
 * Finds text going into a public GitHub repository that names a private one.
 *
 * A reference is a GitHub URL or SSH address, `owner/repo#N`, or a bare `owner/repo` whose owner is one of the signed-in user's own accounts (a bare pair with any other owner is too easily a path or a phrase). A repository is private only when the GitHub API says so; one it cannot see is unknown and never blocks, and text counts as going to a public repository only on the same evidence.
 */
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { isRecord } from "../dispatch/payload.ts";
import { splitCommand } from "../dispatch/shell.ts";
import { atomicWrite } from "../files.ts";

/** The variable that lets a deliberate reference through when written before the command. */
export const ESCAPE = "PRIVATE_REF_OK";
const LOOKUP_TIMEOUT_MILLISECONDS = 20_000;
/* A repository changes visibility rarely, and a wrong answer lasts only this long. */
export const CACHE_MILLISECONDS = 3_600_000;
const URL_REFERENCE = /github\.com[/:]([\w.-]+)\/([\w.-]+)/gu;
const NUMBERED_REFERENCE = /(?<![\w/.:@-])([\w.-]+)\/([\w.-]+)(?=#\d+)/gu;
/* The `gh` subcommands that write text to a repository. */
const WRITING: ReadonlySet<string> = new Set(["issue create", "issue edit", "issue comment", "issue close", "pr create", "pr edit", "pr comment", "pr review", "pr close", "pr merge", "release create", "release edit"]);
const API_VALUE_FLAGS: ReadonlySet<string> = new Set(["-X", "--method", "-H", "--header", "-f", "--raw-field", "-F", "--field", "--input", "-q", "--jq", "-t", "--template", "--hostname", "--cache", "-p", "--preview"]);
const API_BODY_FLAGS: ReadonlySet<string> = new Set(["-f", "--raw-field", "-F", "--field", "--input"]);
const BODY_FILE_FLAGS: ReadonlySet<string> = new Set(["-F", "--body-file", "--file"]);
/* A placeholder or a shell variable names no repository that can be looked up. */
const ENDPOINT = /^\/?repos\/([^/{}$]+)\/([^/{}$]+)(?:\/|$)/u;

/** Runs `gh` and returns its output, or `undefined` when it fails. */
export type Gh = (args: readonly string[]) => string | undefined;

export const gh: Gh = (args) => {
  try {
    return execFileSync("gh", [...args], { encoding: "utf8", timeout: LOOKUP_TIMEOUT_MILLISECONDS, stdio: ["ignore", "pipe", "ignore"] });
  } catch {
    return undefined;
  }
};

export type Visibility = "private" | "public" | "unknown";

/** The user's account names and each repository's visibility, read through `gh` and cached on disk. */
export class Lookups {
  private readonly run: Gh;

  private readonly file: string;

  private readonly now: () => number;

  constructor(run: Gh, file: string, now: () => number = Date.now) {
    this.run = run;
    this.file = file;
    this.now = now;
  }

  /** The signed-in user's login and organisations in lower case; none when `gh` cannot say. */
  owners(): readonly string[] {
    const known = this.recall("owners");
    if (Array.isArray(known)) return known.map(String);
    const login = this.run(["api", "user", "--jq", ".login"]);
    if (login === undefined) return [];
    const organisations = this.run(["api", "user/orgs", "--paginate", "--jq", ".[].login"]) ?? "";
    const owners = [...new Set([login, ...organisations.split("\n")].map((name) => name.trim().toLowerCase()).filter((name) => name !== ""))].toSorted();
    this.remember("owners", owners);

    return owners;
  }

  visibility(repository: string): Visibility {
    const key = `repository:${repository}`;
    const known = this.recall(key);
    if (known === "private" || known === "public") return known;
    const answer = this.run(["api", `repos/${repository}`, "--jq", ".private"])?.trim();
    if (answer !== "true" && answer !== "false") return "unknown";
    const visibility = answer === "true" ? "private" : "public";
    this.remember(key, visibility);

    return visibility;
  }

  private load(): Record<string, unknown> {
    try {
      const value: unknown = JSON.parse(readFileSync(this.file, "utf8"));

      return isRecord(value) ? value : {};
    } catch {
      return {};
    }
  }

  private recall(key: string): unknown {
    const entry = this.load()[key];

    return isRecord(entry) && typeof entry["at"] === "number" && this.now() - entry["at"] < CACHE_MILLISECONDS ? entry["value"] : undefined;
  }

  private remember(key: string, value: unknown): void {
    try {
      atomicWrite(this.file, JSON.stringify({ ...this.load(), [key]: { at: this.now(), value } }));
    } catch {
      /* A cache that cannot be written only costs the next lookup. */
    }
  }
}

function slug(owner: string, name: string): string {
  return `${owner}/${name.replace(/\.+$/u, "").replace(/\.git$/u, "").replace(/\.+$/u, "")}`.toLowerCase();
}

function escaped(text: string): string {
  return text.replaceAll(/[.*+?^${}()|[\]\\]/gu, "\\$&");
}

/** The repositories a text names, as lower-case `owner/name`, in order and once each. */
export function references(text: string, owners: readonly string[]): readonly string[] {
  const own = owners.length === 0 ? [] : [new RegExp(`(?<![\\w/.:@-])(${owners.map(escaped).join("|")})/([\\w.-]*\\w)`, "giu")];
  const found = [URL_REFERENCE, NUMBERED_REFERENCE, ...own].flatMap((pattern) => [...text.matchAll(pattern)].map((match) => slug(match[1] ?? "", match[2] ?? "")));

  return [...new Set(found.filter((repository) => !repository.endsWith("/")))];
}

/** The private repositories `added` names that `previous` did not, when `target` is public. */
export function addedPrivateReferences(change: { readonly added: string; readonly previous: string; readonly target: string }, lookups: Lookups): readonly string[] {
  const owners = lookups.owners();
  const already = new Set(references(change.previous, owners));
  const added = references(change.added, owners).filter((repository) => !already.has(repository));
  if (added.length === 0 || lookups.visibility(change.target.toLowerCase()) !== "public") return [];

  return added.filter((repository) => lookups.visibility(repository) === "private");
}

/* An SSH address in the short form, including a host alias for GitHub such as the one used to reach it over port 443. */
const SSH_ADDRESS = /^git@(?:ssh\.)?github\.com[\w.-]*:(.+)$/u;

/** `owner/name` from the address of a GitHub repository. */
export function repositoryOfAddress(address: string): string | undefined {
  const short = SSH_ADDRESS.exec(address)?.[1];
  const url = short === undefined && URL.canParse(address) ? new URL(address) : undefined;
  const path = short ?? (url?.hostname.endsWith("github.com") === true ? url.pathname : "");
  const [owner, name] = path.split("/").filter((part) => part !== "");

  return owner === undefined || name === undefined ? undefined : slug(owner, name);
}

/** `owner/name` of the GitHub repository whose working tree holds a directory, from its `origin` remote. */
export function originRepository(directory: string): string | undefined {
  try {
    return repositoryOfAddress(execFileSync("git", ["-C", directory, "remote", "get-url", "origin"], { encoding: "utf8", timeout: LOOKUP_TIMEOUT_MILLISECONDS, stdio: ["ignore", "pipe", "ignore"] }).trim());
  } catch {
    return undefined;
  }
}

function flagValue(words: readonly string[], flags: ReadonlySet<string>): string | undefined {
  const index = words.findIndex((word) => flags.has(word) || (word.startsWith("--") && flags.has(word.split("=", 1)[0] ?? "") && word.includes("=")));
  const word = words[index];
  if (word === undefined) return undefined;

  return word.includes("=") ? word.slice(word.indexOf("=") + 1) : words[index + 1];
}

/* The repository a mutating `gh api` call writes to; `undefined` for a read or an endpoint naming none. */
function apiTarget(words: readonly string[]): string | undefined {
  let endpoint: string | undefined;
  for (let index = 0; index < words.length; index += 1) {
    const word = words[index] ?? "";
    if (API_VALUE_FLAGS.has(word)) index += 1;
    else if (!word.startsWith("-")) endpoint ??= word;
  }
  const method = flagValue(words, new Set(["-X", "--method"]))?.toUpperCase() ?? (words.some((word) => API_BODY_FLAGS.has(word)) ? "POST" : "GET");
  const match = method === "GET" ? null : ENDPOINT.exec(endpoint ?? "");

  return match === null ? undefined : slug(match[1] ?? "", match[2] ?? "");
}

function fileText(path: string): string {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return "";
  }
}

export interface Write {
  readonly target: string;
  /** The text of the files the command reads its body from. */
  readonly files: string;
}

function writeOf(words: readonly string[], cwd: string): string | undefined {
  const [program, ...rest] = words;
  const here = (directory: string): string | undefined => originRepository(resolve(cwd, directory));
  if (program === "git") return rest.slice(0, rest.indexOf("commit") + 1).includes("commit") ? here(flagValue(rest.slice(0, rest.indexOf("commit")), new Set(["-C"])) ?? ".") : undefined;
  if (program !== "gh") return undefined;
  if (rest[0] === "api") return apiTarget(rest.slice(1));
  if (!WRITING.has(rest.slice(0, 2).join(" "))) return undefined;
  const named = flagValue(rest, new Set(["-R", "--repo"]));

  return named?.includes("/") === true ? named.toLowerCase() : here(".");
}

/** The commands of a command line that write text to GitHub or a commit, leaving out any that opt out. */
export function repositoryWrites(command: string, cwd: string): readonly Write[] {
  const split = splitCommand(command);
  if (split === undefined) return [];

  return split.words.flatMap((words, position) => {
    const optedOut = (split.prefixes[position] ?? []).some((word) => word.startsWith(`${ESCAPE}=`) && !["", "0"].includes(word.slice(ESCAPE.length + 1)));
    const target = optedOut ? undefined : writeOf(words, cwd);
    if (target === undefined) return [];
    const files = words.flatMap((word, index) => (BODY_FILE_FLAGS.has(word) ? [fileText(resolve(cwd, words[index + 1] ?? ""))] : []));

    return [{ target, files: files.join("\n") }];
  });
}

/** The nearest directory of a path that exists, which decides the repository of a file not yet written. */
export function existingDirectory(path: string, exists: (directory: string) => boolean): string {
  const parent = dirname(path);

  return exists(parent) || parent === dirname(parent) ? parent : existingDirectory(parent, exists);
}
