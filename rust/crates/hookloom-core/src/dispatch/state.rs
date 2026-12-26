//! Atomic JSON state persistence, SHA-256 digests, and canonical `session.id` binding.

use crate::dispatch::payload::{Payload, string_field};
use crate::events::Harness;
use crate::files::atomic_write;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const CANONICAL_BINDINGS_FILE: &str = "canonical-sessions.json";

/// Lowercase hexadecimal SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    let mut out = String::with_capacity(hash.len() * 2);
    for b in hash {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// SHA-256 hex digest matching JavaScript `digest(identity)` (`SHA-256(JSON.stringify(identity))`).
#[must_use]
pub fn digest(value: &Value) -> String {
    let encoded = serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned());
    sha256_hex(encoded.as_bytes())
}

/// Current UNIX epoch timestamp in milliseconds.
#[must_use]
pub fn now_millis() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

/// Reads a JSON object record from `path`, returning `None` on missing, unreadable, or corrupt files.
#[must_use]
pub fn read_record(path: &Path) -> Option<Map<String, Value>> {
    let text = fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Value>(&text).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// Persists `record` atomically, swallowing write errors so auxiliary state never breaks a hook.
pub fn write_record(path: &Path, record: &Map<String, Value>) {
    let Ok(serialized) = serde_json::to_string(record) else {
        return;
    };
    let _ = atomic_write(path, &serialized);
}

/// Lists `.json` files in `directory`, returning empty when missing.
#[must_use]
pub fn records(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect()
}

/// Removes `.json` state files whose modification time is older than `max_age_ms`.
pub fn remove_older_than(directory: &Path, max_age_ms: u64) {
    let now = now_millis();
    for path in records(directory) {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let mtime_ms = u64::try_from(
            modified
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
        )
        .unwrap_or(u64::MAX);
        if now.saturating_sub(mtime_ms) > max_age_ms {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Native session + optional subagent identifier from a hook payload (`session_id` or `conversationId`).
#[must_use]
pub fn session_key(payload: &Payload) -> Option<String> {
    let session = string_field(payload, "session_id")
        .or_else(|| string_field(payload, "conversationId"))
        .filter(|s| !s.is_empty())?;
    let agent = string_field(payload, "agent_id").filter(|s| !s.is_empty());
    Some(match agent {
        Some(a) => format!("{session}/{a}"),
        None => session.to_owned(),
    })
}

fn binding_key(harness: Harness, native_session_id: &str) -> String {
    format!("{}:{native_session_id}", harness.as_str())
}

fn read_bindings(state_root: &Path) -> BTreeMap<String, String> {
    let path = state_root.join(CANONICAL_BINDINGS_FILE);
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, String>>(&text).unwrap_or_default()
}

/// Persists a `(harness, native_session_id) -> canonical_session_id` binding so `repeat`, `pressure`,
/// and `drop_stalled_stop` stay aligned across harness switches.
pub fn bind_canonical_session_id(
    state_root: &Path,
    harness: Harness,
    native_session_id: &str,
    canonical_session_id: &str,
) {
    if native_session_id.is_empty() || canonical_session_id.is_empty() {
        return;
    }
    let mut map = read_bindings(state_root);
    let key = binding_key(harness, native_session_id);
    if map.get(&key).map(String::as_str) == Some(canonical_session_id) {
        return;
    }
    map.insert(key, canonical_session_id.to_owned());
    if let Ok(encoded) = serde_json::to_string(&map) {
        let _ = atomic_write(&state_root.join(CANONICAL_BINDINGS_FILE), &encoded);
    }
}

/// Resolves the canonical `agent-session` `session.id` bound to `(harness, native_session_id)`.
#[must_use]
pub fn resolve_canonical_session_id(
    state_root: &Path,
    harness: Harness,
    native_session_id: &str,
) -> Option<String> {
    read_bindings(state_root)
        .get(&binding_key(harness, native_session_id))
        .cloned()
}

/// The key of the whole session, shared by its subagents: canonical `session.id` when bound or declared, else the native id.
#[must_use]
pub fn root_session_key(state_root: &Path, harness: Harness, payload: &Payload) -> Option<String> {
    let native = string_field(payload, "session_id")
        .or_else(|| string_field(payload, "conversationId"))
        .filter(|s| !s.is_empty())?;
    Some(
        string_field(payload, "agent_session_id")
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| resolve_canonical_session_id(state_root, harness, native))
            .unwrap_or_else(|| native.to_owned()),
    )
}

/// Returns a unified state key rooted at canonical `agent-session` `session.id` when bound
/// (or declared via `agent_session_id`), falling back to native `session_key`.
#[must_use]
pub fn canonical_session_key(
    state_root: &Path,
    harness: Harness,
    payload: &Payload,
) -> Option<String> {
    let root = root_session_key(state_root, harness, payload)?;
    let agent = string_field(payload, "agent_id").filter(|s| !s.is_empty());
    Some(match agent {
        Some(a) => format!("{root}/{a}"),
        None => root,
    })
}
