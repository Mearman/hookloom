//! Hook input payload helpers handling Claude/Codex snake_case and Antigravity camelCase contracts.

use crate::error::HookloomError;
use crate::events::Harness;
use serde_json::{Map, Value};

/// Borrowed JSON object payload passed to a hook dispatcher on stdin.
pub type Payload = Map<String, Value>;

/// Parses raw stdin JSON and ensures the root value is a JSON object.
pub fn parse_payload(text: &str) -> Result<Payload, HookloomError> {
    let val: Value = serde_json::from_str(text).map_err(|err| {
        HookloomError::InvalidPayload(format!("hook input is not valid JSON: {err}"))
    })?;
    match val {
        Value::Object(map) => Ok(map),
        _ => Err(HookloomError::InvalidPayload(
            "hook input must be a JSON object".to_owned(),
        )),
    }
}

/// Top-level string field if present and a JSON string.
#[must_use]
pub fn string_field<'a>(payload: &'a Payload, name: &str) -> Option<&'a str> {
    payload.get(name).and_then(Value::as_str)
}

/// Lifecycle event name (`hookEventName` for Antigravity, `hook_event_name` elsewhere).
#[must_use]
pub fn event_name(harness: Harness, payload: &Payload) -> Option<&str> {
    let key = if harness == Harness::Antigravity {
        "hookEventName"
    } else {
        "hook_event_name"
    };
    string_field(payload, key)
}

/// Walks a dot-separated field path and returns the leaf string if present.
#[must_use]
pub fn nested_string_field<'a>(payload: &'a Payload, path: &str) -> Option<&'a str> {
    let mut current_obj = payload;
    let mut segments = path.split('.').peekable();
    while let Some(seg) = segments.next() {
        let val = current_obj.get(seg)?;
        if segments.peek().is_none() {
            return val.as_str();
        }
        current_obj = val.as_object()?;
    }
    None
}

/// Tool call arguments object (`tool_input` for Claude/Codex, or `toolCall.args` for Antigravity).
#[must_use]
pub fn tool_input(payload: &Payload) -> &Payload {
    static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);
    if let Some(input) = payload.get("tool_input").and_then(Value::as_object) {
        return input;
    }
    payload
        .get("toolCall")
        .and_then(Value::as_object)
        .and_then(|call| call.get("args"))
        .and_then(Value::as_object)
        .unwrap_or(&EMPTY)
}

/// Reads a named field from top-level payload or `tool_input` / `toolCall.args`, stringified cleanly.
#[must_use]
pub fn named_field(payload: &Payload, name: &str) -> String {
    let value = payload.get(name).or_else(|| tool_input(payload).get(name));
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}
