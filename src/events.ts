/**
 * What each harness does with each lifecycle event, as published at https://code.claude.com/docs/en/hooks, https://learn.chatgpt.com/docs/hooks and Antigravity's hooks documentation.
 */

export const harnesses = ["claude", "codex", "antigravity"] as const;

export type Harness = (typeof harnesses)[number];

export interface EventContract {
  /** The payload field a matcher is compared with. Absent when the harness ignores matchers on the event. */
  readonly matchField?: string;
  /** Whether a handler's output can change what the harness does next, by blocking, denying or answering for the user. */
  readonly decides: boolean;
  /** Whether the harness evaluates a handler's `if` permission rule on the event. */
  readonly evaluatesIf: boolean;
  /** Seconds a handler gets when it configures no timeout. */
  readonly defaultTimeoutSeconds: number;
  /** The longest budget a handler can obtain when it runs inside a plugin hook entry. */
  readonly maxTimeoutSeconds: number;
  /** Whether the plugin registers a hook entry for the event. */
  readonly registeredByPlugin: boolean;
}

/** The budget both harnesses give a command handler on most events, and the budget the plugin's entries ask for. */
export const GENERAL_TIMEOUT_SECONDS = 600;

const general: EventContract = {
  decides: false,
  evaluatesIf: false,
  defaultTimeoutSeconds: GENERAL_TIMEOUT_SECONDS,
  maxTimeoutSeconds: GENERAL_TIMEOUT_SECONDS,
  registeredByPlugin: true,
};

function matching(matchField: string): EventContract {
  return { ...general, matchField };
}

function toolEvent(matchField: string): EventContract {
  return { ...matching(matchField), evaluatesIf: true };
}

function deciding(contract: EventContract): EventContract {
  return { ...contract, decides: true };
}

/* Claude Code gives SessionEnd hooks a shared budget which a timeout on a plugin hook does not raise. */
const CLAUDE_SESSION_END_SECONDS = 1.5;
const CLAUDE_PROMPT_SECONDS = 30;
const CLAUDE_DISPLAY_SECONDS = 10;
/* Codex limits both shutdown events however long a handler asks for. */
const CODEX_SHUTDOWN_DEFAULT_SECONDS = 1;
const CODEX_SHUTDOWN_MAX_SECONDS = 3;
/* Antigravity defaults every hook handler to 30 seconds when no timeout is configured. */
const ANTIGRAVITY_DEFAULT_SECONDS = 30;

const claude = {
  SessionStart: matching("source"),
  Setup: matching("trigger"),
  UserPromptSubmit: deciding({ ...general, defaultTimeoutSeconds: CLAUDE_PROMPT_SECONDS }),
  UserPromptExpansion: deciding(matching("command_name")),
  PreSkillShellCommand: deciding(toolEvent("tool_name")),
  PreToolUse: deciding(toolEvent("tool_name")),
  PermissionRequest: deciding(toolEvent("tool_name")),
  PermissionDenied: deciding(toolEvent("tool_name")),
  PostToolUse: toolEvent("tool_name"),
  PostToolUseFailure: toolEvent("tool_name"),
  PostToolBatch: deciding(general),
  Notification: matching("notification_type"),
  MessageDisplay: { ...general, defaultTimeoutSeconds: CLAUDE_DISPLAY_SECONDS },
  SubagentStart: matching("agent_type"),
  SubagentStop: deciding(matching("agent_type")),
  TaskCreated: deciding(general),
  TaskCompleted: deciding(general),
  Stop: deciding(general),
  StopFailure: matching("error"),
  TeammateIdle: deciding(general),
  InstructionsLoaded: matching("load_reason"),
  ConfigChange: deciding(matching("source")),
  CwdChanged: general,
  DirectoryAdded: matching("source"),
  /* A static plugin entry cannot name the files to watch, and registering a worktree event replaces Claude Code's own worktree behaviour. */
  FileChanged: { ...matching("file_path"), registeredByPlugin: false },
  WorktreeCreate: deciding({ ...general, registeredByPlugin: false }),
  WorktreeRemove: deciding({ ...general, registeredByPlugin: false }),
  PreCompact: deciding(matching("trigger")),
  PostCompact: matching("trigger"),
  PreModelSwitch: deciding({ ...matching("to_model"), defaultTimeoutSeconds: CLAUDE_PROMPT_SECONDS }),
  PostModelSwitch: { ...matching("to_model"), defaultTimeoutSeconds: CLAUDE_PROMPT_SECONDS },
  Elicitation: deciding(matching("mcp_server_name")),
  ElicitationResult: deciding(matching("mcp_server_name")),
  SessionEnd: { ...matching("reason"), defaultTimeoutSeconds: CLAUDE_SESSION_END_SECONDS, maxTimeoutSeconds: CLAUDE_SESSION_END_SECONDS },
} satisfies Record<string, EventContract>;

const codexShutdown: EventContract = {
  ...general,
  defaultTimeoutSeconds: CODEX_SHUTDOWN_DEFAULT_SECONDS,
  maxTimeoutSeconds: CODEX_SHUTDOWN_MAX_SECONDS,
};

const codex = {
  SessionStart: matching("source"),
  UserPromptSubmit: deciding(general),
  PreToolUse: deciding(matching("tool_name")),
  PermissionRequest: deciding(matching("tool_name")),
  PostToolUse: matching("tool_name"),
  PreModelRequest: deciding(general),
  PostModelRequest: general,
  PreCompact: deciding(matching("trigger")),
  PostCompact: matching("trigger"),
  SubagentStart: matching("agent_type"),
  SubagentStop: deciding(matching("agent_type")),
  Stop: deciding(general),
  Interrupt: codexShutdown,
  SessionEnd: { ...codexShutdown, matchField: "reason" },
} satisfies Record<string, EventContract>;

const antigravityGeneral: EventContract = {
  ...general,
  defaultTimeoutSeconds: ANTIGRAVITY_DEFAULT_SECONDS,
};

const antigravity = {
  SessionStart: antigravityGeneral,
  PreToolUse: deciding({ ...antigravityGeneral, matchField: "toolCall.name" }),
  PostToolUse: { ...antigravityGeneral, matchField: "toolCall.name" },
  PreInvocation: deciding(antigravityGeneral),
  PostInvocation: deciding(antigravityGeneral),
  Stop: deciding(antigravityGeneral),
} satisfies Record<string, EventContract>;

const contracts: Record<Harness, Readonly<Record<string, EventContract>>> = { claude, codex, antigravity };

/** Every event the harness documents, in the order of its contract table. */
export function eventNames(harness: Harness): readonly string[] {
  return Object.keys(contracts[harness]);
}

/** The contract of an event, or `undefined` when the harness has no such event. */
export function eventContract(harness: Harness, event: string): EventContract | undefined {
  return Object.hasOwn(contracts[harness], event) ? contracts[harness][event] : undefined;
}
