//! Harness event contracts matching Claude Code, Codex, and Antigravity specifications.

use agent_session::{BuiltinHarness, HarnessName};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// Supported AI agent harnesses targeted by `hookloom`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    /// Claude Code CLI / plugin hooks.
    Claude,
    /// OpenAI Codex CLI hooks.
    Codex,
    /// Google Antigravity IDE / agent hooks.
    Antigravity,
}

impl Harness {
    /// All supported harnesses in canonical declaration order.
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Antigravity];

    /// Parses a CLI/config harness name (`"claude"`, `"codex"`, or `"antigravity"`).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "antigravity" => Some(Self::Antigravity),
            _ => None,
        }
    }

    /// Lowercase canonical identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
        }
    }

    /// Maps to the canonical `agent-session` [`HarnessName`].
    #[must_use]
    pub const fn to_agent_session_harness(self) -> HarnessName {
        match self {
            Self::Claude => HarnessName::Builtin(BuiltinHarness::ClaudeCode),
            Self::Codex => HarnessName::Builtin(BuiltinHarness::Codex),
            Self::Antigravity => HarnessName::Builtin(BuiltinHarness::Agy),
        }
    }
}

impl fmt::Display for Harness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Timeout budget in seconds applied to general events and plugin hooks.
pub const GENERAL_TIMEOUT_SECONDS: f64 = 600.0;

const CLAUDE_SESSION_END_SECONDS: f64 = 1.5;
const CLAUDE_PROMPT_SECONDS: f64 = 30.0;
const CLAUDE_DISPLAY_SECONDS: f64 = 10.0;
const CODEX_SHUTDOWN_DEFAULT_SECONDS: f64 = 1.0;
const CODEX_SHUTDOWN_MAX_SECONDS: f64 = 3.0;
const ANTIGRAVITY_DEFAULT_SECONDS: f64 = 30.0;

/// Timing, decision, matcher, and plugin-registration rules for a harness event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventContract {
    /// Payload field name compared with `matcher`, if matchers apply on this event.
    pub match_field: Option<&'static str>,
    /// Whether handler output can block, deny, or respond for the user.
    pub decides: bool,
    /// Whether the harness evaluates a handler's `if` permission rule on this event.
    pub evaluates_if: bool,
    /// Default timeout budget in seconds when a handler configures none.
    pub default_timeout_seconds: f64,
    /// Maximum timeout budget in seconds obtainable inside a plugin hook entry.
    pub max_timeout_seconds: f64,
    /// Whether the plugin registers a hook entry for this event.
    pub registered_by_plugin: bool,
}

const GENERAL: EventContract = EventContract {
    match_field: None,
    decides: false,
    evaluates_if: false,
    default_timeout_seconds: GENERAL_TIMEOUT_SECONDS,
    max_timeout_seconds: GENERAL_TIMEOUT_SECONDS,
    registered_by_plugin: true,
};

const fn matching(match_field: &'static str) -> EventContract {
    EventContract {
        match_field: Some(match_field),
        ..GENERAL
    }
}

const fn tool_event(match_field: &'static str) -> EventContract {
    EventContract {
        evaluates_if: true,
        ..matching(match_field)
    }
}

const fn deciding(contract: EventContract) -> EventContract {
    EventContract {
        decides: true,
        ..contract
    }
}

const CODEX_SHUTDOWN: EventContract = EventContract {
    default_timeout_seconds: CODEX_SHUTDOWN_DEFAULT_SECONDS,
    max_timeout_seconds: CODEX_SHUTDOWN_MAX_SECONDS,
    ..GENERAL
};

const ANTIGRAVITY_GENERAL: EventContract = EventContract {
    default_timeout_seconds: ANTIGRAVITY_DEFAULT_SECONDS,
    ..GENERAL
};

const CLAUDE_EVENTS: [(&str, EventContract); 34] = [
    ("SessionStart", matching("source")),
    ("Setup", matching("trigger")),
    (
        "UserPromptSubmit",
        deciding(EventContract {
            default_timeout_seconds: CLAUDE_PROMPT_SECONDS,
            ..GENERAL
        }),
    ),
    ("UserPromptExpansion", deciding(matching("command_name"))),
    ("PreSkillShellCommand", deciding(tool_event("tool_name"))),
    ("PreToolUse", deciding(tool_event("tool_name"))),
    ("PermissionRequest", deciding(tool_event("tool_name"))),
    ("PermissionDenied", deciding(tool_event("tool_name"))),
    ("PostToolUse", tool_event("tool_name")),
    ("PostToolUseFailure", tool_event("tool_name")),
    ("PostToolBatch", deciding(GENERAL)),
    ("Notification", matching("notification_type")),
    (
        "MessageDisplay",
        EventContract {
            default_timeout_seconds: CLAUDE_DISPLAY_SECONDS,
            ..GENERAL
        },
    ),
    ("SubagentStart", matching("agent_type")),
    ("SubagentStop", deciding(matching("agent_type"))),
    ("TaskCreated", deciding(GENERAL)),
    ("TaskCompleted", deciding(GENERAL)),
    ("Stop", deciding(GENERAL)),
    ("StopFailure", matching("error")),
    ("TeammateIdle", deciding(GENERAL)),
    ("InstructionsLoaded", matching("load_reason")),
    ("ConfigChange", deciding(matching("source"))),
    ("CwdChanged", GENERAL),
    ("DirectoryAdded", matching("source")),
    (
        "FileChanged",
        EventContract {
            registered_by_plugin: false,
            ..matching("file_path")
        },
    ),
    (
        "WorktreeCreate",
        deciding(EventContract {
            registered_by_plugin: false,
            ..GENERAL
        }),
    ),
    (
        "WorktreeRemove",
        deciding(EventContract {
            registered_by_plugin: false,
            ..GENERAL
        }),
    ),
    ("PreCompact", deciding(matching("trigger"))),
    ("PostCompact", matching("trigger")),
    (
        "PreModelSwitch",
        deciding(EventContract {
            default_timeout_seconds: CLAUDE_PROMPT_SECONDS,
            ..matching("to_model")
        }),
    ),
    (
        "PostModelSwitch",
        EventContract {
            default_timeout_seconds: CLAUDE_PROMPT_SECONDS,
            ..matching("to_model")
        },
    ),
    ("Elicitation", deciding(matching("mcp_server_name"))),
    ("ElicitationResult", deciding(matching("mcp_server_name"))),
    (
        "SessionEnd",
        EventContract {
            default_timeout_seconds: CLAUDE_SESSION_END_SECONDS,
            max_timeout_seconds: CLAUDE_SESSION_END_SECONDS,
            ..matching("reason")
        },
    ),
];

const CODEX_EVENTS: [(&str, EventContract); 14] = [
    ("SessionStart", matching("source")),
    ("UserPromptSubmit", deciding(GENERAL)),
    ("PreToolUse", deciding(matching("tool_name"))),
    ("PermissionRequest", deciding(matching("tool_name"))),
    ("PostToolUse", matching("tool_name")),
    ("PreModelRequest", deciding(GENERAL)),
    ("PostModelRequest", GENERAL),
    ("PreCompact", deciding(matching("trigger"))),
    ("PostCompact", matching("trigger")),
    ("SubagentStart", matching("agent_type")),
    ("SubagentStop", deciding(matching("agent_type"))),
    ("Stop", deciding(GENERAL)),
    ("Interrupt", CODEX_SHUTDOWN),
    (
        "SessionEnd",
        EventContract {
            match_field: Some("reason"),
            ..CODEX_SHUTDOWN
        },
    ),
];

const ANTIGRAVITY_EVENTS: [(&str, EventContract); 6] = [
    ("SessionStart", ANTIGRAVITY_GENERAL),
    (
        "PreToolUse",
        deciding(EventContract {
            match_field: Some("toolCall.name"),
            ..ANTIGRAVITY_GENERAL
        }),
    ),
    (
        "PostToolUse",
        EventContract {
            match_field: Some("toolCall.name"),
            ..ANTIGRAVITY_GENERAL
        },
    ),
    ("PreInvocation", deciding(ANTIGRAVITY_GENERAL)),
    ("PostInvocation", deciding(ANTIGRAVITY_GENERAL)),
    ("Stop", deciding(ANTIGRAVITY_GENERAL)),
];

/// Every event name published by `harness`, in contract order.
#[must_use]
pub fn event_names(harness: Harness) -> Vec<&'static str> {
    match harness {
        Harness::Claude => CLAUDE_EVENTS.iter().map(|(name, _)| *name).collect(),
        Harness::Codex => CODEX_EVENTS.iter().map(|(name, _)| *name).collect(),
        Harness::Antigravity => ANTIGRAVITY_EVENTS.iter().map(|(name, _)| *name).collect(),
    }
}

/// Union of every known event name across all supported harnesses.
#[must_use]
pub fn all_known_events() -> BTreeSet<&'static str> {
    let mut set = BTreeSet::new();
    for harness in Harness::ALL {
        set.extend(event_names(harness));
    }
    set
}

/// Returns the contract of `event` on `harness`, or `None` when unsupported.
#[must_use]
pub fn event_contract(harness: Harness, event: &str) -> Option<EventContract> {
    let table: &[(&str, EventContract)] = match harness {
        Harness::Claude => &CLAUDE_EVENTS,
        Harness::Codex => &CODEX_EVENTS,
        Harness::Antigravity => &ANTIGRAVITY_EVENTS,
    };
    table
        .iter()
        .find_map(|(name, contract)| (*name == event).then_some(*contract))
}
