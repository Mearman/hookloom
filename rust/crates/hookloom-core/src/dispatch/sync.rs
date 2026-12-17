//! Built-in `agent-session-sync` lifecycle hook trigger and self-contained `_sync-worker` runner.

use crate::dispatch::payload::{Payload, string_field};
use crate::dispatch::result::HookResult;
use crate::dispatch::state::bind_canonical_session_id;
use crate::error::HookloomError;
use crate::events::Harness;
use agent_session::{CancellationToken, Engine, HookSyncTrigger, PeerTarget, SyncReport};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Built-in hook event names eligible to trigger incremental delta synchronization.
pub const SYNC_TRIGGER_EVENTS: [&str; 6] = [
    "Stop",
    "PostCompact",
    "SubagentStop",
    "PostInvocation",
    "SessionStart",
    "SessionEnd",
];

/// Returns `true` when `event` is one of [`SYNC_TRIGGER_EVENTS`].
#[must_use]
pub fn is_sync_trigger_event(event: &str) -> bool {
    SYNC_TRIGGER_EVENTS.contains(&event)
}

/// Serialized payload handed to `hookloom _sync-worker` via stdin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncWorkerPayload {
    /// Harness firing the lifecycle event.
    pub harness: Harness,
    /// Lifecycle event name.
    pub hook_event: String,
    /// Native session file or database path when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<PathBuf>,
    /// Native session/conversation identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_session_id: Option<String>,
    /// Canonical `.agent-session.json` file path if stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_path: Option<PathBuf>,
    /// Hookloom/agent-session state root directory.
    pub state_root: PathBuf,
    /// Target peers to synchronize bidirectionally.
    pub peers: Vec<PeerTarget>,
    /// Latency deadline in milliseconds.
    pub deadline_ms: u64,
}

/// Computes the deadline budget respecting Claude 1.5s / Codex 3s shutdown caps and Antigravity synchronous requirements.
#[must_use]
pub fn budget_millis(harness: Harness, event: &str) -> u64 {
    match (harness, event) {
        (Harness::Claude, "SessionEnd") => 1_200,
        (Harness::Codex, "SessionEnd" | "Interrupt") => 1_000,
        (Harness::Antigravity, _) => 1_200,
        _ => 1_200,
    }
}

/// Builds a [`SyncWorkerPayload`] from a live hook invocation payload.
#[must_use]
pub fn build_worker_payload(
    harness: Harness,
    hook_event: &str,
    payload: &Payload,
    state_root: &Path,
    canonical_path: Option<PathBuf>,
    peers: Vec<PeerTarget>,
) -> SyncWorkerPayload {
    let source_path = string_field(payload, "transcript_path").map(PathBuf::from);
    let native_session_id = string_field(payload, "session_id")
        .or_else(|| string_field(payload, "conversationId"))
        .map(str::to_owned);
    SyncWorkerPayload {
        harness,
        hook_event: hook_event.to_owned(),
        source_path,
        native_session_id,
        canonical_path,
        state_root: state_root.to_path_buf(),
        peers,
        deadline_ms: budget_millis(harness, hook_event),
    }
}

/// Spawns `exe_path _sync-worker` completely detached (`Stdio::null()`) with `worker_payload` written on stdin,
/// returning immediately so synchronous Antigravity hooks (`{}`) and tight shutdown caps never block.
pub fn spawn_detached_sync_worker(
    exe_path: &Path,
    worker_payload: &SyncWorkerPayload,
) -> Result<(), HookloomError> {
    let json = serde_json::to_string(worker_payload)
        .map_err(|err| HookloomError::InvalidPayload(format!("encode sync payload: {err}")))?;
    let mut cmd = Command::new(exe_path);
    cmd.arg("_sync-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(json.as_bytes());
    }
    Ok(())
}

/// Response returned immediately by the synchronous `agent-session-sync` trigger.
/// Antigravity receives strict empty JSON object `"{}\n"` and exit code `0`.
#[must_use]
pub fn trigger_response(harness: Harness, spawned_or_synced: bool) -> HookResult {
    if !spawned_or_synced {
        return HookResult::silent();
    }
    if harness == Harness::Antigravity {
        return HookResult {
            code: 0,
            stdout: "{}\n".to_owned(),
            stderr: String::new(),
            failed: false,
            timed_out: false,
        };
    }
    HookResult::silent()
}

/// Executes the in-process delta synchronization pass for `hookloom _sync-worker` using `agent_session::Engine`.
pub fn run_sync_worker(
    payload: &SyncWorkerPayload,
    engine: &Engine,
) -> Result<SyncReport, HookloomError> {
    let mut trigger = HookSyncTrigger::new(
        &payload.hook_event,
        payload.harness.to_agent_session_harness(),
    );
    trigger.source_path = payload.source_path.clone();
    trigger.deadline = Duration::from_millis(payload.deadline_ms.max(100));

    let cancel = CancellationToken::new();
    let report = engine.sync_hook_event(
        payload.canonical_path.as_deref(),
        None,
        &payload.peers,
        &trigger,
        &cancel,
    )?;

    if let Some(ref native_id) = payload.native_session_id {
        bind_canonical_session_id(
            &payload.state_root,
            payload.harness,
            native_id,
            &report.session_id,
        );
    }
    Ok(report)
}
