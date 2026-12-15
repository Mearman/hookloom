/**
 * Matcher evaluation with each harness's own rules, so a hook moved into the registry keeps the calls it matched natively. Codex's rules are those of `codex-rs/hooks/src/engine/matcher.rs`.
 */
import type { Harness } from "./events.ts";

/* The characters that keep a matcher an exact string or a list of exact strings. Any other character makes it a regular expression. */
const CLAUDE_EXACT = /^[A-Za-z0-9_\- ,|]*$/u;
const CLAUDE_NARROW_EXACT = /^[A-Za-z0-9_|]*$/u;
const CODEX_EXACT = /^[A-Za-z0-9_|]*$/u;
const CLAUDE_NARROW_EVENTS: ReadonlySet<string> = new Set(["FileChanged", "StopFailure"]);

function alternatives(harness: Harness, event: string, matcher: string): readonly string[] | undefined {
  if (harness === "codex" || harness === "antigravity") return CODEX_EXACT.test(matcher) ? matcher.split("|") : undefined;
  if (CLAUDE_NARROW_EVENTS.has(event)) return CLAUDE_NARROW_EXACT.test(matcher) ? matcher.split("|") : undefined;

  return CLAUDE_EXACT.test(matcher) ? matcher.split(/[|,]/u).map((name) => name.trim()) : undefined;
}

/** Whether a matcher selects every occurrence of an event. */
export function matchesEverything(matcher: string): boolean {
  return matcher === "" || matcher === "*";
}

/**
 * Whether a matcher selects an occurrence described by `values`: the value of the event's match field, followed by any other names the harness accepts for it.
 * @throws SyntaxError when the matcher is on the regular-expression path and is not a valid regular expression.
 */
export function matchesMatcher(harness: Harness, event: string, matcher: string, values: readonly string[]): boolean {
  if (matchesEverything(matcher)) return true;
  const exact = alternatives(harness, event, matcher);
  if (exact !== undefined) return values.some((value) => exact.includes(value));
  /* No flags: the harnesses compile a matcher without any, and the `u` flag would reject escapes they accept. */
  const pattern = new RegExp(matcher);

  return values.some((value) => pattern.test(value));
}
