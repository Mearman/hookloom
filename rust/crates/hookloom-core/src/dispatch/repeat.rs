//! Repeat output suppression and stalled Stop-block detection keyed by canonical `session.id`.

use crate::dispatch::combine::Response;
use crate::dispatch::payload::{Payload, string_field};
use crate::dispatch::prompt_text::without_harness_messages;
use crate::dispatch::result::{BLOCKING_CODE, HookResult};
use crate::dispatch::state::{
    canonical_session_key, digest, now_millis, read_record, remove_older_than, root_session_key,
    write_record,
};
use crate::dispatch::transcript::latest_tool_call_id;
use crate::events::Harness;
use crate::registry::schema::Handler;
use agent_session::Engine;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

const MILLISECONDS_PER_SECOND: f64 = 1000.0;
const RECORD_MAX_AGE_MS: u64 = 172_800_000;

static DIGITS_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\d+(?:[.,:]\d+)*").ok());

/// Context passed into [`suppress_repeat`] and [`suppress_repeat_at`].
#[derive(Debug, Clone)]
pub struct RepeatContext<'a> {
    /// Directory storing repeat-suppression records.
    pub directory: &'a Path,
    /// State root used to resolve canonical `session.id` bindings across harnesses.
    pub state_root: &'a Path,
    /// Originating harness.
    pub harness: Harness,
    /// Lifecycle event name.
    pub event: &'a str,
    /// Hook input payload.
    pub payload: &'a Payload,
}

fn save(directory: &Path, path: &Path, record: &Map<String, Value>) {
    let fresh = !path.exists();
    write_record(path, record);
    if fresh {
        remove_older_than(directory, RECORD_MAX_AGE_MS);
    }
}

fn carries_decision(text: &str) -> bool {
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    let inner = obj.get("hookSpecificOutput").and_then(Value::as_object);
    let termination = obj.get("terminationBehavior").and_then(Value::as_str);
    obj.contains_key("decision")
        || obj.get("continue").and_then(Value::as_bool) == Some(false)
        || matches!(termination, Some("terminate" | "force_continue"))
        || inner.is_some_and(|i| i.contains_key("permissionDecision") || i.contains_key("decision"))
}

/// Drops a successful handler's advisory stdout when identical output already ran within `repeat.window_seconds`.
#[must_use]
pub fn suppress_repeat(
    handler: &Handler,
    context: &RepeatContext<'_>,
    result: HookResult,
) -> HookResult {
    suppress_repeat_at(handler, context, result, now_millis())
}

/// Deterministic clock variant of [`suppress_repeat`] for testing time windows.
#[must_use]
pub fn suppress_repeat_at(
    handler: &Handler,
    context: &RepeatContext<'_>,
    result: HookResult,
    now_ms: u64,
) -> HookResult {
    let Some(ref repeat) = handler.common().repeat else {
        return result;
    };
    let Some(session) = canonical_session_key(context.state_root, context.harness, context.payload)
    else {
        return result;
    };
    if result.code != 0 || result.stdout.trim().is_empty() || carries_decision(&result.stdout) {
        return result;
    }
    let text = if repeat.ignore_digits == Some(true) {
        DIGITS_RE.as_ref().map_or_else(
            || result.stdout.clone(),
            |re| re.replace_all(&result.stdout, "#").into_owned(),
        )
    } else {
        result.stdout.clone()
    };
    let target = match handler {
        Handler::Command(cmd) => json!([cmd.command, cmd.args]),
        Handler::Http(http) => json!([http.url]),
    };
    let key_id = json!(["repeat", context.event, target, session]);
    let legacy_key_id = json!([
        "repeat",
        context.harness.as_str(),
        context.event,
        target,
        session
    ]);
    let path = context.directory.join(format!("{}.json", digest(&key_id)));
    let legacy_path = context
        .directory
        .join(format!("{}.json", digest(&legacy_key_id)));
    let previous = read_record(&path).or_else(|| read_record(&legacy_path));
    let hash = digest(&Value::String(text));
    let window_ms = repeat.window_seconds * MILLISECONDS_PER_SECOND;
    if let Some(prev) = previous
        && prev.get("digest").and_then(Value::as_str) == Some(hash.as_str())
        && let Some(emitted) = prev.get("at").and_then(Value::as_f64)
        && ((now_ms as f64) - emitted) < window_ms
    {
        return HookResult::silent();
    }
    let mut rec = Map::new();
    rec.insert("digest".to_owned(), Value::String(hash));
    rec.insert("at".to_owned(), json!(now_ms));
    save(context.directory, &path, &rec);
    result
}

/// Records `error` as the registry error last reported to the payload's session and answers whether it already was. A payload naming no session is never remembered.
#[must_use]
pub fn registry_error_already_reported(
    directory: &Path,
    state_root: &Path,
    harness: Harness,
    payload: &Payload,
    error: &str,
) -> bool {
    let Some(session) = root_session_key(state_root, harness, payload) else {
        return false;
    };
    let path = directory.join(format!(
        "{}.json",
        digest(&json!(["registry-error", session]))
    ));
    let hash = digest(&Value::String(error.to_owned()));
    let previous = read_record(&path);
    if previous
        .as_ref()
        .and_then(|record| record.get("digest"))
        .and_then(Value::as_str)
        == Some(hash.as_str())
    {
        return true;
    }
    let mut record = Map::new();
    record.insert("digest".to_owned(), Value::String(hash));
    save(directory, &path, &record);
    false
}

fn stop_path(directory: &Path, session: &str) -> std::path::PathBuf {
    directory.join(format!("{}.json", digest(&json!(["stop", session]))))
}

/// Clears stored stalled-Stop memory when a human user starts a new turn.
pub fn note_prompt(
    directory: &Path,
    state_root: &Path,
    harness: Harness,
    event: &str,
    payload: &Payload,
) {
    let Some(session) = canonical_session_key(state_root, harness, payload) else {
        return;
    };
    let is_antigravity_prompt =
        event == "PreInvocation" && payload.get("invocationNum").and_then(Value::as_u64) == Some(0);
    if event != "UserPromptSubmit" && !is_antigravity_prompt {
        return;
    }
    let prompt = if is_antigravity_prompt {
        string_field(payload, "lastUserInput")
    } else {
        string_field(payload, "prompt")
    };
    let Some(text) = prompt else {
        return;
    };
    if without_harness_messages(text).is_empty() {
        return;
    }
    let _ = fs::remove_file(stop_path(directory, &session));
}

fn block_reason(response: &Response) -> Option<String> {
    if response.code == BLOCKING_CODE {
        return Some(response.stderr.trim().to_owned());
    }
    let Value::Object(obj) = serde_json::from_str::<Value>(&response.stdout).ok()? else {
        return None;
    };
    if obj.get("decision").and_then(Value::as_str) != Some("block") {
        return None;
    }
    Some(
        obj.get("reason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    )
}

/// Drops a Stop/SubagentStop block identical to the prior one when no new tool call ran in between.
#[must_use]
pub fn drop_stalled_stop(
    directory: &Path,
    state_root: &Path,
    harness: Harness,
    event: &str,
    payload: &Payload,
    response: Response,
    engine: Option<&Engine>,
) -> Response {
    let Some(session) = canonical_session_key(state_root, harness, payload) else {
        return response;
    };
    if string_field(payload, "hookEventName").is_some() || !matches!(event, "Stop" | "SubagentStop")
    {
        return response;
    }
    let Some(reason) = block_reason(&response) else {
        return response;
    };
    let tool_call = if let Some(transcript) = string_field(payload, "transcript_path") {
        let Ok(call) = latest_tool_call_id(harness, Path::new(transcript), engine) else {
            return response;
        };
        call
    } else {
        None
    };
    let path = stop_path(directory, &session);
    let previous = read_record(&path);
    let hash = digest(&Value::String(reason));
    if let Some(prev) = previous
        && prev.get("digest").and_then(Value::as_str) == Some(hash.as_str())
        && prev.get("tool_id").and_then(Value::as_str) == tool_call.as_deref()
    {
        return Response {
            code: 0,
            stdout: String::new(),
            stderr: String::new(),
        };
    }
    let mut rec = Map::new();
    rec.insert("digest".to_owned(), Value::String(hash));
    rec.insert(
        "tool_id".to_owned(),
        match tool_call {
            Some(id) => Value::String(id),
            None => Value::Null,
        },
    );
    save(directory, &path, &rec);
    response
}
