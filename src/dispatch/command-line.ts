/**
 * The program and arguments with which each harness runs a command hook on each platform.
 */
import { existsSync } from "node:fs";
import { delimiter, join } from "node:path";
import type { Harness } from "../events.ts";

export interface Invocation {
  readonly program: string;
  readonly args: readonly string[];
  /** Windows only: pass the arguments to the process exactly as written. */
  readonly verbatim?: boolean;
}

export interface Platform {
  readonly windows: boolean;
  readonly env: Readonly<Record<string, string | undefined>>;
}

interface CommandHandler {
  readonly command: string;
  readonly args?: readonly string[] | undefined;
  readonly commandWindows?: string | undefined;
  readonly shell?: "bash" | "powershell" | undefined;
}

const GIT_BASH_INSTALLS = ["C:\\Program Files\\Git\\bin\\bash.exe", "C:\\Program Files (x86)\\Git\\bin\\bash.exe"];

function gitBash(platform: Platform): string | undefined {
  return platform.env["CLAUDE_CODE_GIT_BASH_PATH"] ?? GIT_BASH_INSTALLS.find((path) => existsSync(path));
}

function onPath(platform: Platform, program: string): boolean {
  return (platform.env["PATH"] ?? platform.env["Path"] ?? "").split(delimiter).some((directory) => directory !== "" && existsSync(join(directory, program)));
}

function powershell(platform: Platform, command: string): Invocation {
  return { program: onPath(platform, "pwsh.exe") ? "pwsh.exe" : "powershell.exe", args: ["-NoProfile", "-Command", command] };
}

/**
 * Claude Code runs a command with `sh -c`, or on Windows with Git Bash and otherwise PowerShell. Codex runs it with the user's login shell, or on Windows with the command interpreter.
 * @throws Error when the handler asks for PowerShell outside Windows.
 */
export function invocation(harness: Harness, handler: CommandHandler, platform: Platform): Invocation {
  if (handler.args !== undefined) return { program: handler.command, args: handler.args };
  const command = platform.windows ? (handler.commandWindows ?? handler.command) : handler.command;
  if (handler.shell === "powershell") {
    if (!platform.windows) throw new Error("PowerShell command hooks require Windows");

    return powershell(platform, command);
  }
  if (harness === "codex") {
    return platform.windows
      ? { program: platform.env["COMSPEC"] ?? "cmd.exe", args: ["/C", `"${command}"`], verbatim: true }
      : { program: platform.env["SHELL"] ?? "/bin/sh", args: ["-lc", command] };
  }
  if (!platform.windows) return { program: handler.shell === "bash" ? "bash" : "/bin/sh", args: ["-c", command] };
  const bash = gitBash(platform);
  if (handler.shell === "bash") return { program: bash ?? "bash", args: ["-c", command] };

  return bash === undefined ? powershell(platform, command) : { program: bash, args: ["-c", command] };
}
