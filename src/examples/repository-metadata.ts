/**
 * After a repository is created, forked, renamed or transferred, reminds the agent to set its description and topics, with the exact commands.
 */
import { type Hook, commandWords, context, main, shellCommand, toolOutput } from "./hook.ts";

const TRANSFER_ROUTE = /^\/?repos\/([\w.-]+\/[\w.-]+)\/transfer$/u;
const REPOSITORY_URL = /https:\/\/github\.com\/([\w.-]+\/[\w.-]+)/u;
const FAILURE = /\b(?:HTTP [45]\d\d|GraphQL: [^\n]*?(?:Could not|Name already exists)|failed to |error:)/iu;
const CHANGES: ReadonlyMap<string, string> = new Map([
  ["create", "created"],
  ["fork", "forked"],
  ["rename", "renamed"],
]);

export interface Change {
  readonly what: string;
  /** `owner/name`, or a placeholder when the output does not show it. */
  readonly repository: string;
}

function changeOf(words: readonly string[], output: string): Change | undefined {
  if (words[0]?.split("/").at(-1) !== "gh") return undefined;
  const [group, action, ...rest] = words.slice(1).filter((word) => !word.startsWith("-"));
  const what = group === "repo" ? CHANGES.get(action ?? "") : undefined;
  if (what !== undefined) return { what, repository: REPOSITORY_URL.exec(output)?.[1] ?? "OWNER/REPO" };
  if (group !== "api") return undefined;
  const moved = [action ?? "", ...rest].map((word) => TRANSFER_ROUTE.exec(word)?.[1]).find((slug) => slug !== undefined);

  return moved === undefined ? undefined : { what: "transferred", repository: moved };
}

/** What a successful command did to a repository. Commands are read as parsed words, so text that only mentions one does not count. */
export function repositoryChange(command: string, output: string): Change | undefined {
  if (FAILURE.test(output)) return undefined;

  return commandWords(command)
    .map((words) => changeOf(words, output))
    .find((change) => change !== undefined);
}

export function advice({ what, repository }: Change): string {
  return `The repository ${repository} was ${what}. Set its description and topics now, and again whenever its purpose or name changes: \`gh repo edit ${repository} --description '<what it is and who it is for, in one sentence>' --add-topic <topic> --add-topic <topic>\`, then read them back with \`gh repo view ${repository} --json description,repositoryTopics\`. A repository without both is unfinished.`;
}

export const hook: Hook = (input) => {
  const command = shellCommand(input);
  const change = command === undefined ? undefined : repositoryChange(command, toolOutput(input));

  return change === undefined ? undefined : context("PostToolUse", advice(change));
};

if (import.meta.main) await main(hook);
