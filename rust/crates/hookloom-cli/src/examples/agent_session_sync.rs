//! Built-in `agent-session-sync` hook spawning detached `hookloom _sync-worker` within strict harness deadlines.

use crate::examples::hook::Answer;
use agent_session::{HarnessName, PeerTarget};
use hookloom_core::dispatch::payload::{Payload, event_name};
use hookloom_core::dispatch::sync::{
    build_worker_payload, is_sync_trigger_event, spawn_detached_sync_worker, trigger_response,
};
use hookloom_core::error::HookloomError;
use hookloom_core::events::Harness;
use hookloom_core::paths::{EnvMap, cache_directory};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct EnvPeerSpec {
    harness: HarnessName,
    path: PathBuf,
}

fn parse_env_peers(env: &EnvMap) -> Vec<PeerTarget> {
    let Some(raw) = env
        .get("HOOKLOOM_SYNC_PEERS")
        .filter(|s| !s.trim().is_empty())
    else {
        return Vec::new();
    };
    let Ok(specs) = serde_json::from_str::<Vec<EnvPeerSpec>>(raw) else {
        return Vec::new();
    };
    specs
        .into_iter()
        .map(|s| PeerTarget::new(s.harness, s.path))
        .collect()
}

/// Evaluates `agent-session-sync`: spawns detached `hookloom _sync-worker` when sync peers are
/// configured and answers synchronously within strict Claude/Codex/Antigravity shutdown bounds.
pub fn run(harness: Harness, input: &Payload, env: &EnvMap) -> Result<Answer, HookloomError> {
    let Some(hook_event) = event_name(harness, input) else {
        return Ok(None);
    };
    if !is_sync_trigger_event(hook_event) {
        return Ok(None);
    }

    let state_root = env
        .get("HOOKLOOM_STATE_ROOT")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_directory(env));
    let canonical_path = env
        .get("HOOKLOOM_CANONICAL_SESSION_PATH")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let peers = parse_env_peers(env);

    if !peers.is_empty() || canonical_path.is_some() {
        let worker_payload = build_worker_payload(
            harness,
            hook_event,
            input,
            &state_root,
            canonical_path,
            peers,
        );
        if let Ok(exe) = std::env::current_exe() {
            let _ = spawn_detached_sync_worker(&exe, &worker_payload);
        }
    }

    let res = trigger_response(harness, true);
    if res.stdout.trim() == "{}" {
        Ok(Some(json!({})))
    } else if res.stdout.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(Value::String(res.stdout)))
    }
}
