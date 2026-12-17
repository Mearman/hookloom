//! Unified cross-harness transcript queries powered by `agent_session::Engine`.

use crate::dispatch::payload::string_field;
use crate::dispatch::prompt_text::without_harness_messages;
use crate::error::HookloomError;
use crate::events::Harness;
use agent_session::{Engine, TranscriptQueryResult};
use serde_json::{Map, Value};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const TRANSCRIPT_TAIL_BYTES: usize = 400_000;
const FEEDBACK_PREFIX: &str = "Stop hook feedback:";

fn fallback_tail_string(path: &Path, max_bytes: usize) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let size = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
    let len = size.min(max_bytes);
    let start = u64::try_from(size.saturating_sub(len)).unwrap_or(0);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn claude_record_text(record: &Map<String, Value>) -> String {
    if record.get("type").and_then(Value::as_str) != Some("user") {
        return String::new();
    }
    let Some(content) = record
        .get("message")
        .and_then(Value::as_object)
        .and_then(|m| m.get("content"))
    else {
        return String::new();
    };
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_object)
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Extracts genuine human user text from a raw Claude transcript record (returning empty for tool
/// results, meta/compaction wrappers, and non-human agent messages).
#[must_use]
pub fn user_request_from_record(record: &Map<String, Value>) -> String {
    let from_other_agent = record
        .get("origin")
        .and_then(Value::as_object)
        .and_then(|o| o.get("kind"))
        .and_then(Value::as_str)
        .is_some_and(|k| k != "human");
    let is_meta = record.get("isMeta").and_then(Value::as_bool) == Some(true);
    let is_compact = record.get("isCompactSummary").and_then(Value::as_bool) == Some(true);
    let has_tool_result = record
        .get("message")
        .and_then(Value::as_object)
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .is_some_and(|blocks| {
            blocks
                .iter()
                .filter_map(Value::as_object)
                .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
        });
    if is_meta || is_compact || from_other_agent || has_tool_result {
        return String::new();
    }
    without_harness_messages(&claude_record_text(record))
}

/// Extracts Stop-hook blocking feedback from a raw Claude user record if present.
#[must_use]
pub fn stop_hook_feedback_from_record(record: &Map<String, Value>) -> String {
    let text = claude_record_text(record);
    if text.starts_with(FEEDBACK_PREFIX) {
        text
    } else {
        String::new()
    }
}

/// Queries any supported harness native transcript (`claude`, `codex`, `antigravity`) through `agent_session::Engine`.
pub fn query_native_transcript(
    harness: Harness,
    path: &Path,
    engine: Option<&Engine>,
) -> Result<TranscriptQueryResult, HookloomError> {
    let owned_engine;
    let eng = match engine {
        Some(e) => e,
        None => {
            owned_engine = Engine::new();
            &owned_engine
        }
    };
    let decoded = eng.read_native_path(&harness.to_agent_session_harness(), path)?;
    Ok(eng.query_transcript(&decoded.session, None)?)
}

/// Returns the tool call identifier of the most recent tool invocation in `path`, or `None` when none exists.
/// Uses unified `agent_session::Engine` across `claude`, `codex`, and `antigravity`, with a resilient
/// backward JSONL tail fallback for stripped/synthetic test fixtures lacking full session headers.
pub fn latest_tool_call_id(
    harness: Harness,
    path: &Path,
    engine: Option<&Engine>,
) -> Result<Option<String>, HookloomError> {
    if !path.exists() {
        return Err(HookloomError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("transcript not found: {}", path.display()),
        )));
    }
    match query_native_transcript(harness, path, engine) {
        Ok(query) => {
            if let Some(latest) = query.latest_tool_call {
                return Ok(Some(latest.call_id.unwrap_or(latest.entry_id)));
            }
            if harness != Harness::Claude {
                return Ok(None);
            }
        }
        Err(err) => {
            if harness != Harness::Claude {
                return Err(err);
            }
        }
    }
    // Tail fallback for minimal synthetic single-record Claude assistant fragments.
    let tail = fallback_tail_string(path, TRANSCRIPT_TAIL_BYTES)?;
    for line in tail.split('\n').rev() {
        let Ok(Value::Object(record)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if string_field(&record, "type") != Some("assistant") {
            continue;
        }
        let Some(blocks) = record
            .get("message")
            .and_then(Value::as_object)
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for block in blocks.iter().rev() {
            let Some(b) = block.as_object() else {
                continue;
            };
            if b.get("type").and_then(Value::as_str) == Some("tool_use")
                && let Some(id_val) = b.get("id")
            {
                let id_str = match id_val {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                return Ok(Some(id_str));
            }
        }
    }
    Ok(None)
}

/// Returns ordered tool names invoked since the latest human user turn (or `feedback_marker`),
/// unifying cross-harness `Engine::query_transcript` with Claude backward scan fidelity for `browser-close`.
pub fn tools_this_turn(
    harness: Harness,
    path: &Path,
    feedback_marker: Option<&str>,
    engine: Option<&Engine>,
) -> Vec<String> {
    if harness == Harness::Claude
        && let Ok(text) = fs_read_to_end_lossy(path)
    {
        let mut newest_first: Vec<Vec<String>> = Vec::new();
        for line in text.split('\n').rev() {
            let Ok(Value::Object(record)) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let is_stop_feedback = feedback_marker
                .is_some_and(|marker| stop_hook_feedback_from_record(&record).contains(marker));
            if !user_request_from_record(&record).is_empty() || is_stop_feedback {
                break;
            }
            if record.get("type").and_then(Value::as_str) == Some("assistant")
                && let Some(blocks) = record
                    .get("message")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
            {
                let tools: Vec<String> = blocks
                    .iter()
                    .filter_map(Value::as_object)
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
                    .filter_map(|b| b.get("name").and_then(Value::as_str).map(str::to_owned))
                    .collect();
                newest_first.push(tools);
            }
        }
        if !newest_first.is_empty() || path.exists() {
            // Check if Engine yields richer turn tools when no Claude-specific user/assistant text matched.
            let collected: Vec<String> = newest_first.into_iter().rev().flatten().collect();
            if !collected.is_empty() {
                return collected;
            }
        }
    }
    if let Ok(query) = query_native_transcript(harness, path, engine) {
        return query
            .tools_this_turn
            .into_iter()
            .map(|t| t.tool_name)
            .collect();
    }
    Vec::new()
}

fn fs_read_to_end_lossy(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
