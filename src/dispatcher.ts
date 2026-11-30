/**
 * The program the plugin's hook entries run: `dispatcher.js <claude|codex>` with the hook input on standard input.
 */
import { text } from "node:stream/consumers";
import { harnesses } from "./events.ts";
import { dispatch } from "./dispatch/run.ts";

const harness = harnesses.find((name) => name === process.argv[2]);

try {
  if (harness === undefined) throw new Error(`expected one of ${harnesses.join(", ")} as the argument`);
  const response = await dispatch(harness, await text(process.stdin), process.env);
  process.stdout.write(response.stdout);
  process.stderr.write(response.stderr);
  process.exitCode = response.code;
} catch (error) {
  process.stderr.write(`hookloom: ${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
