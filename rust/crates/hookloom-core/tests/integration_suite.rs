//! End-to-end integration tests for `hookloom-core` native dispatcher, caching, repeat suppression,
//! cross-harness transcripts, canonical session continuity, `x-hookloom` schema validation, and sync worker.

#![cfg(feature = "native")]

use agent_session::{
    AdapterWriteOptions, BuiltinHarness, Engine, HarnessName, PeerTarget, PortableEngine,
    SchemaValidateOptions,
};
use core::fmt::Debug;
use hookloom_core::dispatch::combine::Response;
use hookloom_core::dispatch::ext_state::{
    HookloomDecision, HookloomEventRecord, HookloomHandlerType, HookloomHarnessState,
    RepeatWindowEntry, X_HOOKLOOM_CUSTOM_TYPE, X_HOOKLOOM_HARNESS_ID,
};
use hookloom_core::dispatch::payload::parse_payload;
use hookloom_core::dispatch::repeat::{
    RepeatContext, drop_stalled_stop, note_prompt, suppress_repeat_at,
};
use hookloom_core::dispatch::result::{BLOCKING_CODE, HookResult};
use hookloom_core::dispatch::run::dispatch_with;
use hookloom_core::dispatch::state::{bind_canonical_session_id, resolve_canonical_session_id};
use hookloom_core::dispatch::sync::{
    SYNC_TRIGGER_EVENTS, SyncWorkerPayload, budget_millis, build_worker_payload,
    is_sync_trigger_event, run_sync_worker, trigger_response,
};
use hookloom_core::dispatch::transcript::{
    latest_tool_call_id, query_native_transcript, tools_this_turn,
};
use hookloom_core::paths::EnvMap;
use hookloom_core::registry::load::load_registry;
use hookloom_core::registry::schema::{CommandHandler, CommonHandlerFields, Handler, RepeatConfig};
use hookloom_core::{Harness, dispatch};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn std::error::Error>>;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

const X_HOOKLOOM_EXT_JSON: &str =
    include_str!("../../../../schemas/x-hookloom.agent-session-ext.json");

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hookloom-core-it-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn check(cond: bool, msg: &str) -> TestResult {
    if cond {
        Ok(())
    } else {
        Err(msg.to_owned().into())
    }
}

fn check_eq<T: PartialEq + Debug>(actual: &T, expected: &T, ctx: &str) -> TestResult {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{ctx}: expected {expected:?}, got {actual:?}").into())
    }
}

fn sample_canonical_session_json(native_id: &str, call_id: &str) -> String {
    json!({
        "spec_version": "1.0.0",
        "session": {
            "id": format!("as-codex-{native_id}"),
            "title": "Hookloom Cross-Harness Test",
            "created_at": "2026-10-13T18:30:00Z",
            "updated_at": "2026-10-13T18:32:00Z",
            "workspace": {
                "cwd": "/tmp/hookloom-work",
                "roots": ["/tmp/hookloom-work"],
                "sandboxes": []
            },
            "origin": {
                "harness": "codex",
                "harness_version": "0.171.0",
                "schema_version": "rollout-v1",
                "surface": "cli",
                "native_session_id": native_id
            },
            "active_state": {
                "active_stream_id": "main",
                "active_leaf_id": "ent-2",
                "model": { "provider": "openai", "model_id": "gpt-5.4" },
                "status": "idle"
            },
            "usage_totals": {
                "input_tokens": 100,
                "output_tokens": 50,
                "total_tokens": 150
            }
        },
        "streams": [
            {
                "id": "main",
                "kind": "main",
                "depth": 0,
                "active_leaf_id": "ent-2",
                "model": { "provider": "openai", "model_id": "gpt-5.4" }
            }
        ],
        "entries": [
            {
                "id": "ent-0",
                "stream_id": "main",
                "seq": 0,
                "parent_id": null,
                "timestamp": "2026-10-13T18:30:00Z",
                "kind": "user_message",
                "source": "human",
                "delivery": "immediate",
                "content": [{ "type": "text", "text": "Run cargo test now" }],
                "origin": { "harness": "codex", "native_id": "ent-0", "native_type": "response_item" }
            },
            {
                "id": "ent-1",
                "stream_id": "main",
                "seq": 1,
                "parent_id": "ent-0",
                "timestamp": "2026-10-13T18:30:05Z",
                "kind": "assistant_message",
                "message_id": "msg-1",
                "model": { "provider": "openai", "model_id": "gpt-5.4" },
                "stop_reason": "tool_calls",
                "content": [
                    {
                        "type": "tool_call",
                        "call_id": call_id,
                        "name": "Read",
                        "canonical_tool": "read_file",
                        "arguments": { "file_path": "Cargo.toml" }
                    }
                ],
                "origin": { "harness": "codex", "native_id": "ent-1", "native_type": "response_item" }
            },
            {
                "id": "ent-2",
                "stream_id": "main",
                "seq": 2,
                "parent_id": "ent-1",
                "timestamp": "2026-10-13T18:30:07Z",
                "kind": "tool_execution",
                "call_id": call_id,
                "tool_name": "Read",
                "canonical_tool": "read_file",
                "source_assistant_entry_id": "ent-1",
                "status": "completed",
                "is_error": false,
                "content": [{ "type": "text", "text": "[package]\nname = \"demo\"" }],
                "origin": { "harness": "codex", "native_id": "ent-2", "native_type": "response_item" }
            }
        ]
    })
    .to_string()
}

#[test]
fn repeat_suppression_window_digits_and_stalled_stop() -> TestResult {
    let tmp = TempDir::new("repeat")?;
    let state_root = tmp.path.join("state");
    let repeat_dir = state_root.join("repeat");

    let handler = Handler::Command(CommandHandler {
        command: "lint-nudge".to_owned(),
        args: None,
        command_windows: None,
        shell: None,
        async_mode: None,
        async_rewake: None,
        additional_context_limit: None,
        common: CommonHandlerFields {
            repeat: Some(RepeatConfig {
                window_seconds: 60.0,
                ignore_digits: Some(true),
            }),
            ..CommonHandlerFields::default()
        },
    });
    let payload = parse_payload(r#"{"session_id":"sess-repeat-1","tool_name":"Bash"}"#)?;
    let ctx = RepeatContext {
        directory: &repeat_dir,
        state_root: &state_root,
        harness: Harness::Claude,
        event: "PostToolUse",
        payload: &payload,
    };

    let first = suppress_repeat_at(
        &handler,
        &ctx,
        HookResult {
            stdout: "found 3 lint issues\n".to_owned(),
            ..HookResult::silent()
        },
        1_000_000,
    );
    check_eq(
        &first.stdout,
        &"found 3 lint issues\n".to_owned(),
        "first emission passes",
    )?;

    let inside_digits = suppress_repeat_at(
        &handler,
        &ctx,
        HookResult {
            stdout: "found 99 lint issues\n".to_owned(),
            ..HookResult::silent()
        },
        1_010_000,
    );
    check(
        inside_digits.stdout.is_empty(),
        "digit-normalized repeat inside 60s window is suppressed",
    )?;

    // Decision-carrying outputs are never suppressed even within window
    let decision = suppress_repeat_at(
        &handler,
        &ctx,
        HookResult {
            stdout: r#"{"hookSpecificOutput":{"permissionDecision":"deny"}}"#.to_owned(),
            ..HookResult::silent()
        },
        1_015_000,
    );
    check(
        !decision.stdout.is_empty(),
        "decision payload never suppressed",
    )?;

    let after_window = suppress_repeat_at(
        &handler,
        &ctx,
        HookResult {
            stdout: "found 42 lint issues\n".to_owned(),
            ..HookResult::silent()
        },
        1_070_000,
    );
    check_eq(
        &after_window.stdout,
        &"found 42 lint issues\n".to_owned(),
        "emission passes after window expiry",
    )?;

    // Stalled stop detection + note_prompt
    let transcript = tmp.path.join("claude-stalled.jsonl");
    fs::write(
        &transcript,
        concat!(
            r#"{"type":"user","message":{"role":"user","content":"Check tests"}}"#,
            "\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"tu_1","name":"Bash","input":{"command":"cargo test"}}]}}"#,
            "\n"
        ),
    )?;
    let stop_payload = parse_payload(
        &json!({
            "session_id": "sess-repeat-1",
            "transcript_path": transcript.to_string_lossy()
        })
        .to_string(),
    )?;
    let engine = Engine::builder().state_root(&state_root).build();

    let block_resp = Response {
        code: BLOCKING_CODE,
        stdout: String::new(),
        stderr: "tests failing\n".to_owned(),
    };
    let s1 = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "Stop",
        &stop_payload,
        block_resp.clone(),
        Some(&engine),
    );
    check_eq(&s1.code, &BLOCKING_CODE, "first Stop block passes")?;

    let s2 = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "Stop",
        &stop_payload,
        block_resp.clone(),
        Some(&engine),
    );
    check_eq(&s2.code, &0, "identical stalled Stop block is dropped")?;

    // Harness wrapper message must NOT clear stalled-Stop memory
    let harness_prompt = parse_payload(
        r#"{"session_id":"sess-repeat-1","prompt":"<task-notification>bg finished</task-notification>"}"#,
    )?;
    note_prompt(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "UserPromptSubmit",
        &harness_prompt,
    );
    let s3 = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "Stop",
        &stop_payload,
        block_resp.clone(),
        Some(&engine),
    );
    check_eq(&s3.code, &0, "harness notification keeps Stop memory")?;

    // Genuine human prompt clears Stop memory
    let human_prompt =
        parse_payload(r#"{"session_id":"sess-repeat-1","prompt":"please inspect failure"}"#)?;
    note_prompt(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "UserPromptSubmit",
        &human_prompt,
    );
    let s4 = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "Stop",
        &stop_payload,
        block_resp.clone(),
        Some(&engine),
    );
    check_eq(&s4.code, &BLOCKING_CODE, "human prompt resets Stop memory")?;

    // JSON block + new tool_use unlocks another block
    let json_block = Response {
        code: 0,
        stdout: r#"{"decision":"block","reason":"lint still fails"}"#.to_owned(),
        stderr: String::new(),
    };
    let s5 = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "Stop",
        &stop_payload,
        json_block.clone(),
        Some(&engine),
    );
    check(!s5.stdout.is_empty(), "distinct JSON Stop block passes")?;

    let mut f = fs::OpenOptions::new().append(true).open(&transcript)?;
    writeln!(
        f,
        r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"tool_use","id":"tu_2","name":"Read","input":{{"file_path":"a.rs"}}}}]}}}}"#
    )?;
    let s6 = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "Stop",
        &stop_payload,
        json_block,
        Some(&engine),
    );
    check(
        !s6.stdout.is_empty(),
        "new tool_use permits re-blocking with same reason",
    )?;
    Ok(())
}

#[test]
fn dispatch_missing_registry_memo_timeout_async_webhook_and_cache() -> TestResult {
    let tmp = TempDir::new("dispatch")?;
    let xdg_cfg = tmp.path.join("xdg-cfg");
    let cache_dir = tmp.path.join("cache");
    let pkg_root = tmp.path.join("pkg-root");
    let watch_root = tmp.path.join("watch");
    let leaf_cwd = watch_root.join("sub/leaf");
    fs::create_dir_all(&xdg_cfg)?;
    fs::create_dir_all(&cache_dir)?;
    fs::create_dir_all(&pkg_root)?;
    fs::create_dir_all(&leaf_cwd)?;

    let mut base_env = EnvMap::new();
    base_env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    base_env.insert("HOME".to_owned(), tmp.path.to_string_lossy().into_owned());
    base_env.insert(
        "XDG_CONFIG_HOME".to_owned(),
        xdg_cfg.to_string_lossy().into_owned(),
    );
    base_env.insert(
        "HOOKLOOM_CACHE_DIR".to_owned(),
        cache_dir.to_string_lossy().into_owned(),
    );

    // Unset HOOKLOOM_REGISTRY without default file -> silent 0
    let silent = dispatch(
        Harness::Claude,
        r#"{"hook_event_name":"Stop","session_id":"s0"}"#,
        &base_env,
    )?;
    check_eq(
        &silent.code,
        &0,
        "missing default registry returns silent 0",
    )?;
    check(
        silent.stdout.is_empty(),
        "missing default registry returns empty stdout",
    )?;

    // Explicit HOOKLOOM_REGISTRY pointing at missing file -> error
    let mut explicit_env = base_env.clone();
    explicit_env.insert(
        "HOOKLOOM_REGISTRY".to_owned(),
        tmp.path.join("missing.json").to_string_lossy().into_owned(),
    );
    check(
        dispatch(
            Harness::Claude,
            r#"{"hook_event_name":"Stop","session_id":"s0"}"#,
            &explicit_env,
        )
        .is_err(),
        "explicit missing HOOKLOOM_REGISTRY fails",
    )?;

    // Registry memoization and replacement on edit
    let reg_path = tmp.path.join("registry.json");
    explicit_env.insert(
        "HOOKLOOM_REGISTRY".to_owned(),
        reg_path.to_string_lossy().into_owned(),
    );
    fs::write(&reg_path, json!({ "PostToolUse": [] }).to_string())?;
    let _ = load_registry(&reg_path, &cache_dir)?;
    fs::write(
        &reg_path,
        json!({ "env": { "MEMO": "2" }, "PostToolUse": [] }).to_string(),
    )?;
    let reg2 = load_registry(&reg_path, &cache_dir)?;
    check_eq(
        &reg2.env.get("MEMO").map(String::as_str),
        &Some("2"),
        "updated registry reloads",
    )?;
    let memo_count = fs::read_dir(&cache_dir)?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".memo"))
        .count();
    check_eq(&memo_count, &1, "old memo file replaced atomically")?;

    // Local TCP HTTP webhook (tests allowedEnvVars filtering & non-2xx onFailure: block)
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let server = thread::spawn(move || -> Vec<(Option<String>, Option<String>, String)> {
        let mut seen = Vec::new();
        for idx in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut raw = Vec::new();
            let mut buf = [0u8; 2048];
            let header_end = loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break None,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(pos);
                        }
                    }
                }
            };
            let Some(pos) = header_end else {
                continue;
            };
            let head = String::from_utf8_lossy(&raw[..pos]).into_owned();
            let mut allowed_hdr = None;
            let mut blocked_hdr = None;
            let mut content_len = 0usize;
            for line in head.lines().skip(1) {
                if let Some((k, v)) = line.split_once(':') {
                    let lk = k.trim().to_ascii_lowercase();
                    let tv = v.trim().to_owned();
                    if lk == "x-allowed" {
                        allowed_hdr = Some(tv);
                    } else if lk == "x-blocked" {
                        blocked_hdr = Some(tv);
                    } else if lk == "content-length" {
                        content_len = tv.parse::<usize>().unwrap_or(0);
                    }
                }
            }
            let body_start = pos + 4;
            while raw.len() < body_start + content_len {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
                }
            }
            let body = String::from_utf8_lossy(
                &raw[body_start..(body_start + content_len).min(raw.len())],
            )
            .into_owned();
            seen.push((allowed_hdr, blocked_hdr, body));

            let (status, payload) = if idx == 0 {
                (
                    "200 OK",
                    r#"{"hookSpecificOutput":{"hookEventName":"PostToolUse","additionalContext":"from-http"}}"#,
                )
            } else {
                ("500 Internal Server Error", "boom")
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
        seen
    });

    // Main dispatcher features: env precedence, placeholder, args, cache with {chain}/ invalidation,
    // detached async marker, timeout 124, and HTTP webhook.
    let watched_file = watch_root.join("watch_input.txt");
    fs::write(&watched_file, "v1")?;
    let counter_file = tmp.path.join("cache-runs.txt");
    fs::write(&counter_file, "")?;
    let async_marker = tmp.path.join("async-done.txt");
    let args_marker = tmp.path.join("args-out.txt");

    let mut run_env = explicit_env.clone();
    run_env.insert("ALLOWED_SECRET".to_owned(), "tok-visible".to_owned());
    run_env.insert("FORBIDDEN_SECRET".to_owned(), "tok-hidden".to_owned());
    run_env.insert(
        "COUNT_FILE".to_owned(),
        counter_file.to_string_lossy().into_owned(),
    );
    run_env.insert(
        "ASYNC_MARKER".to_owned(),
        async_marker.to_string_lossy().into_owned(),
    );
    run_env.insert(
        "ARGS_MARKER".to_owned(),
        args_marker.to_string_lossy().into_owned(),
    );

    let webhook_url = format!("http://127.0.0.1:{port}/hook");
    let main_reg = json!({
        "env": { "REG_ONLY": "r1", "PRECEDENCE": "reg" },
        "PostToolUse": [
            {
                "harnesses": ["claude"],
                "matcher": "CachedTool",
                "hooks": [{
                    "type": "command",
                    "command": "printf 'cached-run ' >> \"$COUNT_FILE\"; printf 'hello-cache\\n'",
                    "cache": { "ttl": 60, "inputs": ["{chain}/watch_input.txt"], "replay": true }
                }]
            },
            {
                "harnesses": ["claude"],
                "matcher": "EnvAndAsync",
                "env": { "PRECEDENCE": "grp" },
                "hooks": [
                    {
                        "type": "command",
                        "command": "printf '%s|%s|%s\\n' \"$REG_ONLY\" \"$PRECEDENCE\" \"${HOOKLOOM_ROOT}\"",
                        "env": { "PRECEDENCE": "hnd" }
                    },
                    {
                        "type": "command",
                        "command": "/bin/sh",
                        "args": ["-c", "printf direct > \"$ARGS_MARKER\""]
                    },
                    {
                        "type": "command",
                        "command": "sleep 0.05 && printf bg > \"$ASYNC_MARKER\"",
                        "async": true
                    }
                ]
            },
            {
                "harnesses": ["claude"],
                "matcher": "Webhook",
                "hooks": [{
                    "type": "http",
                    "url": webhook_url,
                    "headers": {
                        "X-Allowed": "Bearer ${ALLOWED_SECRET}",
                        "X-Blocked": "Bearer ${FORBIDDEN_SECRET}"
                    },
                    "allowedEnvVars": ["ALLOWED_SECRET"],
                    "onFailure": "block"
                }]
            }
        ],
        "SessionStart": [
            {
                "harnesses": ["claude"],
                "hooks": [{
                    "type": "command",
                    "command": "sleep 2",
                    "timeout": 0.1
                }]
            }
        ]
    });
    fs::write(&reg_path, main_reg.to_string())?;
    let engine = Engine::builder().state_root(&cache_dir).build();

    // 1) Cache run + hit + {chain}/ invalidation
    let cache_event = json!({
        "hook_event_name": "PostToolUse",
        "session_id": "s-cache",
        "tool_name": "CachedTool",
        "cwd": leaf_cwd.to_string_lossy()
    })
    .to_string();
    let c1 = dispatch_with(
        Harness::Claude,
        &cache_event,
        &run_env,
        Some(&engine),
        Some(&pkg_root),
    )?;
    check_eq(&c1.code, &0, "cache miss 1 code")?;
    let c2 = dispatch_with(
        Harness::Claude,
        &cache_event,
        &run_env,
        Some(&engine),
        Some(&pkg_root),
    )?;
    check_eq(&c2.code, &0, "cache hit 2 code")?;
    check_eq(&c2.stdout, &c1.stdout, "replay returns cached stdout")?;
    check_eq(
        &fs::read_to_string(&counter_file)?
            .matches("cached-run")
            .count(),
        &1,
        "cached handler ran once before file change",
    )?;
    // Change watched file length -> cache must invalidate deterministically
    fs::write(&watched_file, "v2-different-length-payload")?;
    let _c3 = dispatch_with(
        Harness::Claude,
        &cache_event,
        &run_env,
        Some(&engine),
        Some(&pkg_root),
    )?;
    check_eq(
        &fs::read_to_string(&counter_file)?
            .matches("cached-run")
            .count(),
        &2,
        "changing {chain}/ file invalidates cache",
    )?;

    // 2) Env precedence + placeholders + direct args + async background
    let env_event =
        r#"{"hook_event_name":"PostToolUse","session_id":"s-env","tool_name":"EnvAndAsync"}"#;
    let env_res = dispatch_with(
        Harness::Claude,
        env_event,
        &run_env,
        Some(&engine),
        Some(&pkg_root),
    )?;
    check_eq(&env_res.code, &0, "env/args/async dispatch code")?;
    check_eq(
        &fs::read_to_string(&args_marker)?,
        &"direct".to_owned(),
        "direct args executed",
    )?;
    let expected_pkg = pkg_root.to_string_lossy().replace('\\', "/");
    check(
        env_res.stdout.contains(&format!("r1|hnd|{expected_pkg}")),
        &format!(
            "expected merged env + HOOKLOOM_ROOT, got {:?}",
            env_res.stdout
        ),
    )?;
    let wait_start = Instant::now();
    while !async_marker.exists() && wait_start.elapsed() < Duration::from_secs(2) {
        thread::sleep(Duration::from_millis(20));
    }
    check(
        async_marker.exists(),
        "detached async handler finished in background",
    )?;

    // 3) Webhook 200 OK then 500 onFailure=block
    let wh_event = r#"{"hook_event_name":"PostToolUse","session_id":"s-wh","tool_name":"Webhook"}"#;
    let wh_ok = dispatch_with(
        Harness::Claude,
        wh_event,
        &run_env,
        Some(&engine),
        Some(&pkg_root),
    )?;
    check_eq(&wh_ok.code, &0, "webhook 200 code")?;
    check(
        wh_ok.stdout.contains("from-http"),
        "webhook 200 stdout forwarded",
    )?;

    let wh_fail = dispatch_with(
        Harness::Claude,
        wh_event,
        &run_env,
        Some(&engine),
        Some(&pkg_root),
    )?;
    check_eq(
        &wh_fail.code,
        &BLOCKING_CODE,
        "webhook 500 onFailure=block returns exit 2",
    )?;

    let recorded = server.join().map_err(|_| "http server thread panicked")?;
    check_eq(&recorded.len(), &2, "webhook received 2 HTTP requests")?;
    check_eq(
        &recorded[0].0.as_deref(),
        &Some("Bearer tok-visible"),
        "allowedEnvVars expanded",
    )?;
    check_eq(
        &recorded[0].1.as_deref(),
        &Some("Bearer"),
        "non-allowed env var stripped",
    )?;

    // 4) Timeout termination returns 124
    let timeout_res = dispatch_with(
        Harness::Claude,
        r#"{"hook_event_name":"SessionStart","session_id":"s-to"}"#,
        &run_env,
        Some(&engine),
        Some(&pkg_root),
    )?;
    check_eq(&timeout_res.code, &124, "timed out command exits 124")?;
    check(
        timeout_res.stderr.contains("timed out"),
        "timeout stderr mentions timeout",
    )?;
    Ok(())
}

#[test]
fn cross_harness_transcript_continuity_ext_schema_and_sync_worker() -> TestResult {
    let tmp = TempDir::new("cross-harness")?;
    let state_root = tmp.path.join("state");
    let engine = Engine::builder().state_root(&state_root).build();

    let canonical_json = sample_canonical_session_json("cross-1", "call_cross_42");
    let canonical = engine.parse_session(&canonical_json)?;

    // Write native session files across all 3 hookloom harnesses using agent-session adapters
    let claude_path = tmp.path.join("claude.jsonl");
    let codex_path = tmp.path.join("codex.jsonl");
    let agy_path = tmp.path.join("agy.db");

    for (builtin, path) in [
        (BuiltinHarness::ClaudeCode, &claude_path),
        (BuiltinHarness::Codex, &codex_path),
        (BuiltinHarness::Agy, &agy_path),
    ] {
        let hname = HarnessName::Builtin(builtin);
        engine.adapters().write(
            &hname,
            &canonical,
            path,
            &AdapterWriteOptions::new(hname.clone()),
            engine.context(),
        )?;
    }

    for (harness, path) in [
        (Harness::Claude, &claude_path),
        (Harness::Codex, &codex_path),
        (Harness::Antigravity, &agy_path),
    ] {
        let q = query_native_transcript(harness, path, Some(&engine))?;
        check(
            q.latest_tool_call.is_some(),
            &format!("{harness} query_native_transcript finds tool call"),
        )?;
        let call_id = latest_tool_call_id(harness, path, Some(&engine))?;
        check_eq(
            &call_id,
            &Some("call_cross_42".to_owned()),
            &format!("{harness} latest_tool_call_id matches"),
        )?;
        let tools = tools_this_turn(harness, path, None, Some(&engine));
        check(
            !tools.is_empty(),
            &format!("{harness} tools_this_turn returns invoked tools: {tools:?}"),
        )?;
    }

    // Cross-harness canonical session.id continuity for repeat + drop_stalled_stop + note_prompt
    bind_canonical_session_id(
        &state_root,
        Harness::Claude,
        "claude-native-1",
        "as-canon-99",
    );
    bind_canonical_session_id(&state_root, Harness::Codex, "codex-native-2", "as-canon-99");
    check_eq(
        &resolve_canonical_session_id(&state_root, Harness::Codex, "codex-native-2"),
        &Some("as-canon-99".to_owned()),
        "resolved canonical session ID",
    )?;

    let repeat_dir = state_root.join("repeat");
    let handler = Handler::Command(CommandHandler {
        command: "shared-nudge".to_owned(),
        args: None,
        command_windows: None,
        shell: None,
        async_mode: None,
        async_rewake: None,
        additional_context_limit: None,
        common: CommonHandlerFields {
            repeat: Some(RepeatConfig {
                window_seconds: 120.0,
                ignore_digits: Some(false),
            }),
            ..CommonHandlerFields::default()
        },
    });
    let claude_payload = parse_payload(
        &json!({
            "session_id": "claude-native-1",
            "transcript_path": claude_path.to_string_lossy()
        })
        .to_string(),
    )?;
    let codex_payload = parse_payload(
        &json!({
            "session_id": "codex-native-2",
            "transcript_path": codex_path.to_string_lossy()
        })
        .to_string(),
    )?;

    let first_nudge = suppress_repeat_at(
        &handler,
        &RepeatContext {
            directory: &repeat_dir,
            state_root: &state_root,
            harness: Harness::Claude,
            event: "PostToolUse",
            payload: &claude_payload,
        },
        HookResult {
            stdout: "remember docs\n".to_owned(),
            ..HookResult::silent()
        },
        2_000_000,
    );
    check(!first_nudge.stdout.is_empty(), "first Claude nudge emitted")?;
    let cross_nudge = suppress_repeat_at(
        &handler,
        &RepeatContext {
            directory: &repeat_dir,
            state_root: &state_root,
            harness: Harness::Codex,
            event: "PostToolUse",
            payload: &codex_payload,
        },
        HookResult {
            stdout: "remember docs\n".to_owned(),
            ..HookResult::silent()
        },
        2_010_000,
    );
    check(
        cross_nudge.stdout.is_empty(),
        "Codex nudge suppressed via shared canonical session.id",
    )?;

    let stop_block = Response {
        code: BLOCKING_CODE,
        stdout: String::new(),
        stderr: "fix cargo clippy\n".to_owned(),
    };
    let c_stop = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Claude,
        "Stop",
        &claude_payload,
        stop_block.clone(),
        Some(&engine),
    );
    check_eq(&c_stop.code, &BLOCKING_CODE, "initial Claude Stop passes")?;
    let x_stop = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Codex,
        "Stop",
        &codex_payload,
        stop_block.clone(),
        Some(&engine),
    );
    check_eq(
        &x_stop.code,
        &0,
        "switched Codex Stop drops identical stalled block sharing canonical session.id",
    )?;
    let agy_reset = parse_payload(
        r#"{"conversationId":"agy-3","agent_session_id":"as-canon-99","invocationNum":0,"lastUserInput":"try fix"}"#,
    )?;
    note_prompt(
        &repeat_dir,
        &state_root,
        Harness::Antigravity,
        "PreInvocation",
        &agy_reset,
    );
    let post_reset = drop_stalled_stop(
        &repeat_dir,
        &state_root,
        Harness::Codex,
        "Stop",
        &codex_payload,
        stop_block,
        Some(&engine),
    );
    check_eq(
        &post_reset.code,
        &BLOCKING_CODE,
        "Antigravity PreInvocation invocationNum=0 cleared canonical Stop memory",
    )?;

    // Two-pass x-hookloom schema validation
    let manifest_val: Value = serde_json::from_str(X_HOOKLOOM_EXT_JSON)?;
    let portable_check = PortableEngine::new();
    let manifest = portable_check.validate_manifest(&manifest_val)?;
    let portable = PortableEngine::builder()
        .register_manifest(None, manifest)?
        .build();

    let mut session_doc: Value = serde_json::from_str(&canonical_json)?;
    let mut event_rec = serde_json::to_value(HookloomEventRecord {
        harness: Harness::Codex,
        event: "Stop".to_owned(),
        handler_type: HookloomHandlerType::Command,
        decision: HookloomDecision::Block,
        duration_ms: Some(4),
        suppressed_repeat: Some(false),
        dropped_stalled_stop: Some(true),
        sync_dispatched: Some(true),
    })?;
    let mut repeat_windows = BTreeMap::new();
    repeat_windows.insert(
        "k1".to_owned(),
        RepeatWindowEntry {
            digest: "abc123".to_owned(),
            at: 2_000_000.0,
        },
    );
    let h_state = serde_json::to_value(HookloomHarnessState {
        canonical_session_id: "as-canon-99".to_owned(),
        repeat_windows,
        pressure_counters: BTreeMap::from([("p1".to_owned(), 2)]),
        drop_stalled_stop: Some(true),
        last_stop_block_hash: Some("deadbeef".to_owned()),
        last_tool_call_id: Some("call_cross_42".to_owned()),
        sync_cursor_epoch: Some(1),
    })?;

    session_doc["extensions"] = json!({
        X_HOOKLOOM_HARNESS_ID: {
            "version": "1.0.0",
            "required": false
        }
    });
    if let Some(entries) = session_doc.get_mut("entries").and_then(Value::as_array_mut) {
        entries.push(json!({
            "id": "ent-hl-1",
            "stream_id": "main",
            "seq": 3,
            "parent_id": "ent-2",
            "timestamp": "2026-10-13T18:31:00Z",
            "kind": "custom",
            "custom_type": X_HOOKLOOM_CUSTOM_TYPE,
            "participates_in_context": false,
            "display": false,
            "data": event_rec.take(),
            "origin": {
                "harness": X_HOOKLOOM_HARNESS_ID,
                "native_id": "hl-evt-1",
                "native_type": X_HOOKLOOM_CUSTOM_TYPE
            }
        }));
    }
    session_doc["harness_state"] = json!({ X_HOOKLOOM_HARNESS_ID: h_state });
    portable.validate_session_value(&session_doc, &SchemaValidateOptions::strict())?;

    // Invalid x-hookloom custom_entry payload must fail two-pass schema validation
    let mut invalid_doc = session_doc.clone();
    invalid_doc["entries"][3]["data"]["decision"] = Value::String("invalid_verdict".to_owned());
    check(
        portable
            .validate_session_value(&invalid_doc, &SchemaValidateOptions::strict())
            .is_err(),
        "invalid x-hookloom decision must fail two-pass schema check",
    )?;

    // Built-in agent-session-sync trigger + _sync-worker
    check_eq(&SYNC_TRIGGER_EVENTS.len(), &6, "6 sync trigger events")?;
    check(
        is_sync_trigger_event("PostInvocation"),
        "PostInvocation triggers sync",
    )?;
    check(
        !is_sync_trigger_event("PreToolUse"),
        "PreToolUse does not trigger sync",
    )?;
    check(
        budget_millis(Harness::Claude, "SessionEnd") <= 1_500,
        "Claude shutdown budget <= 1.5s",
    )?;
    check(
        budget_millis(Harness::Codex, "SessionEnd") <= 3_000,
        "Codex shutdown budget <= 3s",
    )?;

    let trig_t0 = Instant::now();
    let agy_resp = trigger_response(Harness::Antigravity, true);
    let trig_elapsed = trig_t0.elapsed();
    check_eq(&agy_resp.code, &0, "Antigravity sync trigger code 0")?;
    check_eq(
        &agy_resp.stdout,
        &"{}\n".to_owned(),
        "Antigravity sync trigger returns {}",
    )?;
    check(
        trig_elapsed < Duration::from_millis(50),
        &format!("trigger_response exceeded 50ms: {trig_elapsed:?}"),
    )?;

    let sync_src = tmp.path.join("sync-src-codex.jsonl");
    let sync_peer_claude = tmp.path.join("sync-peer-claude.jsonl");
    let sync_canon_path = state_root.join("sync-session.agent-session.json");
    let codex_h = HarnessName::Builtin(BuiltinHarness::Codex);
    let claude_h = HarnessName::Builtin(BuiltinHarness::ClaudeCode);
    engine.adapters().write(
        &codex_h,
        &canonical,
        &sync_src,
        &AdapterWriteOptions::new(codex_h.clone()),
        engine.context(),
    )?;

    let sync_hook_payload = parse_payload(
        &json!({
            "session_id": "codex-sync-native-77",
            "transcript_path": sync_src.to_string_lossy()
        })
        .to_string(),
    )?;
    let worker_payload: SyncWorkerPayload = build_worker_payload(
        Harness::Codex,
        "Stop",
        &sync_hook_payload,
        &state_root,
        Some(sync_canon_path),
        vec![
            PeerTarget::new(codex_h, &sync_src),
            PeerTarget::new(claude_h.clone(), &sync_peer_claude),
        ],
    );
    let report = run_sync_worker(&worker_payload, &engine)?;
    check(
        !report.canonical_session.entries.is_empty(),
        "sync worker produced canonical session entries",
    )?;
    check(
        sync_peer_claude.exists(),
        "sync worker wrote target Claude peer file",
    )?;
    let synced_peer = engine.read_native_path(&claude_h, &sync_peer_claude)?;
    check(
        !synced_peer.session.entries.is_empty(),
        "target Claude peer file decodes cleanly",
    )?;
    check_eq(
        &resolve_canonical_session_id(&state_root, Harness::Codex, "codex-sync-native-77"),
        &Some(report.session_id),
        "sync worker persisted canonical session binding",
    )?;
    Ok(())
}

#[test]
fn on_failure_end_to_end_on_codex_and_antigravity() -> TestResult {
    let tmp = TempDir::new("on-failure")?;
    let cache_dir = tmp.path.join("cache");
    fs::create_dir_all(&cache_dir)?;
    let reg_path = tmp.path.join("registry.json");
    let guard = |policy: Option<&str>, command: &str| {
        let mut handler = json!({ "type": "command", "command": command, "timeout": 0.2 });
        if let Some(policy) = policy {
            handler["onFailure"] = json!(policy);
        }
        handler
    };
    let mut events = serde_json::Map::new();
    let mut pre_tool = Vec::new();
    for (harness, prefix) in [("codex", "Codex"), ("antigravity", "Agy")] {
        for (policy, suffix) in [
            (Some("block"), "Block"),
            (Some("continue"), "Continue"),
            (None, "Unset"),
        ] {
            pre_tool.push(json!({
                "harnesses": [harness],
                "matcher": format!("{prefix}Timeout{suffix}"),
                "hooks": [guard(policy, "sleep 5")]
            }));
            pre_tool.push(json!({
                "harnesses": [harness],
                "matcher": format!("{prefix}Exit1{suffix}"),
                "hooks": [guard(policy, "echo broken >&2; exit 1")]
            }));
        }
    }
    events.insert("PreToolUse".to_owned(), Value::Array(pre_tool));
    fs::write(&reg_path, Value::Object(events).to_string())?;

    let mut env = EnvMap::new();
    env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    env.insert("HOME".to_owned(), tmp.path.to_string_lossy().into_owned());
    env.insert(
        "HOOKLOOM_CACHE_DIR".to_owned(),
        cache_dir.to_string_lossy().into_owned(),
    );
    env.insert(
        "HOOKLOOM_REGISTRY".to_owned(),
        reg_path.to_string_lossy().into_owned(),
    );
    let engine = Engine::builder().state_root(&cache_dir).build();
    let run = |harness: Harness, tool: &str| -> Result<Response, Box<dyn std::error::Error>> {
        let raw = if harness == Harness::Antigravity {
            json!({ "hookEventName": "PreToolUse", "conversationId": "c-onf", "toolCall": { "id": "t1", "name": tool, "args": {} } })
        } else {
            json!({ "hook_event_name": "PreToolUse", "session_id": "s-onf", "tool_name": tool, "tool_input": {} })
        };
        Ok(dispatch_with(
            harness,
            &raw.to_string(),
            &env,
            Some(&engine),
            None,
        )?)
    };

    let timeout_note = "Hook command timed out after 0.2 seconds: sleep 5\n";

    let codex_timeout = run(Harness::Codex, "CodexTimeoutBlock")?;
    check_eq(
        &codex_timeout,
        &Response {
            code: BLOCKING_CODE,
            stdout: String::new(),
            stderr: timeout_note.to_owned(),
        },
        "codex timeout under block exits 2 with the reason on stderr",
    )?;
    let codex_exit1 = run(Harness::Codex, "CodexExit1Block")?;
    check_eq(
        &codex_exit1.code,
        &BLOCKING_CODE,
        "codex exit 1 under block exits 2",
    )?;
    check_eq(
        &codex_exit1.stderr,
        &"broken\n".to_owned(),
        "codex block keeps the handler's stderr",
    )?;

    let agy_timeout = run(Harness::Antigravity, "AgyTimeoutBlock")?;
    check_eq(
        &agy_timeout.code,
        &0,
        "antigravity timeout under block exits 0",
    )?;
    check_eq(
        &serde_json::from_str::<Value>(&agy_timeout.stdout)?,
        &json!({ "decision": "deny", "reason": timeout_note.trim() }),
        "antigravity timeout under block denies the tool call",
    )?;
    let agy_exit1 = run(Harness::Antigravity, "AgyExit1Block")?;
    check_eq(
        &serde_json::from_str::<Value>(&agy_exit1.stdout)?,
        &json!({ "decision": "deny", "reason": "broken" }),
        "antigravity exit 1 under block denies the tool call",
    )?;

    for (harness, prefix) in [(Harness::Codex, "Codex"), (Harness::Antigravity, "Agy")] {
        for kind in ["Timeout", "Exit1"] {
            let passed = run(harness, &format!("{prefix}{kind}Continue"))?;
            check_eq(
                &passed.code,
                &0,
                &format!("{harness} {kind} under continue exits 0"),
            )?;
            check(
                passed.stdout.is_empty(),
                &format!("{harness} {kind} under continue writes no decision"),
            )?;
        }
        let unset_timeout = run(harness, &format!("{prefix}TimeoutUnset"))?;
        check_eq(
            &unset_timeout.code,
            &124,
            &format!("{harness} timeout without onFailure passes 124 through"),
        )?;
        let unset_exit1 = run(harness, &format!("{prefix}Exit1Unset"))?;
        check_eq(
            &unset_exit1.code,
            &1,
            &format!("{harness} exit 1 without onFailure passes 1 through"),
        )?;
    }
    Ok(())
}
