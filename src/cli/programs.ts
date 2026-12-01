/**
 * Finds and runs the programs the commands drive.
 */
import { spawn } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { delimiter, extname, isAbsolute, join, resolve } from "node:path";
import type { Environment } from "../paths.ts";
import { followInterrupts, stopTree } from "../process-tree.ts";

const COMMAND_TIMEOUT_MILLISECONDS = 300_000;
const MILLISECONDS_PER_SECOND = 1000;
const BATCH_EXTENSIONS: ReadonlySet<string> = new Set([".cmd", ".bat"]);

/** The absolute path of a program on the PATH, or `undefined` when there is none. */
export function findProgram(name: string, env: Environment): string | undefined {
  const windows = process.platform === "win32";
  const extensions = windows ? (env["PATHEXT"] ?? ".EXE;.CMD;.BAT").split(";") : [""];

  return (env["PATH"] ?? env["Path"] ?? "")
    .split(delimiter)
    .filter((directory) => directory !== "")
    .flatMap((directory) => extensions.map((extension) => join(directory, `${name}${extension}`)))
    .map((path) => (isAbsolute(path) ? path : resolve(path)))
    .find((path) => existsSync(path) && statSync(path).isFile());
}

export interface Finished {
  readonly code: number;
  readonly stdout: string;
  readonly stderr: string;
}

/* A batch file runs only through the command interpreter, which reads its arguments as one line. */
function quoted(argument: string): string {
  return /^[A-Za-z0-9_@.:/\\=-]+$/u.test(argument) ? argument : `"${argument.replaceAll('"', '""')}"`;
}

/** Runs a program to its end and returns what it printed. One still running at the limit is stopped with everything it started, and fails with a line saying so. */
export async function runProgram(program: string, args: readonly string[], env: Environment, limitMilliseconds: number = COMMAND_TIMEOUT_MILLISECONDS): Promise<Finished> {
  const windows = process.platform === "win32";
  const batch = windows && BATCH_EXTENSIONS.has(extname(program).toLowerCase());

  return new Promise((resolveFinished) => {
    const child = spawn(batch ? quoted(program) : program, batch ? args.map(quoted) : [...args], { env, shell: batch, detached: !windows, windowsHide: true, stdio: "pipe" });
    const release = followInterrupts(child);
    const stdout: Buffer[] = [];
    const stderr: Buffer[] = [];
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      if (child.pid !== undefined) stopTree(child.pid);
      /* A descendant that left the group would otherwise hold the pipes, and this call, open. */
      child.stdout.destroy();
      child.stderr.destroy();
    }, limitMilliseconds);
    const finish = (code: number): void => {
      clearTimeout(timer);
      release();
      const errors = Buffer.concat(stderr).toString("utf8");
      resolveFinished({
        code,
        stdout: Buffer.concat(stdout).toString("utf8"),
        stderr: timedOut ? `${errors}${program} timed out after ${String(limitMilliseconds / MILLISECONDS_PER_SECOND)} seconds\n` : errors,
      });
    };
    child.stdout.on("data", (chunk: Buffer) => {
      stdout.push(chunk);
    });
    child.stderr.on("data", (chunk: Buffer) => {
      stderr.push(chunk);
    });
    child.once("error", () => {
      finish(1);
    });
    child.once("close", (code) => {
      finish(timedOut ? 1 : (code ?? 1));
    });
    child.stdin.once("error", () => undefined);
    child.stdin.end();
  });
}
