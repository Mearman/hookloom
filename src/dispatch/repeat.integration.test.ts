import { existsSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import type { Handler } from "../registry/schema.ts";
import type { Response } from "./combine.ts";
import { dropStalledStop, notePrompt, suppressRepeat } from "./repeat.ts";
import { type Result, silent } from "./result.ts";

const WINDOW_SECONDS = 600;
const WINDOW_MILLISECONDS = 600_000;
const handler = (repeat?: Handler["repeat"]): Handler => ({ type: "command", command: "check", ...(repeat === undefined ? {} : { repeat }) });
const said = (stdout: string): Result => ({ ...silent, stdout });

afterEach(() => {
  vi.useRealTimers();
});

describe("the repeat window", () => {
  function speaker(repeat: Handler["repeat"] = { window_seconds: WINDOW_SECONDS }) {
    const box = sandbox();
    const directory = box.path("repeat");

    return {
      directory,
      say: (text: string, options: { session?: string; result?: Partial<Result>; speaking?: Handler } = {}) => {
        const { session = "s", result = {}, speaking = handler(repeat) } = options;

        return suppressRepeat(speaking, { directory, harness: "claude", event: "UserPromptSubmit", payload: { session_id: session } }, { ...said(text), ...result }).stdout;
      },
    };
  }

  it("silences an identical emission inside the window", () => {
    const { say } = speaker();
    expect([say("a"), say("a")]).toEqual(["a", ""]);
  });

  it("emits changed text again", () => {
    const { say } = speaker();
    expect([say("a"), say("b")]).toEqual(["a", "b"]);
  });

  it("runs the window from the last emission", () => {
    vi.useFakeTimers();
    const { say } = speaker();
    say("a");
    vi.advanceTimersByTime(WINDOW_MILLISECONDS);
    expect(say("a")).toBe("a");
  });

  it("ignores digits only when asked", () => {
    const strict = speaker();
    expect([strict.say("12 GB free"), strict.say("13 GB free")]).toEqual(["12 GB free", "13 GB free"]);
    const loose = speaker({ window_seconds: WINDOW_SECONDS, ignore_digits: true });
    expect([loose.say("12 GB free"), loose.say("1,3.5 GB free")]).toEqual(["12 GB free", ""]);
  });

  it("keeps sessions apart", () => {
    const { say } = speaker();
    expect([say("a", { session: "one" }), say("a", { session: "two" })]).toEqual(["a", "a"]);
  });

  it("suppresses nothing without a session id", () => {
    const { say } = speaker();
    expect([say("a", { session: "" }), say("a", { session: "" })]).toEqual(["a", "a"]);
  });

  it.each([
    '{"decision":"block","reason":"x"}',
    '{"continue":false}',
    '{"hookSpecificOutput":{"permissionDecision":"deny"}}',
    '{"terminationBehavior":"terminate"}',
    '{"terminationBehavior":"force_continue"}',
  ])("never suppresses a decision: %s", (output) => {
    const { say } = speaker();
    expect([say(output), say(output)]).toEqual([output, output]);
  });

  it("leaves a handler without repeat alone", () => {
    const { say } = speaker();
    const speaking = handler();
    expect([say("a", { speaking }), say("a", { speaking })]).toEqual(["a", "a"]);
  });

  it("passes a failure through without recording it", () => {
    const { say, directory } = speaker();
    expect(say("a", { result: { code: 1 } })).toBe("a");
    expect(existsSync(directory)).toBe(false);
  });

  it("emits when its record is corrupt", () => {
    const { say, directory } = speaker();
    say("a");
    for (const name of readdirSync(directory)) writeFileSync(join(directory, name), "{");
    expect(say("a")).toBe("a");
  });

  it("emits rather than raising when its directory cannot be written", () => {
    const { say, directory } = speaker();
    writeFileSync(directory, "a file where the directory belongs");
    expect([say("a"), say("a")]).toEqual(["a", "a"]);
  });
});

describe("a Stop block repeated with no progress", () => {
  const block: Response = { code: 0, stdout: '{"decision":"block","reason":"finish"}', stderr: "" };
  const nothing: Response = { code: 0, stdout: "", stderr: "" };

  function stop() {
    const box = sandbox();
    const directory = box.path("repeat");
    const transcript = box.path("transcript.jsonl");
    const calls = (...ids: readonly string[]) => {
      writeFileSync(transcript, ids.map((id) => JSON.stringify({ type: "assistant", message: { content: [{ type: "tool_use", id }] } })).join("\n"));
    };
    calls("one");
    const payload = (extra: Record<string, unknown> = {}) => ({ session_id: "s", transcript_path: transcript, ...extra });

    return {
      directory,
      transcript,
      calls,
      payload,
      send: (options: { response?: Response; event?: string; extra?: Record<string, unknown> } = {}) => {
        const { response = block, event = "Stop", extra = {} } = options;

        return dropStalledStop(directory, event, payload(extra), response);
      },
    };
  }

  it("passes the first block", () => {
    expect(stop().send()).toEqual(block);
  });

  it("drops an identical block when no tool has run since", () => {
    const { send } = stop();
    send();
    expect(send()).toEqual(nothing);
  });

  it("passes the same block after a new tool call", () => {
    const { send, calls } = stop();
    send();
    calls("one", "two");
    expect(send()).toEqual(block);
  });

  it("passes a different reason", () => {
    const { send } = stop();
    send();
    const other = { ...block, stdout: '{"decision":"block","reason":"other"}' };
    expect(send({ response: other })).toEqual(other);
  });

  it("forgets the block on a prompt from the user", () => {
    const { send, directory, payload } = stop();
    send();
    notePrompt(directory, "UserPromptSubmit", payload({ prompt: "carry on" }));
    expect(send()).toEqual(block);
  });

  it.each([
    "<task-notification>\n<status>completed</status>\n</task-notification>",
    "Stop hook feedback: finish",
    "<system-reminder>note</system-reminder>",
    '<agent-message from="a">\nreport\n</agent-message>',
  ])("remembers through a prompt the harness wrote: %j", (prompt) => {
    const { send, directory, payload } = stop();
    send();
    notePrompt(directory, "UserPromptSubmit", payload({ prompt }));
    expect(send()).toEqual(nothing);
  });

  it("treats an exit-two block the same way", () => {
    const { send } = stop();
    const exit = { code: 2, stdout: "", stderr: "finish\n" };
    expect(send({ response: exit })).toEqual(exit);
    expect(send({ response: exit })).toEqual(nothing);
  });

  it("never touches a response that is not a block", () => {
    const { send } = stop();
    const advice = { code: 0, stdout: '{"systemMessage":"x"}', stderr: "" };
    expect([send({ response: advice }), send({ response: advice })]).toEqual([advice, advice]);
  });

  it("keeps sessions and subagents apart", () => {
    const { send } = stop();
    send();
    expect(send({ event: "SubagentStop", extra: { agent_id: "a" } })).toEqual(block);
    expect(send({ extra: { session_id: "t" } })).toEqual(block);
  });

  it("never touches other events", () => {
    const { send } = stop();
    expect([send({ event: "PreToolUse" }), send({ event: "PreToolUse" })]).toEqual([block, block]);
  });

  it("passes the block when the transcript cannot be read", () => {
    const { send, transcript } = stop();
    send();
    rmSync(transcript);
    expect(send()).toEqual(block);
  });

  it("passes the block when its record is corrupt", () => {
    const { send, directory } = stop();
    send();
    for (const name of readdirSync(directory)) writeFileSync(join(directory, name), "{");
    expect(send()).toEqual(block);
  });

  it("leaves Antigravity Stop continuations untouched and clears state on PreInvocation invocation 0", () => {
    const { send, directory } = stop();
    const cont: Response = { code: 0, stdout: '{"decision":"continue","reason":"finish"}', stderr: "" };
    expect(dropStalledStop(directory, "Stop", { hookEventName: "Stop", conversationId: "c1" }, cont)).toEqual(cont);
    send();
    notePrompt(directory, "PreInvocation", { conversationId: "s", invocationNum: 0, lastUserInput: "carry on" });
    expect(send()).toEqual(block);
  });
});
