/**
 * Runs one handler: a command with the event's input on standard input, or an HTTP request carrying it.
 */
import { spawn } from "node:child_process";
import type { Harness } from "../events.ts";
import type { Handler } from "../registry/schema.ts";
import { type Invocation, invocation } from "./command-line.ts";
import { type Result, silent } from "./result.ts";
import { isRecord } from "./payload.ts";

export interface Execution {
  readonly harness: Harness;
  readonly input: string;
  /** The environment the handler adds to the dispatcher's own. */
  readonly env: Readonly<Record<string, string>>;
  readonly timeoutSeconds: number;
}

type CommandHandler = Extract<Handler, { type: "command" }>;
type HttpHandler = Extract<Handler, { type: "http" }>;

const MILLISECONDS_PER_SECOND = 1000;
/* The status a shell reports for a command stopped at its time limit, and for one it cannot start. */
const TIMED_OUT_CODE = 124;
const NOT_STARTED_CODE = 127;

function environment(execution: Execution): NodeJS.ProcessEnv {
  return { ...process.env, ...execution.env };
}

/* A hook may start further processes, so the whole group is stopped. */
function stop(pid: number, windows: boolean): void {
  if (windows) {
    spawn("taskkill", ["/pid", String(pid), "/T", "/F"], { stdio: "ignore" });

    return;
  }
  try {
    process.kill(-pid, "SIGKILL");
  } catch (error) {
    /* The group ended between the timer firing and the signal. */
    if (!(error instanceof Error && "code" in error && error.code === "ESRCH")) throw error;
  }
}

async function runInBackground(command: Invocation, execution: Execution): Promise<Result> {
  return new Promise((resolve) => {
    const child = spawn(command.program, [...command.args], { env: environment(execution), stdio: ["pipe", "ignore", "ignore"], detached: true, windowsHide: true, windowsVerbatimArguments: command.verbatim === true });
    child.once("error", (error) => {
      resolve({ ...silent, code: NOT_STARTED_CODE, stderr: `${error.message}\n`, failed: true });
    });
    /* A hook that exits without reading its input closes the pipe; that is not a failure of the dispatcher. */
    child.stdin.once("error", () => undefined);
    child.once("spawn", () => {
      child.stdin.end(execution.input, () => {
        child.unref();
        resolve(silent);
      });
    });
  });
}

async function runToCompletion(command: Invocation, execution: Execution, description: string): Promise<Result> {
  const windows = process.platform === "win32";

  return new Promise((resolve) => {
    const child = spawn(command.program, [...command.args], { env: environment(execution), stdio: "pipe", detached: !windows, windowsHide: true, windowsVerbatimArguments: command.verbatim === true });
    const stdout: Buffer[] = [];
    const stderr: Buffer[] = [];
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      if (child.pid !== undefined) stop(child.pid, windows);
    }, execution.timeoutSeconds * MILLISECONDS_PER_SECOND);
    const finish = (result: Result): void => {
      clearTimeout(timer);
      resolve(result);
    };
    child.stdout.on("data", (chunk: Buffer) => {
      stdout.push(chunk);
    });
    child.stderr.on("data", (chunk: Buffer) => {
      stderr.push(chunk);
    });
    child.stdin.once("error", () => undefined);
    child.once("error", (error) => {
      finish({ ...silent, code: NOT_STARTED_CODE, stderr: `${error.message}\n`, failed: true });
    });
    child.once("close", (code) => {
      const errors = Buffer.concat(stderr).toString("utf8");
      finish({
        code: timedOut ? TIMED_OUT_CODE : (code ?? 1),
        stdout: Buffer.concat(stdout).toString("utf8"),
        stderr: timedOut ? `${errors}Hook command timed out after ${String(execution.timeoutSeconds)} seconds: ${description}\n` : errors,
        failed: timedOut || code === null || code === NOT_STARTED_CODE,
        timedOut,
      });
    });
    child.stdin.end(execution.input);
  });
}

function expandAllowed(value: string, allowed: readonly string[], env: NodeJS.ProcessEnv): string {
  return value.replaceAll(/\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?/gu, (_reference, name: string) => (allowed.includes(name) ? (env[name] ?? "") : ""));
}

function isJsonObject(text: string): boolean {
  try {
    const value: unknown = JSON.parse(text);

    return isRecord(value);
  } catch {
    return false;
  }
}

async function post(handler: HttpHandler, execution: Execution): Promise<Result> {
  const env = environment(execution);
  const headers = new Headers({ "Content-Type": "application/json" });
  for (const [name, value] of Object.entries(handler.headers ?? {})) headers.set(name, expandAllowed(value, handler.allowedEnvVars ?? [], env));
  const failure = (stderr: string, timedOut = false): Result => ({ code: 1, stdout: "", stderr: `${stderr}\n`, failed: true, timedOut });
  try {
    const response = await fetch(handler.url, { method: "POST", headers, body: execution.input, signal: AbortSignal.timeout(execution.timeoutSeconds * MILLISECONDS_PER_SECOND) });
    const body = await response.text();
    if (!response.ok) return failure(`HTTP hook returned status ${String(response.status)}`);
    if (body.trim() === "") return silent;
    if (!isJsonObject(body)) return failure("HTTP hook response is not a JSON object");

    return { ...silent, stdout: body };
  } catch (error) {
    const timedOut = error instanceof Error && error.name === "TimeoutError";

    return failure(`HTTP hook request failed: ${error instanceof Error ? error.message : String(error)}`, timedOut);
  }
}

async function runCommand(handler: CommandHandler, execution: Execution): Promise<Result> {
  const command = invocation(execution.harness, handler, { windows: process.platform === "win32", env: environment(execution) });

  /* The dispatcher cannot wake a session later, so only a plain async handler runs unattended; asyncRewake runs in the foreground to deliver its verdict. */
  return handler.async === true ? runInBackground(command, execution) : runToCompletion(command, execution, handler.command);
}

export async function execute(handler: Handler, execution: Execution): Promise<Result> {
  return handler.type === "http" ? post(handler, execution) : runCommand(handler, execution);
}
