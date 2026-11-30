/**
 * Finds and runs the programs the commands drive.
 */
import { execFile } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { delimiter, extname, isAbsolute, join, resolve } from "node:path";
import type { Environment } from "../paths.ts";

const COMMAND_TIMEOUT_MILLISECONDS = 300_000;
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

export async function runProgram(program: string, args: readonly string[], env: Environment): Promise<Finished> {
  const batch = process.platform === "win32" && BATCH_EXTENSIONS.has(extname(program).toLowerCase());

  return new Promise((resolveFinished) => {
    const child = execFile(batch ? quoted(program) : program, batch ? args.map(quoted) : [...args], { env, shell: batch, timeout: COMMAND_TIMEOUT_MILLISECONDS }, (error, stdout, stderr) => {
      const failure = error === null ? 0 : typeof error.code === "number" ? error.code : 1;
      resolveFinished({ code: failure, stdout, stderr });
    });
    child.stdin?.end();
  });
}
