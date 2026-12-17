//! Typed structures matching `schemas/x-hookloom.agent-session-ext.json`.

use crate::events::Harness;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Custom `agent-session` `CustomEntry` type identifier for `x-hookloom`.
pub const X_HOOKLOOM_CUSTOM_TYPE: &str = "x-hookloom.event.v1";

/// Extension harness namespace key under `agent-session` `harness_state`.
pub const X_HOOKLOOM_HARNESS_ID: &str = "x-hookloom";

/// Recorded dispatcher verdict attached to `x-hookloom.event.v1` custom entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookloomDecision {
    /// Allowed without modification.
    Allow,
    /// Explicitly denied.
    Deny,
    /// Blocked (exit 2 or `decision: "block"`).
    Block,
    /// Forced continuation.
    Continue,
    /// No decision / silent output.
    Silent,
}

/// Hook handler kind recorded in `x-hookloom.event.v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookloomHandlerType {
    /// Command process handler.
    Command,
    /// HTTP webhook handler.
    Http,
}

/// Schema-validated payload emitted under `CustomEntry { custom_type: "x-hookloom.event.v1", data }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookloomEventRecord {
    /// Invoking harness (`claude`, `codex`, `antigravity`).
    pub harness: Harness,
    /// Lifecycle event name.
    pub event: String,
    /// Executed handler kind.
    pub handler_type: HookloomHandlerType,
    /// Combined decision verdict.
    pub decision: HookloomDecision,
    /// Optional wall-clock execution duration in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// True when handler output was suppressed by its repeat window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppressed_repeat: Option<bool>,
    /// True when a repeated stalled Stop block was dropped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped_stalled_stop: Option<bool>,
    /// True when incremental delta synchronization was triggered/handed off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_dispatched: Option<bool>,
}

/// Per-handler repeat window entry stored inside [`HookloomHarnessState`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepeatWindowEntry {
    /// SHA-256 hex digest of last emitted text.
    pub digest: String,
    /// Epoch milliseconds when the output was emitted.
    pub at: f64,
}

/// Schema-validated `harness_state["x-hookloom"]` payload carried across harness transitions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookloomHarnessState {
    /// Canonical `agent-session` `session.id` unifying `repeat`, `pressure`, and stalled-stop state.
    pub canonical_session_id: String,
    /// Recorded repeat suppression windows keyed by handler/event digest.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub repeat_windows: BTreeMap<String, RepeatWindowEntry>,
    /// Optional pressure notice counters keyed by hook identifier.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pressure_counters: BTreeMap<String, u64>,
    /// Whether stalled-stop dropping is enabled for this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_stalled_stop: Option<bool>,
    /// Hash of the most recent Stop block reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_stop_block_hash: Option<String>,
    /// Tool call identifier associated with the most recent Stop block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tool_call_id: Option<String>,
    /// Monotonic cursor epoch for hook-triggered delta sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_cursor_epoch: Option<u64>,
}
