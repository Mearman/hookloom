/**
 * Separates what a person wrote in a prompt from what the harness put there: other sessions' messages, background-task notices and the harness's own wrappers arrive through the same field as typing.
 */

/* Blocks carrying another agent's or a background task's message. The closing tag counts only on the opening line or at the start of a line, so a report naming its own closing tag mid-sentence stays inside its block. */
const MESSAGE_BLOCK = /<(?<tag>agent-message|teammate-message|cross-session-message|task-notification)(?=[\s/>])[^>\n]*>(?:[^\n]*?<\/\k<tag>>|[\s\S]*?^[ \t]*<\/\k<tag>>)/gmu;

/* Blocks the harness wraps its own notices and context in. */
const NOTICE_BLOCK = /<(?<tag>system-reminder|codex_internal_context)(?=[\s/>])[^>]*>[\s\S]*?<\/\k<tag>>|<artifact-content-authored-by-others\s*\/>/gu;

/* Notices about messages between sessions: whether one was delivered, and that a session being waited on went idle. */
const CROSS_SESSION_NOTICE = /^\[Cross-session idle notice\](?:[\s\S]*?This is an automated notice from that session's harness[^\n]*|[^\n]*)|^\[Cross-session delivery notice\][^\n]*$/gmu;

/* The lines the harness writes around those blocks, and its notices that have no block of their own. */
const HARNESS_LINES = new RegExp(
  [
    "^Another Claude session sent a message(?: while you were working)?:[ \\t]*$",
    "^This came from another Claude session\\b[^\\n]*\\bnot typed by your user\\b[^\\n]*$",
    '^That "[^\\n]*?" is an agent working inside this same session\\b[^\\n]*$',
    "^\\[SYSTEM NOTIFICATION - NOT USER INPUT\\][ \\t]*(?:\\n(?:This is an automated background-task event|Do NOT interpret this as|No human input has been received)[^\\n]*)*",
    /* A goal check-in quotes the goal condition, which may span lines, and ends with the instruction to check on the background work. */
    "^Goal check-in: «(?:[\\s\\S]*?^Check on their progress[^\\n]*|[^\\n]*)",
    "^\\[Earlier usage-limit notes no longer apply\\.[^\\n]*$",
    "^\\[Request interrupted by user[^\\n]*$",
    "^This session is being continued from another machine\\. Application state may have changed\\.[^\\n]*$",
  ].join("|"),
  "gmu",
);

/* Prompts that are the harness's from the first line to the last. */
const HARNESS_PROMPT = /^\s*(?:Stop hook feedback:|Base directory for this skill:|This session is being continued from a previous conversation|The summarized conversation included Artifact content)/u;

/** The prompt without other sessions' messages and the harness's notices, keeping the user's commands and attachments; empty when nothing of the user's is left. */
export function withoutHarnessMessages(prompt: string): string {
  const stripped = [MESSAGE_BLOCK, NOTICE_BLOCK, CROSS_SESSION_NOTICE, HARNESS_LINES].reduce((text, pattern) => text.replaceAll(pattern, " "), prompt);

  return HARNESS_PROMPT.test(stripped) ? "" : stripped.trim();
}
