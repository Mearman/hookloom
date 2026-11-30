/**
 * Before a shell command, refuses a new comment on a GitHub issue the signed-in user wrote when no other person has commented: a decision or requirement for such an issue belongs in its body, which stays the one statement of what is asked for. Prefixing the command with `ISSUE_COMMENT_OK=1` lets a real reply or status note through. A lookup that fails allows the command, since the comment needs the same access.
 */
import { execFileSync } from "node:child_process";
import { z } from "zod";
import { type Payload, stringField } from "../dispatch/payload.ts";
import { splitCommand } from "../dispatch/shell.ts";
import { type Answer, type Hook, deny, main, shellCommand } from "./hook.ts";

const ESCAPE = "ISSUE_COMMENT_OK";
const LOOKUP_TIMEOUT_MILLISECONDS = 20_000;
const COMMENT_VALUE_FLAGS: ReadonlySet<string> = new Set(["-R", "--repo", "-b", "--body", "-F", "--body-file"]);
const API_VALUE_FLAGS: ReadonlySet<string> = new Set(["-X", "--method", "-H", "--header", "-f", "--raw-field", "-F", "--field", "--input", "-q", "--jq", "-t", "--template", "--hostname", "--cache", "-p", "--preview"]);
const API_BODY_FLAGS: ReadonlySet<string> = new Set(["-f", "--raw-field", "-F", "--field", "--input"]);
const ISSUE_URL = /github\.com\/([^/\s]+\/[^/\s]+)\/(?:issues|pull)\/(\d+)/u;
const COMMENTS_ENDPOINT = /^\/?repos\/([^/]+)\/([^/]+)\/issues\/(\d+)\/comments\/?$/u;

export interface Target {
  /** `owner/name`, absent to mean the current directory's repository. */
  readonly repository?: string;
  readonly number: number;
}

function targetOf(number: number, repository: string | undefined): Target {
  return repository === undefined ? { number } : { repository, number };
}

/* The issue named by the words after `gh issue comment`; none when the command only edits an earlier comment. */
function commentTarget(words: readonly string[]): Target | undefined {
  if (words.includes("--edit-last")) return undefined;
  let repository: string | undefined;
  let named: string | undefined;
  for (let index = 0; index < words.length; index += 1) {
    const word = words[index] ?? "";
    if (COMMENT_VALUE_FLAGS.has(word)) {
      if (word === "-R" || word === "--repo") repository = words[index + 1];
      index += 1;
    } else if (word.startsWith("--repo=")) {
      repository = word.slice("--repo=".length);
    } else if (!word.startsWith("-")) {
      named ??= word;
    }
  }
  if (named === undefined) return undefined;
  if (/^\d+$/u.test(named)) return targetOf(Number(named), repository);
  const url = ISSUE_URL.exec(named);

  return url === null ? undefined : targetOf(Number(url[2]), url[1]);
}

/* The issue a `gh api` call posts a comment to. */
function apiTarget(words: readonly string[]): Target | undefined {
  let endpoint: string | undefined;
  let method: string | undefined;
  for (let index = 0; index < words.length; index += 1) {
    const word = words[index] ?? "";
    if (word === "-X" || word === "--method") method = words[index + 1];
    else if (word.startsWith("--method=")) method = word.slice("--method=".length);
    if (API_VALUE_FLAGS.has(word)) index += 1;
    else if (!word.startsWith("-")) endpoint ??= word;
  }
  const posts = (method?.toUpperCase() ?? (words.some((word) => API_BODY_FLAGS.has(word)) ? "POST" : "GET")) === "POST";
  const match = posts ? COMMENTS_ENDPOINT.exec(endpoint ?? "") : null;
  if (match === null) return undefined;
  const [, owner = "", name = "", number = ""] = match;

  return targetOf(Number(number), owner.includes("{") || name.includes("{") ? undefined : `${owner}/${name}`);
}

/** The issues a command line comments on, leaving out any command that opts out. */
export function commentTargets(command: string): readonly Target[] {
  const split = splitCommand(command);
  if (split === undefined) return [];

  return split.words.flatMap((words, position) => {
    const optedOut = (split.prefixes[position] ?? []).some((word) => word.startsWith(`${ESCAPE}=`) && !["", "0"].includes(word.slice(ESCAPE.length + 1)));
    const [program, group, action] = words;
    if (optedOut || program !== "gh") return [];
    if (group === "issue" && action === "comment") return commentTarget(words.slice("gh issue comment".split(" ").length)) ?? [];

    return group === "api" ? (apiTarget(words.slice("gh api".split(" ").length)) ?? []) : [];
  });
}

export interface Facts {
  readonly repository: string;
  readonly number: number;
  readonly currentUser: string;
  readonly author: string;
  readonly pullRequest: boolean;
  readonly commenters: readonly { readonly login: string; readonly type: string }[];
}

/** Whether the comment would be a requirement posted to the user's own issue with no discussion yet. Automated comments are not discussion. */
export function unanswered({ pullRequest, author, currentUser, commenters }: Facts): boolean {
  return !pullRequest && author === currentUser && !commenters.some(({ login, type }) => login !== currentUser && type !== "Bot");
}

export type Lookup = (target: Target, cwd: string) => Facts | undefined;

const issue = z.object({ login: z.string(), pr: z.boolean() });
const commenter = z.object({ login: z.string(), type: z.string() });

export const lookUp: Lookup = (target, cwd) => {
  const gh = (...args: readonly string[]): string => execFileSync("gh", args, { cwd, encoding: "utf8", timeout: LOOKUP_TIMEOUT_MILLISECONDS, stdio: ["ignore", "pipe", "ignore"] }).trim();
  try {
    const repository = target.repository ?? gh("repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner");
    const route = `repos/${repository}/issues/${String(target.number)}`;
    const found = issue.parse(JSON.parse(gh("api", route, "--jq", "{login: .user.login, pr: (.pull_request != null)}")));
    const comments = gh("api", "--paginate", `${route}/comments`, "--jq", ".[] | {login: .user.login, type: .user.type}");

    return {
      repository,
      number: target.number,
      currentUser: gh("api", "user", "--jq", ".login"),
      author: found.login,
      pullRequest: found.pr,
      commenters: comments
        .split("\n")
        .filter((line) => line !== "")
        .map((line) => commenter.parse(JSON.parse(line))),
    };
  } catch {
    return undefined;
  }
};

function refusal(denied: readonly Facts[]): string {
  const named = denied.map(({ repository, number }) => `${repository}#${String(number)}`).join(", ");
  const [first] = denied;
  const where = first === undefined ? "" : `${String(first.number)} -R ${first.repository}`;

  return `It comments on ${named}, an issue you wrote that nobody else has commented on, so there is no discussion thread yet. A decision or requirement for such an issue belongs in its body, not in a comment. Fetch the body (\`gh issue view ${where} --json body -q .body\`), add the content as a section, and save it with \`gh issue edit ${where} --body-file <file>\`. If this is a reply, a status note or a closing note the body cannot carry, run it again with \`${ESCAPE}=1\` in front.`;
}

/** The refusal for a tool call that would comment on an undiscussed issue of the user's own. */
export function guard(input: Payload, look: Lookup): Answer {
  const command = shellCommand(input);
  if (command === undefined) return undefined;
  const cwd = stringField(input, "cwd") ?? process.cwd();
  const denied = commentTargets(command).flatMap((target) => {
    const facts = look(target, cwd);

    return facts !== undefined && unanswered(facts) ? [facts] : [];
  });

  return denied.length === 0 ? undefined : deny(refusal(denied));
}

export const hook: Hook = (input) => guard(input, lookUp);

if (import.meta.main) await main(hook);
