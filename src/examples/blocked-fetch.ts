/**
 * After a page fetch is refused or blocked, reminds the agent to try a browser before reporting the page unreadable. Never blocks.
 */
import { stringField } from "../dispatch/payload.ts";
import { type Hook, context, main, shellCommand, toolOutput } from "./hook.ts";

/* Unambiguous refusals, trusted from any tool's output. */
const STRONG = /Unable to verify if domain .{0,200}? is safe to fetch|is not safe to fetch|Just a moment\.\.\.|Attention Required! \| Cloudflare|Enable JavaScript and cookies to continue|Checking your browser before accessing|cf-chl-bypass/isu;
/* A block-shaped status or wall, trusted only where the tool really fetched a page, since prose mentions these words for other reasons. */
const WEAK = /HTTP\/[\d.]+ (?:401|403|429)\b|\bstatus(?: code)?[: ]+(?:401|403|429)\b|Request failed with status code (?:401|403|429)|\b(?:403|401|429)\b[ :]+(?:Forbidden|Unauthori[sz]ed|Too Many Requests)|Access Denied|Request blocked|captcha|robot or human/iu;
const FETCHING_COMMAND = /(?:^|[\s;&|(])(?:curl|wget|http|https)\s/u;
/* A browser tool showing a wall is the browser route already taken. */
const BROWSER_TOOL = /playwright|browser|chrome/iu;

export const ADVICE = "A page fetch was refused or blocked. Try an available browser tool before reporting the page unreadable. If the browser also meets a login, paywall or bot wall, name the block and ask the user for a way in. Never put a credential in a URL or in code passed to the browser.";

export function blocked(tool: string, command: string | undefined, output: string): boolean {
  if (BROWSER_TOOL.test(tool)) return false;
  if (STRONG.test(output)) return true;
  if (tool === "WebFetch") return WEAK.test(output);

  return tool === "Bash" && command !== undefined && FETCHING_COMMAND.test(command) && WEAK.test(output);
}

export const hook: Hook = (input) => {
  const tool = stringField(input, "tool_name");

  return tool !== undefined && blocked(tool, shellCommand(input), toolOutput(input)) ? context("PostToolUse", ADVICE) : undefined;
};

if (import.meta.main) await main(hook);
