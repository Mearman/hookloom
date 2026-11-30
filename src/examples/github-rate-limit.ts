/**
 * After a `gh` command is refused for a rate limit, points the agent at the REST route. `gh`'s own subcommands spend the GraphQL budget, which can be empty while the REST budget still has room.
 */
import { type Hook, commandWords, context, shellCommand, toolOutput } from "./hook.ts";

const RATE_LIMIT = /API rate limit (?:already )?exceeded|secondary rate limit|rate limit exceeded/iu;
/* gh prints "GraphQL:" before a GraphQL refusal, so the budget spent is read from the error rather than guessed from the first command of a chain. */
const GRAPHQL_REFUSAL = /GraphQL:[^\n]*?rate limit/iu;
const CHECK = "`gh api rate_limit -q '.resources|{core,graphql,search}'`";

/** The first `gh` subcommand of a command line and whether it called the REST API, or `undefined` when this is not a `gh` rate-limit failure. */
export function rateLimited(command: string, output: string): { readonly subcommand: string; readonly rest: boolean } | undefined {
  if (!RATE_LIMIT.test(output)) return undefined;
  const calls = commandWords(command).filter((words) => words[0]?.split("/").at(-1) === "gh");
  const [call] = calls;
  const graphql = calls.some((words) => words[1] === "api" && words[2] === "graphql");
  const subcommand = call?.[1];
  if (subcommand === undefined) return undefined;

  return { subcommand, rest: !GRAPHQL_REFUSAL.test(output) && subcommand === "api" && !graphql };
}

export function advice(subcommand: string, rest: boolean): string {
  if (rest) return `\`gh api\` hit a rate limit on a REST route. Read the budgets and reset times with ${CHECK}; when \`core\` is spent, wait for its \`reset\` rather than retrying in a loop, and do independent work meanwhile.`;
  const which = subcommand === "api" ? "the GraphQL query that `gh api graphql` sends" : `\`gh ${subcommand}\``;

  return `${which} was refused for a rate limit. The REST core budget is separate from GraphQL, so retry the same operation through a REST endpoint with \`gh api\` now instead of waiting or repeating the failing command: first read the budgets with ${CHECK}. Typical routes: issue or pull request read \`gh api repos/OWNER/REPO/issues/N\` or \`.../pulls/N\`; create \`gh api repos/OWNER/REPO/issues -f title=... -F body=@file\`; comments \`gh api repos/OWNER/REPO/issues/N/comments\`; checks \`gh api repos/OWNER/REPO/commits/SHA/check-runs\`; list \`gh api 'repos/OWNER/REPO/pulls?state=open' -q '.[].number'\`. Operations only GraphQL offers (sub-issues, issue fields, review-thread resolution, Projects) have no REST route: for those wait for the GraphQL \`reset\` and do other work meanwhile.`;
}

export const hook: Hook = (input) => {
  const command = shellCommand(input);
  const found = command === undefined ? undefined : rateLimited(command, toolOutput(input).replaceAll("\\n", "\n"));

  return found === undefined ? undefined : context("PostToolUse", advice(found.subcommand, found.rest));
};
