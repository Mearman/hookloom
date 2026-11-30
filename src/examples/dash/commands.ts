/**
 * The commit, tag and note messages, and the GitHub titles and bodies, that a shell command would publish.
 */
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { splitCommand } from "../../dispatch/shell.ts";

export interface PublishedText {
  /** Where the text came from, for messages. */
  readonly source: string;
  readonly text: string;
}

const MESSAGE_SUBCOMMANDS: ReadonlySet<string> = new Set(["commit", "merge", "tag", "notes"]);
const GIT_OPTIONS_WITH_VALUE: ReadonlySet<string> = new Set(["-C", "-c", "--git-dir", "--work-tree", "--namespace", "--exec-path", "--config-env"]);
const GH_TEXT_GROUPS: ReadonlySet<string> = new Set(["issue", "pr", "release", "discussion", "gist"]);
const GH_TEXT_OPTIONS: Readonly<Record<string, "text" | "file">> = { "-b": "text", "--body": "text", "-t": "text", "--title": "text", "-n": "text", "--notes": "text", "-d": "text", "--desc": "text", "-F": "file", "--body-file": "file", "--notes-file": "file" };
const GH_API_TEXT_FIELDS: ReadonlySet<string> = new Set(["body", "title", "message", "description", "notes", "name"]);
/* Programs that run their arguments, beyond those the splitter already removes. */
const PREFIXES: ReadonlySet<string> = new Set(["env", "exec", "sudo"]);
const HEREDOC = /(?<!<)<<(-?)\s*(["']?)([A-Za-z_][A-Za-z0-9_]*)\2/gu;
/* git or gh at the start of a command, or after a separator or the start of a substitution. */
const PUBLISHER_ON_LINE = /(?:^|[;&|(`]|\$\()\s*(?:(?:env|command|exec|time|nohup|sudo)\s+)*(?:git|gh)\b/u;
/* Where a heredoc's body is written: `> file`, `>> file` or `tee [-a] file`. */
const HEREDOC_TARGET = /(?:>>?|\btee(?:\s+-a)?)\s*(\S+)/gu;

interface Heredoc {
  readonly opener: string;
  readonly body: string;
}

function heredocs(command: string): readonly Heredoc[] {
  const lines = command.split("\n");
  const found: Heredoc[] = [];
  let index = 0;
  while (index < lines.length) {
    const opener = lines[index] ?? "";
    index += 1;
    for (const [, dash, , delimiter] of opener.matchAll(HEREDOC)) {
      const body: string[] = [];
      for (; index < lines.length; index += 1) {
        const raw = lines[index] ?? "";
        if ((dash === "-" ? raw.replace(/^\t+/u, "") : raw).trim() === delimiter) break;
        body.push(raw);
      }
      index += 1;
      found.push({ opener, body: body.join("\n") });
    }
  }

  return found;
}

function fileText(path: string, cwd: string): string | undefined {
  try {
    return readFileSync(resolve(cwd, path.replace(/^~(?=\/|$)/u, homedir())), "utf8");
  } catch {
    return undefined;
  }
}

interface Option {
  readonly name: string;
  readonly value: string;
  readonly next: number;
}

/* A long or short option with a value at `position`: `--name value`, `--name=value`, `-x value`, `-xvalue`, or a cluster of short flags ending in it. */
function option(words: readonly string[], position: number, wanted: (name: string) => boolean): Option | undefined {
  const word = words[position] ?? "";
  const separate = (name: string): Option | undefined => {
    const value = words[position + 1];

    return value === undefined ? undefined : { name, value, next: position + 2 };
  };
  if (word.startsWith("--")) {
    const [name = "", ...rest] = word.split("=");
    if (!wanted(name)) return undefined;

    return rest.length > 0 ? { name, value: rest.join("="), next: position + 1 } : separate(name);
  }
  if (!/^-[A-Za-z]/u.test(word)) return undefined;
  const flags = /^-([A-Za-z]+)/u.exec(word)?.[1] ?? "";
  const index = Array.from(flags).findIndex((letter) => wanted(`-${letter}`));
  if (index === -1) return undefined;
  const name = `-${flags[index] ?? ""}`;
  const attached = word.slice(index + name.length);

  return attached === "" ? separate(name) : { name, value: attached, next: position + 1 };
}

function options(words: readonly string[], start: number, wanted: (name: string) => boolean): readonly Option[] {
  const found: Option[] = [];
  for (let position = start; position < words.length && words[position] !== "--"; ) {
    const matched = option(words, position, wanted);
    if (matched === undefined) {
      position += 1;
    } else {
      found.push(matched);
      position = matched.next;
    }
  }

  return found;
}

function fromFile(source: string, path: string, cwd: string): readonly PublishedText[] {
  const text = path === "-" ? undefined : fileText(path, cwd);

  return text === undefined ? [] : [{ source, text }];
}

function gitTexts(words: readonly string[], cwd: string): readonly PublishedText[] | undefined {
  let index = 0;
  while (words[index]?.startsWith("-") === true) index += GIT_OPTIONS_WITH_VALUE.has(words[index] ?? "") ? 2 : 1;
  const subcommand = words[index];
  if (subcommand === undefined || !MESSAGE_SUBCOMMANDS.has(subcommand)) return undefined;

  return options(words, index + 1, (name) => ["-m", "--message", "-F", "--file"].includes(name)).flatMap(({ name, value }) =>
    name === "-F" || name === "--file" ? fromFile(`git ${subcommand} ${name} ${value}`, value, cwd) : [{ source: `git ${subcommand} message`, text: value }],
  );
}

function ghTexts(words: readonly string[], cwd: string): readonly PublishedText[] | undefined {
  const [group] = words;
  if (group === "api") {
    return options(words, 1, (name) => ["-f", "-F", "--field", "--raw-field"].includes(name)).flatMap(({ name, value }) => {
      const [key = "", ...rest] = value.split("=");
      if (rest.length === 0 || !GH_API_TEXT_FIELDS.has(key)) return [];
      const text = rest.join("=");
      if ((name === "-F" || name === "--field") && text.startsWith("@")) return fromFile(`gh api field ${key} from ${text.slice(1)}`, text === "@-" ? "-" : text.slice(1), cwd);

      return [{ source: `gh api field ${key}`, text }];
    });
  }
  if (group === undefined || !GH_TEXT_GROUPS.has(group)) return undefined;

  return options(words, 1, (name) => Object.hasOwn(GH_TEXT_OPTIONS, name)).flatMap(({ name, value }) =>
    GH_TEXT_OPTIONS[name] === "file" ? fromFile(`gh ${group} ${name} ${value}`, value, cwd) : [{ source: `gh ${group} ${name}`, text: value }],
  );
}

/* A heredoc's body reaches a publishing command when it opens on a line running git or gh, or is written to a file such a command names. One fed to anything else is a script or data. */
function publishedBy({ opener }: Heredoc, publisherWords: readonly string[]): boolean {
  if (PUBLISHER_ON_LINE.test(opener)) return true;

  return [...opener.matchAll(HEREDOC_TARGET)]
    .map(([, target = ""]) => target.replaceAll(/^["']+|["']+$/gu, ""))
    .some((target) => target !== "" && publisherWords.some((word) => word.includes(target)));
}

/** The texts a command line would publish, with the heredoc bodies that reach a publishing command; none when the line cannot be split. */
export function publishedTexts(command: string, cwd: string): readonly PublishedText[] {
  const split = splitCommand(command);
  if (split === undefined) return [];
  const publisherWords: string[] = [];
  const texts = split.words.flatMap((words) => {
    const start = words.findIndex((word) => !PREFIXES.has(word) && !/^[A-Za-z_][A-Za-z0-9_]*=/u.test(word));
    const [program = "", ...rest] = start === -1 ? [] : words.slice(start);
    const name = program.split("/").at(-1);
    const found = name === "git" ? gitTexts(rest, cwd) : name === "gh" ? ghTexts(rest, cwd) : undefined;
    if (found !== undefined) publisherWords.push(...rest);

    return found ?? [];
  });
  const bodies = publisherWords.length === 0 ? [] : heredocs(command).filter((heredoc) => publishedBy(heredoc, publisherWords));

  /* What is left of a `"$(cat <<'EOF' ...)"` message is shell syntax; its body is checked as a heredoc. */
  return [...texts, ...bodies.map(({ body }) => ({ source: "heredoc", text: body }))].filter(({ text }) => !text.trimStart().startsWith("$("));
}
