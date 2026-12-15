/**
 * The program and arguments with which each harness runs a command hook on each platform.
 */
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, join } from "node:path";
import type { Harness } from "../events.ts";

export interface Invocation {
  readonly program: string;
  readonly args: readonly string[];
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

/** Whether Claude Code would run a hook command through PowerShell: on Windows without Git Bash. */
export function claudeUsesPowerShell(platform: Platform): boolean {
  return platform.windows && gitBash(platform) === undefined;
}

function onPath(platform: Platform, program: string): boolean {
  return (platform.env["PATH"] ?? platform.env["Path"] ?? "").split(delimiter).some((directory) => directory !== "" && existsSync(join(directory, program)));
}

function powershell(platform: Platform, command: string): Invocation {
  return { program: onPath(platform, "pwsh.exe") ? "pwsh.exe" : "powershell.exe", args: ["-NoProfile", "-Command", command] };
}

function expandHome(command: string, platform: Platform): string {
  const home = platform.env["USERPROFILE"] ?? platform.env["HOME"] ?? homedir();

  return command.startsWith("~/") ? `${home}${command.slice(1)}` : command;
}

/**
 * Claude Code runs a command with `sh -c`, or on Windows with Git Bash and otherwise PowerShell. Codex runs it with the session's shell and no login: the user's shell, or PowerShell on Windows (`build_hooks_config` in `codex-rs/core/src/session/mod.rs`). Antigravity runs it with `sh -c` on Unix or `cmd /d /c` on Windows, expanding a leading `~/`.
 * @throws Error when the handler asks for PowerShell outside Windows.
 */
export function invocation(harness: Harness, handler: CommandHandler, platform: Platform): Invocation {
  if (handler.args !== undefined) return { program: handler.command, args: handler.args };
  const command = platform.windows ? (handler.commandWindows ?? handler.command) : handler.command;
  if (harness === "antigravity") {
    if (!platform.windows) return { program: "/bin/sh", args: ["-c", command] };

    return { program: platform.env["COMSPEC"] ?? "cmd.exe", args: ["/d", "/c", expandHome(command, platform)] };
  }
  if (handler.shell === "powershell") {
    if (!platform.windows) throw new Error("PowerShell command hooks require Windows");

    return powershell(platform, command);
  }
  if (harness === "codex") {
    return platform.windows ? powershell(platform, command) : { program: platform.env["SHELL"] ?? "/bin/sh", args: ["-c", command] };
  }
  if (!platform.windows) return { program: handler.shell === "bash" ? "bash" : "/bin/sh", args: ["-c", command] };
  const bash = gitBash(platform);
  if (handler.shell === "bash") return { program: bash ?? "bash", args: ["-c", command] };

  return bash === undefined ? powershell(platform, command) : { program: bash, args: ["-c", command] };
}
