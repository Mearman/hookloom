/**
 * What every example hook shares: reading its input, answering in the harness's output format and reading a tool call.
 */
import { text } from "node:stream/consumers";
import { type Payload, parsePayload, toolInput } from "../dispatch/payload.ts";
import { type SplitCommand, splitCommand } from "../dispatch/shell.ts";
import { type Harness, harnesses } from "../events.ts";

/** What a hook prints: a JSON response, or `undefined` to stay silent. */
export type Answer = Readonly<Record<string, unknown>> | undefined;

export type Hook = (input: Payload, harness: Harness) => Answer | Promise<Answer>;

/** Adds text to the conversation after an event. */
export function context(event: string, additionalContext: string): Answer {
  return { hookSpecificOutput: { hookEventName: event, additionalContext } };
}

/** Refuses a tool call before it runs, telling the agent why. */
export function deny(reason: string): Answer {
  return { hookSpecificOutput: { hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: reason } };
}

/** The shell command of a tool call, or `undefined` when the call runs none. */
export function shellCommand(input: Payload): string | undefined {
  const { command } = toolInput(input);

  return typeof command === "string" ? command : undefined;
}

/** The words of every simple command a command line runs; none when it cannot be split. */
export function commandWords(command: string): SplitCommand["words"] {
  return splitCommand(command)?.words ?? [];
}

/** The text a tool returned, whether the harness reports it whole or as separate output and error streams. */
export function toolOutput(input: Payload): string {
  const response = input["tool_response"];
  if (typeof response === "string") return response;
  if (response === undefined || response === null) return "";

  return JSON.stringify(response);
}

/** Runs a hook as the program a registry names: `<hook>.mjs <claude|codex>` with the event's input on standard input. */
export async function main(hook: Hook): Promise<void> {
  try {
    const harness = harnesses.find((name) => name === process.argv[2]);
    if (harness === undefined) throw new Error(`expected one of ${harnesses.join(", ")} as the argument`);
    const answer = await hook(parsePayload(await text(process.stdin)), harness);
    if (answer !== undefined) process.stdout.write(`${JSON.stringify(answer)}\n`);
  } catch (error) {
    process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`);
    process.exitCode = 1;
  }
}
