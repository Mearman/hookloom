/**
 * Where hookloom keeps a user's registry and its own disposable state.
 */
import { homedir } from "node:os";
import { join } from "node:path";

export type Environment = Readonly<Record<string, string | undefined>>;

function base(env: Environment, windows: string, xdg: string, fallback: readonly string[]): string {
  const chosen = process.platform === "win32" ? env[windows] : env[xdg];

  return chosen === undefined || chosen === "" ? join(homedir(), ...fallback) : chosen;
}

/** The registry file: `HOOKLOOM_REGISTRY` when set, otherwise `hookloom/registry.json` in the user's configuration directory. */
export function registryPath(env: Environment): string {
  return env["HOOKLOOM_REGISTRY"] ?? join(base(env, "APPDATA", "XDG_CONFIG_HOME", [".config"]), "hookloom", "registry.json");
}

/** Cached results and session state, all of which may be deleted at any time: `HOOKLOOM_CACHE_DIR` overrides it. */
export function cacheDirectory(env: Environment): string {
  return env["HOOKLOOM_CACHE_DIR"] ?? join(base(env, "LOCALAPPDATA", "XDG_CACHE_HOME", [".cache"]), "hookloom");
}

/** The directory of Claude Code's user settings. */
export function claudeDirectory(env: Environment): string {
  return env["CLAUDE_CONFIG_DIR"] ?? join(homedir(), ".claude");
}
