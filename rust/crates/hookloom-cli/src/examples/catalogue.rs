//! Built-in example hooks shipped with `hookloom` (`hookloom examples list|add|remove`).

use hookloom_core::events::Harness;

/// One lifecycle registration belonging to an [`Example`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Registration {
    /// Target lifecycle event name.
    pub event: &'static str,
    /// Harnesses the registration applies to.
    pub harnesses: &'static [Harness],
    /// Optional matcher expression.
    pub matcher: Option<&'static str>,
    /// Optional `when` command regex pre-filter.
    pub command_pattern: Option<&'static str>,
    /// Hook execution timeout in seconds.
    pub timeout: f64,
}

/// Declarative definition of one built-in `hookloom` example hook.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Example {
    /// CLI identifier passed to `hookloom examples add <name>`.
    pub name: &'static str,
    /// Short human summary shown by `hookloom examples list`.
    pub summary: &'static str,
    /// External CLI programs required on `PATH` (if any).
    pub needs: &'static [&'static str],
    /// Registry entries added by `hookloom examples add <name>`.
    pub registrations: &'static [Registration],
}

const CLAUDE_ONLY: &[Harness] = &[Harness::Claude];
const CODEX_ONLY: &[Harness] = &[Harness::Codex];
const ANTIGRAVITY_ONLY: &[Harness] = &[Harness::Antigravity];
const BOTH: &[Harness] = &[Harness::Claude, Harness::Codex];
const ALL_THREE: &[Harness] = &[Harness::Claude, Harness::Codex, Harness::Antigravity];

const LOCAL_SECONDS: f64 = 10.0;
const NETWORK_SECONDS: f64 = 90.0;
const TWO_LOOKUPS_SECONDS: f64 = 15.0;
const SHUTDOWN_SECONDS: f64 = 1.5;

const EXAMPLES: &[Example] = &[
    Example {
        name: "blocked-fetch",
        summary: "After a page fetch is refused or blocked, suggest trying a browser.",
        needs: &[],
        registrations: &[
            Registration {
                event: "PostToolUse",
                harnesses: CLAUDE_ONLY,
                matcher: Some("WebFetch|Agent"),
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
            Registration {
                event: "PostToolUse",
                harnesses: BOTH,
                matcher: Some("Bash"),
                command_pattern: Some(r"\b(?:curl|wget|http|https)\b"),
                timeout: LOCAL_SECONDS,
            },
        ],
    },
    Example {
        name: "github-rate-limit",
        summary: "After gh is refused for a rate limit, point at the REST route.",
        needs: &[],
        registrations: &[Registration {
            event: "PostToolUse",
            harnesses: BOTH,
            matcher: Some("Bash"),
            command_pattern: Some(r"\bgh\b"),
            timeout: LOCAL_SECONDS,
        }],
    },
    Example {
        name: "repository-metadata",
        summary: "After a repository is created, forked, renamed or moved, ask for its description and topics.",
        needs: &[],
        registrations: &[Registration {
            event: "PostToolUse",
            harnesses: BOTH,
            matcher: Some("Bash"),
            command_pattern: Some(r"\bgh\s+(?:repo\s+(?:create|fork|rename)|api\b.*/transfer)\b"),
            timeout: LOCAL_SECONDS,
        }],
    },
    Example {
        name: "browser-close",
        summary: "At the end of a turn that left the Playwright browser open, ask for it to be closed.",
        needs: &[],
        registrations: &[Registration {
            event: "Stop",
            harnesses: CLAUDE_ONLY,
            matcher: None,
            command_pattern: None,
            timeout: LOCAL_SECONDS,
        }],
    },
    Example {
        name: "dash-guard",
        summary: "Refuse a change or published message that adds an em-dash, or a spaced double hyphen used as one.",
        needs: &[],
        registrations: &[
            Registration {
                event: "PreToolUse",
                harnesses: CLAUDE_ONLY,
                matcher: Some("Edit|Write|NotebookEdit|Bash"),
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
            Registration {
                event: "PreToolUse",
                harnesses: CODEX_ONLY,
                matcher: Some("Bash|apply_patch"),
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
        ],
    },
    Example {
        name: "dewrap",
        summary: "After an edit, join hard-wrapped Markdown paragraphs and comments into single lines. Changes your files.",
        needs: &[],
        registrations: &[
            Registration {
                event: "PostToolUse",
                harnesses: CLAUDE_ONLY,
                matcher: Some("Edit|Write"),
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
            Registration {
                event: "PostToolUse",
                harnesses: CODEX_ONLY,
                matcher: Some("apply_patch"),
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
        ],
    },
    Example {
        name: "private-reference-guard",
        summary: "Refuse to name a private GitHub repository in a public one.",
        needs: &["git", "gh"],
        registrations: &[
            Registration {
                event: "PreToolUse",
                harnesses: CLAUDE_ONLY,
                matcher: Some("Edit|Write|NotebookEdit"),
                command_pattern: None,
                timeout: NETWORK_SECONDS,
            },
            Registration {
                event: "PreToolUse",
                harnesses: BOTH,
                matcher: Some("Bash"),
                command_pattern: Some(r"\b(?:gh|git)\b"),
                timeout: NETWORK_SECONDS,
            },
        ],
    },
    Example {
        name: "issue-comment-guard",
        summary: "Refuse a comment on your own issue that nobody else has joined: edit its body instead.",
        needs: &["gh"],
        registrations: &[Registration {
            event: "PreToolUse",
            harnesses: BOTH,
            matcher: Some("Bash"),
            command_pattern: Some(r"\bgh\b"),
            timeout: NETWORK_SECONDS,
        }],
    },
    Example {
        name: "default-branch-health",
        summary: "On a prompt, warn when the default branch of the repository in use is red.",
        needs: &["git", "gh"],
        registrations: &[Registration {
            event: "UserPromptSubmit",
            harnesses: BOTH,
            matcher: None,
            command_pattern: None,
            timeout: TWO_LOOKUPS_SECONDS,
        }],
    },
    Example {
        name: "agent-session-sync",
        summary: "Synchronize native sessions bidirectionally with configured canonical agent-session peers on lifecycle boundaries.",
        needs: &[],
        registrations: &[
            Registration {
                event: "SessionStart",
                harnesses: ALL_THREE,
                matcher: None,
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
            Registration {
                event: "PostCompact",
                harnesses: BOTH,
                matcher: None,
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
            Registration {
                event: "SubagentStop",
                harnesses: BOTH,
                matcher: None,
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
            Registration {
                event: "Stop",
                harnesses: ALL_THREE,
                matcher: None,
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
            Registration {
                event: "PostInvocation",
                harnesses: ANTIGRAVITY_ONLY,
                matcher: None,
                command_pattern: None,
                timeout: LOCAL_SECONDS,
            },
            Registration {
                event: "SessionEnd",
                harnesses: BOTH,
                matcher: None,
                command_pattern: None,
                timeout: SHUTDOWN_SECONDS,
            },
        ],
    },
];

/// Every built-in example hook metadata record in declaration order.
#[must_use]
pub const fn examples() -> &'static [Example] {
    EXAMPLES
}

/// Finds a built-in example by name.
#[must_use]
pub fn find_example(name: &str) -> Option<&'static Example> {
    EXAMPLES.iter().find(|ex| ex.name == name)
}
