/**
 * The example hooks this package ships, and the registry groups that run each. None runs until a user adds it.
 */
import type { Harness } from "../events.ts";

export interface Registration {
  readonly event: string;
  readonly harnesses: readonly Harness[];
  readonly matcher?: string;
  /** Start the hook only for calls whose shell command could concern it. */
  readonly commandPattern?: string;
  readonly timeout: number;
}

export interface Example {
  readonly name: string;
  readonly summary: string;
  /** Programs the hook runs besides Node. */
  readonly needs: readonly string[];
  readonly registrations: readonly Registration[];
}

const BOTH: readonly Harness[] = ["claude", "codex"];
/* Time for one program lookup over the network, and for the several some hooks make. */
const LOCAL_SECONDS = 10;
const NETWORK_SECONDS = 90;
const TWO_LOOKUPS_SECONDS = 15;

export const examples: readonly Example[] = [
  {
    name: "blocked-fetch",
    summary: "After a page fetch is refused or blocked, suggest trying a browser.",
    needs: [],
    registrations: [
      { event: "PostToolUse", harnesses: ["claude"], matcher: "WebFetch|Agent", timeout: LOCAL_SECONDS },
      { event: "PostToolUse", harnesses: BOTH, matcher: "Bash", commandPattern: "\\b(?:curl|wget|http|https)\\b", timeout: LOCAL_SECONDS },
    ],
  },
  {
    name: "github-rate-limit",
    summary: "After gh is refused for a rate limit, point at the REST route.",
    needs: [],
    registrations: [{ event: "PostToolUse", harnesses: BOTH, matcher: "Bash", commandPattern: "\\bgh\\b", timeout: LOCAL_SECONDS }],
  },
  {
    name: "repository-metadata",
    summary: "After a repository is created, forked, renamed or moved, ask for its description and topics.",
    needs: [],
    registrations: [{ event: "PostToolUse", harnesses: BOTH, matcher: "Bash", commandPattern: "\\bgh\\s+(?:repo\\s+(?:create|fork|rename)|api\\b.*/transfer)\\b", timeout: LOCAL_SECONDS }],
  },
  {
    name: "browser-close",
    summary: "At the end of a turn that left the Playwright browser open, ask for it to be closed.",
    needs: [],
    registrations: [{ event: "Stop", harnesses: ["claude"], timeout: LOCAL_SECONDS }],
  },
  {
    name: "dash-guard",
    summary: "Refuse a change or published message that adds an em-dash, or a spaced double hyphen used as one.",
    needs: [],
    registrations: [
      { event: "PreToolUse", harnesses: ["claude"], matcher: "Edit|Write|NotebookEdit|Bash", timeout: LOCAL_SECONDS },
      { event: "PreToolUse", harnesses: ["codex"], matcher: "Bash|apply_patch", timeout: LOCAL_SECONDS },
    ],
  },
  {
    name: "dewrap",
    summary: "After an edit, join hard-wrapped Markdown paragraphs and comments into single lines. Changes your files.",
    needs: [],
    registrations: [
      { event: "PostToolUse", harnesses: ["claude"], matcher: "Edit|Write", timeout: LOCAL_SECONDS },
      { event: "PostToolUse", harnesses: ["codex"], matcher: "apply_patch", timeout: LOCAL_SECONDS },
    ],
  },
  {
    name: "private-reference-guard",
    summary: "Refuse to name a private GitHub repository in a public one.",
    needs: ["git", "gh"],
    registrations: [
      { event: "PreToolUse", harnesses: ["claude"], matcher: "Edit|Write|NotebookEdit", timeout: NETWORK_SECONDS },
      { event: "PreToolUse", harnesses: BOTH, matcher: "Bash", commandPattern: "\\b(?:gh|git)\\b", timeout: NETWORK_SECONDS },
    ],
  },
  {
    name: "issue-comment-guard",
    summary: "Refuse a comment on your own issue that nobody else has joined: edit its body instead.",
    needs: ["gh"],
    registrations: [{ event: "PreToolUse", harnesses: BOTH, matcher: "Bash", commandPattern: "\\bgh\\b", timeout: NETWORK_SECONDS }],
  },
  {
    name: "default-branch-health",
    summary: "On a prompt, warn when the default branch of the repository in use is red.",
    needs: ["git", "gh"],
    registrations: [{ event: "UserPromptSubmit", harnesses: BOTH, timeout: TWO_LOOKUPS_SECONDS }],
  },
];
