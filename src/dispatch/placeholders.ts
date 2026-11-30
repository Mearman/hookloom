/**
 * Names a registry may write in a command to reach this installation, replaced before any shell reads the command so one spelling works in all of them: the directory of the installed package, which changes with every version, and the Node running the dispatcher.
 */
import { packageRoot } from "../package-root.ts";
import type { Handler } from "../registry/schema.ts";

function replaced(text: string): string {
  return text.replaceAll("${HOOKLOOM_ROOT}", packageRoot.replaceAll("\\", "/").replace(/\/$/u, "")).replaceAll("${HOOKLOOM_NODE}", process.execPath.replaceAll("\\", "/"));
}

export function withPlaceholders(handler: Handler): Handler {
  if (handler.type !== "command") return handler;
  const { command, commandWindows, args } = handler;

  return {
    ...handler,
    command: replaced(command),
    ...(commandWindows === undefined ? {} : { commandWindows: replaced(commandWindows) }),
    ...(args === undefined ? {} : { args: args.map(replaced) }),
  };
}
