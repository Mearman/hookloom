import { writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import { REASON, hook, leftOpen, toolsThisTurn } from "./browser-close.ts";
import { linesFromEnd } from "./transcript.ts";

/* Records of varying length in multi-byte text, read in blocks smaller than a record, so lines and characters straddle block boundaries. */
const RECORDS = 200;
const LONGEST_TEXT = 7;
const SMALL_BLOCK_BYTES = 13;
const NAVIGATE = "mcp__plugin_playwright_playwright__browser_navigate";
const CLOSE = "mcp__plugin_playwright_playwright__browser_close";
const user = (content: string, flags: Record<string, unknown> = {}) => ({ type: "user", message: { role: "user", content }, ...flags });
const calls = (...names: readonly string[]) => ({ type: "assistant", message: { role: "assistant", content: names.map((name) => ({ type: "tool_use", name })) } });
const result = { type: "user", message: { role: "user", content: [{ type: "tool_result", content: "ok" }] } };

function transcript(records: readonly unknown[]): string {
  const box = sandbox();
  const path = box.path("t.jsonl");
  writeFileSync(path, records.map((record) => JSON.stringify(record)).join("\n"));

  return path;
}

async function stop(records: readonly unknown[], extra: Record<string, unknown> = {}): Promise<string> {
  return JSON.stringify((await hook({ hook_event_name: "Stop", transcript_path: transcript(records), ...extra }, "claude")) ?? "");
}

/* Records written in the user's channel while a turn runs, or to start one, none of which is the user speaking. */
const harnessRecords = [
  user('Another Claude session sent a message:\n<agent-message from="w">\ndone\n</agent-message>'),
  user('<cross-session-message from="uds:/x">\ndone\n</cross-session-message>', { isMeta: true, origin: { kind: "peer" } }),
  user("<task-notification><task-id>a</task-id></task-notification>", { origin: { kind: "task-notification" } }),
  user("[Cross-session delivery notice] Your message to another session was held by that session.", { isMeta: true }),
  user("Base directory for this skill: /x", { isMeta: true }),
  user("<local-command-caveat>Caveat</local-command-caveat>", { isMeta: true }),
  user("[Image: original 10x10]", { isMeta: true }),
  user("Summary so far.", { isCompactSummary: true }),
  user("Stop hook feedback:\nOpen items remain.", { isMeta: true }),
];
const reminder = user(`Stop hook feedback:\n${REASON}`, { isMeta: true });

describe("the browser close guard", () => {
  it.each([
    [["Bash", NAVIGATE], true],
    [[NAVIGATE, CLOSE], false],
    [[NAVIGATE, CLOSE, NAVIGATE], true],
    [["Bash", "Read"], false],
    [["mcp__playwright__browser_click"], true],
  ])("judges %o", (tools, open) => {
    expect(leftOpen(tools)).toBe(open);
  });

  it("blocks when the turn left the browser open", async () => {
    expect(await stop([user("look"), calls(NAVIGATE), result])).toContain("block");
  });

  it("does not block again while a stop hook is already continuing", async () => {
    expect(await stop([user("x"), calls(NAVIGATE), result], { stop_hook_active: true })).toBe('""');
  });

  it("passes a close earlier in the turn, and use in an earlier turn", async () => {
    expect(await stop([user("x"), calls(NAVIGATE), result, calls(CLOSE), result])).toBe('""');
    expect(await stop([user("first"), calls(NAVIGATE), result, user("second"), calls("Bash"), result])).toBe('""');
  });

  it.each(harnessRecords)("does not start a new turn at %o", async (record) => {
    expect(await stop([user("look"), calls(NAVIGATE), result, record, calls("Bash"), result])).toContain("block");
    expect(await stop([user("look"), calls(NAVIGATE), result, reminder, calls("Bash"), result, record, calls("Bash"), result])).toBe('""');
  });

  it("flags a browser used again after the reminder", async () => {
    expect(await stop([user("look"), calls(NAVIGATE), result, reminder, calls(NAVIGATE), result])).toContain("block");
  });

  it("starts a new turn at the user's text beside a harness block", async () => {
    const beside = user("<task-notification><task-id>a</task-id></task-notification>\nnow something else");
    expect(await stop([user("first"), calls(NAVIGATE), result, beside, calls("Bash"), result])).toBe('""');
  });

  it("stops reading at the user's last request", () => {
    const old = Array.from({ length: 50 }, () => calls(NAVIGATE));
    expect(toolsThisTurn(transcript([...old, user("do it"), calls(NAVIGATE), result]))).toEqual([NAVIGATE]);
  });

  it("reads lines whole across block boundaries", () => {
    const path = transcript(Array.from({ length: RECORDS }, (_value, n) => ({ n, text: "é".repeat(n % LONGEST_TEXT) })));
    const read = [...linesFromEnd(path, SMALL_BLOCK_BYTES)].filter((line) => line !== "").map((line) => (JSON.parse(line) as { n: number }).n);
    expect(read).toEqual(Array.from({ length: RECORDS }, (_value, n) => RECORDS - 1 - n));
  });
});
