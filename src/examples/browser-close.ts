/**
 * A Claude Code Stop hook: when a turn used the Playwright browser and left it open, asks once for it to be closed. An open browser holds the shared browser profile, which blocks other sessions.
 */
import { existsSync } from "node:fs";
import { isRecord, stringField } from "../dispatch/payload.ts";
import { type Hook, main } from "./hook.ts";
import { blocks, linesFromEnd, stopHookFeedback, userRequest } from "./transcript.ts";

/* A Playwright MCP tool, however the server was added. */
const BROWSER_TOOL = /^mcp__.*playwright.*__browser_/u;
const CLOSE_SUFFIX = "__browser_close";

export const REASON = "This turn used the Playwright browser and left it open. An open browser holds the shared browser profile and blocks other sessions' browsers. If you are done with it, close it with the browser_close tool and end the turn. If the next step of this task needs the same page, say so in one line and end the turn; this reminder is not repeated.";

function parsed(line: string): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(line);

    return isRecord(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

/** The tools called since the user's last request or this hook's last reminder, whichever is later, oldest first. */
export function toolsThisTurn(transcript: string): readonly string[] {
  const newestFirst: string[][] = [];
  for (const line of linesFromEnd(transcript)) {
    const record = parsed(line);
    if (record === undefined) continue;
    if (userRequest(record) !== "" || stopHookFeedback(record).includes(REASON)) break;
    if (record["type"] === "assistant") newestFirst.push(blocks(record).flatMap((block) => (block["type"] === "tool_use" && typeof block["name"] === "string" ? [block["name"]] : [])));
  }

  return newestFirst.toReversed().flat();
}

/** Whether a browser tool was called after the last close, or with no close at all. */
export function leftOpen(tools: readonly string[]): boolean {
  const used = tools.findLastIndex((name) => BROWSER_TOOL.test(name) && !name.endsWith(CLOSE_SUFFIX));

  return used !== -1 && !tools.slice(used + 1).some((name) => BROWSER_TOOL.test(name) && name.endsWith(CLOSE_SUFFIX));
}

export const hook: Hook = (input) => {
  const transcript = stringField(input, "transcript_path");
  if (input["stop_hook_active"] === true || input["hook_event_name"] !== "Stop" || transcript === undefined || !existsSync(transcript)) return undefined;

  return leftOpen(toolsThisTurn(transcript)) ? { decision: "block", reason: REASON } : undefined;
};

if (import.meta.main) await main(hook);
