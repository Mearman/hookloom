//! Shared helper utilities and entrypoint runner for built-in `hookloom` example hooks.

use hookloom_core::dispatch::payload::{Payload, string_field, tool_input};
use hookloom_core::dispatch::shell::split_command;
use serde_json::{Value, json};

/// Response payload emitted by a built-in example hook (`None` stays silent).
pub type Answer = Option<Value>;

/// Constructs a structured `additionalContext` response for `event`.
#[must_use]
pub fn context(event: &str, additional_context: &str) -> Answer {
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": additional_context,
        }
    }))
}

/// Constructs a `PreToolUse` permission denial instructing the agent why the call was blocked.
#[must_use]
pub fn deny(reason: &str) -> Answer {
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
}

/// Returns the command string of a tool call (`tool_input.command` / `toolCall.args.command`).
#[must_use]
pub fn shell_command(input: &Payload) -> Option<&str> {
    tool_input(input).get("command").and_then(Value::as_str)
}

/// Splits `command` into per-simple-command argv word lists (empty when unparseable).
#[must_use]
pub fn command_words(command: &str) -> Vec<Vec<String>> {
    split_command(command).map_or_else(Vec::new, |s| s.words)
}

/// Extracts textual tool response output whether serialized as string or structured JSON.
#[must_use]
pub fn tool_output(input: &Payload) -> String {
    match input.get("tool_response") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// Extracts tool name from Claude/Codex (`tool_name`) or Antigravity (`toolCall.name`).
#[must_use]
pub fn tool_name(input: &Payload) -> Option<&str> {
    string_field(input, "tool_name").or_else(|| {
        input
            .get("toolCall")
            .and_then(Value::as_object)
            .and_then(|c| c.get("name"))
            .and_then(Value::as_str)
    })
}
