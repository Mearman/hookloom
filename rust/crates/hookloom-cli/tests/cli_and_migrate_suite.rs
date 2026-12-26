//! Integration & CLI smoke tests for `hookloom-cli` (`migrate`, `commands`, `examples`, and `hookloom` binary).

use core::fmt::Debug;
use hookloom_cli::commands::round_trip::round_trip;
use hookloom_cli::commands::{Io, manage_examples};
use hookloom_cli::examples::agent_session_sync;
use hookloom_cli::examples::blocked_fetch::{ADVICE as BLOCKED_ADVICE, blocked};
use hookloom_cli::examples::browser_close::{
    REASON as BROWSER_REASON, left_open, run as run_browser_close,
};
use hookloom_cli::examples::catalogue::{examples, find_example};
use hookloom_cli::examples::github_rate_limit::{advice as rate_advice, rate_limited};
use hookloom_cli::examples::install::{add_example, remove_example};
use hookloom_cli::examples::pressure::{
    Limits, Notice, Told, age_pressure, due, elapsed, notice_interval,
};
use hookloom_cli::examples::repository_metadata::{advice as repo_advice, repository_change};
use hookloom_cli::migrate::apply::{EMPTY_REGISTRY, Locations, RestoreKind, apply, plan, rollback};
use hookloom_cli::migrate::plan::describe_handler;
use hookloom_cli::run_cli;
use hookloom_core::dispatch::payload::parse_payload;
use hookloom_core::dispatch::state::resolve_canonical_session_id;
use hookloom_core::events::Harness;
use hookloom_core::paths::EnvMap;
use hookloom_core::registry::check::check_registry;
use hookloom_core::registry::schema::parse_registry;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn std::error::Error>>;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hookloom-cli-it-{label}-{}-{seq}",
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

fn run_bin(
    args: &[&str],
    env: &[(String, String)],
    stdin_data: Option<&str>,
) -> Result<(i32, String, String), Box<dyn std::error::Error>> {
    let bin = env!("CARGO_BIN_EXE_hookloom");
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn()?;
    if let Some(input) = stdin_data
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(input.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    let code = output.status.code().unwrap_or(1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((code, stdout, stderr))
}

#[test]
fn migrate_plan_apply_and_rollback_preserves_later_edits() -> TestResult {
    let tmp = TempDir::new("migrate")?;
    let state = tmp.path.join("state");
    let registry = tmp.path.join("registry.json");
    let claude = tmp.path.join("claude/settings.json");
    let codex = tmp.path.join("codex/hooks.json");
    let agy = tmp.path.join("agy/hooks.json");

    fs::create_dir_all(claude.parent().ok_or("claude parent")?)?;
    fs::create_dir_all(codex.parent().ok_or("codex parent")?)?;
    fs::create_dir_all(agy.parent().ok_or("agy parent")?)?;

    // Describe handler redacts credentials & query strings
    check_eq(
        &describe_handler(&json!({
            "type": "http",
            "url": "https://hooks.internal.example/secret/path?token=xyz"
        })),
        &"http hook to hooks.internal.example".to_owned(),
        "describe_handler strips URL paths and query secrets",
    )?;

    fs::write(
        &claude,
        json!({
            "theme": "dark",
            "hooks": {
                "PreToolUse": [
                    {
                        "matcher": "Bash",
                        "hooks": [
                            { "type": "command", "command": "echo move-me" },
                            { "type": "command", "command": "echo keep-rewake", "asyncRewake": true }
                        ]
                    }
                ],
                "FileChanged": [
                    { "hooks": [{ "type": "command", "command": "echo watch" }] }
                ]
            }
        })
        .to_string(),
    )?;
    fs::write(
        &codex,
        json!({
            "hooks": {
                "PostToolUse": [
                    { "matcher": "Edit", "hooks": [{ "type": "command", "command": "echo codex-edit" }] }
                ]
            }
        })
        .to_string(),
    )?;
    fs::write(
        &agy,
        json!({
            "guard": {
                "enabled": true,
                "PreToolUse": [{ "matcher": "*", "hooks": [{ "command": "echo agy-pre" }] }],
                "Stop": [{ "command": "echo agy-stop" }]
            },
            "disabledHook": {
                "enabled": false,
                "Stop": [{ "command": "echo disabled" }]
            }
        })
        .to_string(),
    )?;

    let mut native = BTreeMap::new();
    native.insert(Harness::Claude, claude.clone());
    native.insert(Harness::Codex, codex.clone());
    native.insert(Harness::Antigravity, agy.clone());
    let locs = Locations {
        state: state.clone(),
        registry: registry.clone(),
        native,
    };

    // Dry-run plan preserves disk & classifies moved vs staying cleanly
    let planned = plan(&locs, &Harness::ALL)?;
    check(!registry.exists(), "plan does not create registry")?;
    let claude_plan = &planned.plans[0].1;
    check_eq(&claude_plan.moved.len(), &1, "claude moved group")?;
    check_eq(
        &claude_plan.staying.len(),
        &2,
        "claude staying asyncRewake + FileChanged",
    )?;

    // Apply migration
    let backup_id =
        apply(&locs, &Harness::ALL, 1_765_880_000_123)?.ok_or("expected non-empty migration")?;
    check(registry.exists(), "apply writes registry.json")?;
    let claude_after: Value = serde_json::from_str(&fs::read_to_string(&claude)?)?;
    check_eq(
        &claude_after["theme"],
        &json!("dark"),
        "non-hook settings preserved",
    )?;
    check(
        claude_after["hooks"]["FileChanged"].is_array(),
        "unmigratable FileChanged stayed in settings.json",
    )?;
    let agy_after: Value = serde_json::from_str(&fs::read_to_string(&agy)?)?;
    check(
        agy_after.get("guard").is_none(),
        "moved Antigravity hook removed",
    )?;
    check(
        agy_after.get("disabledHook").is_some(),
        "disabled Antigravity hook kept",
    )?;

    // Clean rollback restores exact previous bytes & deletes newly created registry
    let (rolled_id, files) = rollback(&locs, Some(&backup_id))?;
    check_eq(&rolled_id, &backup_id, "rolled back named backup")?;
    check(
        !registry.exists(),
        "newly created registry removed cleanly on restore",
    )?;
    check(
        files
            .iter()
            .any(|r| r.path == claude && r.how == RestoreKind::Restored),
        "claude settings restored byte-for-byte",
    )?;

    // Second migration + post-migration manual edit -> Merged rollback!
    fs::write(&registry, EMPTY_REGISTRY)?;
    let _backup2 =
        apply(&locs, &Harness::ALL, 1_765_880_005_456)?.ok_or("expected second migration")?;

    // User manually adds a new hook to registry AND claude settings after migrating
    let mut reg_val: Value = serde_json::from_str(&fs::read_to_string(&registry)?)?;
    reg_val["hooks"]["Stop"] = json!([{ "harnesses": ["claude"], "command": "echo manual-reg" }]);
    fs::write(&registry, serde_json::to_string_pretty(&reg_val)?)?;

    let mut claude_val: Value = serde_json::from_str(&fs::read_to_string(&claude)?)?;
    claude_val["hooks"]["Stop"] =
        json!([{ "hooks": [{ "type": "command", "command": "echo manual-claude" }] }]);
    fs::write(&claude, serde_json::to_string_pretty(&claude_val)?)?;

    let mut agy_val: Value = serde_json::from_str(&fs::read_to_string(&agy)?)?;
    agy_val["manualAgy"] = json!({ "Stop": [{ "command": "echo manual-agy" }] });
    fs::write(&agy, serde_json::to_string_pretty(&agy_val)?)?;

    let (_, merged_files) = rollback(&locs, None)?;
    check(
        merged_files
            .iter()
            .any(|r| r.path == claude && r.how == RestoreKind::Merged),
        "modified claude settings merged rather than overwriting",
    )?;
    check(
        merged_files
            .iter()
            .any(|r| r.path == agy && r.how == RestoreKind::Merged),
        "modified agy hooks.json merged",
    )?;
    check(
        merged_files
            .iter()
            .any(|r| r.path == codex && r.how == RestoreKind::Restored),
        "unmodified codex restored cleanly",
    )?;

    let final_reg: Value = serde_json::from_str(&fs::read_to_string(&registry)?)?;
    check(
        final_reg["hooks"]["Stop"][0]["command"] == "echo manual-reg",
        "manual registry entry preserved after merged rollback",
    )?;
    check(
        final_reg["hooks"]
            .get("PreToolUse")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty),
        "migrated PreToolUse removed from registry on rollback",
    )?;

    let final_claude: Value = serde_json::from_str(&fs::read_to_string(&claude)?)?;
    let pre_groups = final_claude["hooks"]["PreToolUse"]
        .as_array()
        .ok_or("final claude PreToolUse array")?;
    check(
        pre_groups
            .iter()
            .any(|g| g["hooks"][0]["command"] == "echo move-me")
            && pre_groups
                .iter()
                .any(|g| g["hooks"][0]["command"] == "echo keep-rewake"),
        "migrated hook returned to claude settings alongside asyncRewake",
    )?;
    check(
        final_claude["hooks"]["Stop"][0]["hooks"][0]["command"] == "echo manual-claude",
        "manual claude hook preserved on merged rollback",
    )?;

    let final_agy: Value = serde_json::from_str(&fs::read_to_string(&agy)?)?;
    check(
        final_agy["hookloom-restored"]["Stop"].is_array(),
        "Antigravity restored flat hooks placed in hookloom-restored",
    )?;
    Ok(())
}

#[test]
fn examples_catalogue_install_and_phase2a_hooks() -> TestResult {
    let tmp = TempDir::new("examples")?;
    let reg_path = tmp.path.join("registry.json");

    // Seed registry with one legacy JS example entry to verify dual cleanup
    fs::write(
        &reg_path,
        json!({
            "$schema": "https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/registry.schema.json",
            "hooks": {
                "PostToolUse": [{
                    "harnesses": ["claude"],
                    "matcher": "WebFetch|Agent",
                    "hooks": [{
                        "type": "command",
                        "command": "\"${HOOKLOOM_NODE}\" \"${HOOKLOOM_ROOT}/dist/examples/blocked-fetch.mjs\" claude",
                        "timeout": 10
                    }]
                }]
            }
        })
        .to_string(),
    )?;

    let all = examples();
    check_eq(&all.len(), &10, "9 legacy examples plus agent-session-sync")?;
    for ex in all {
        add_example(&reg_path, ex, false)?;
    }

    // Resulting combined registry must pass full parse_registry + check_registry across ALL harnesses!
    let reg_val: Value = serde_json::from_str(&fs::read_to_string(&reg_path)?)?;
    let parsed = parse_registry(&reg_val)?;
    let problems = check_registry(&parsed, &Harness::ALL);
    check(
        problems.is_empty(),
        &format!("all installed examples should have zero problems, got: {problems:?}"),
    )?;

    // Legacy JS blocked-fetch entry was replaced (only _example entries remain)
    let post_groups = reg_val["hooks"]["PostToolUse"]
        .as_array()
        .ok_or("PostToolUse array")?;
    let has_legacy_mjs = post_groups.iter().any(|g| g.to_string().contains(".mjs"));
    check(!has_legacy_mjs, "add_example removes legacy .mjs entry")?;

    // Remove every example and confirm events collapse cleanly
    for ex in all {
        remove_example(&reg_path, ex.name)?;
    }
    let empty_after: Value = serde_json::from_str(&fs::read_to_string(&reg_path)?)?;
    check_eq(
        &empty_after["hooks"],
        &json!({}),
        "removing all examples empties hooks map",
    )?;

    // Blocked-fetch assertions
    check(
        blocked("WebFetch", None, "HTTP/1.1 403 Forbidden"),
        "WebFetch 403 triggers advice",
    )?;
    check(
        blocked(
            "Bash",
            Some("curl -s https://example.com"),
            "Just a moment...",
        ),
        "curl Cloudflare wall triggers advice",
    )?;
    check(
        !blocked(
            "mcp__playwright__browser_navigate",
            None,
            "HTTP/1.1 403 Forbidden",
        ),
        "browser tool does not re-advise browser",
    )?;
    check(
        !BLOCKED_ADVICE.is_empty(),
        "blocked advice constant present",
    )?;

    // GitHub rate limit assertions
    let gql = rate_limited("gh issue list", "GraphQL: API rate limit exceeded")
        .ok_or("expected GraphQL rate limit")?;
    check(!gql.rest, "GraphQL refusal marked non-REST")?;
    check(
        rate_advice(&gql.subcommand, gql.rest).contains("REST core budget is separate"),
        "GraphQL advice points to REST route",
    )?;
    let rest = rate_limited(
        "gh api repos/o/r/issues",
        "HTTP 403: API rate limit exceeded",
    )
    .ok_or("expected REST rate limit")?;
    check(rest.rest, "gh api REST failure marked REST")?;
    check(
        rate_advice(&rest.subcommand, rest.rest).contains("`core` is spent"),
        "REST advice warns against retry loop",
    )?;

    // Repository metadata assertions
    let created = repository_change(
        "gh repo create ExaDev/new-repo --public",
        "https://github.com/ExaDev/new-repo\n",
    )
    .ok_or("expected repo creation")?;
    check_eq(&created.what, &"created", "created verb")?;
    check_eq(
        &created.repository,
        &"ExaDev/new-repo".to_owned(),
        "parsed URL repo",
    )?;
    check(
        repo_advice(&created).contains("gh repo edit ExaDev/new-repo"),
        "advice includes concrete gh repo edit command",
    )?;
    let transferred = repository_change(
        "gh api repos/Mearman/hookloom/transfer -f new_owner=ExaDev",
        "{}",
    )
    .ok_or("expected repo transfer")?;
    check_eq(&transferred.what, &"transferred", "transferred verb")?;
    check(
        repository_change("gh repo create foo", "GraphQL: Name already exists").is_none(),
        "failed command ignored",
    )?;

    // Browser-close cross-harness transcript assertions
    check(
        left_open(&["mcp__playwright__browser_navigate".to_owned()]),
        "left_open detects unclosed playwright call",
    )?;
    check(
        !left_open(&[
            "mcp__playwright__browser_navigate".to_owned(),
            "mcp__playwright__browser_close".to_owned(),
        ]),
        "left_open resets after browser_close",
    )?;

    let transcript = tmp.path.join("claude-browser.jsonl");
    fs::write(
        &transcript,
        concat!(
            r#"{"type":"user","message":{"role":"user","content":"open page"}}"#,
            "\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"mcp__playwright__browser_navigate","input":{}}]}}"#,
            "\n"
        ),
    )?;
    let stop_in = parse_payload(
        &json!({
            "hook_event_name": "Stop",
            "transcript_path": transcript.to_string_lossy()
        })
        .to_string(),
    )?;
    let block_ans = run_browser_close(Harness::Claude, &stop_in).ok_or("expected block answer")?;
    check_eq(
        &block_ans["decision"],
        &json!("block"),
        "browser-close blocks Stop",
    )?;
    check_eq(
        &block_ans["reason"],
        &json!(BROWSER_REASON),
        "browser-close carries canonical reason",
    )?;

    // Pressure calculations
    check_eq(&elapsed(300_000), &"5m".to_owned(), "elapsed minutes")?;
    check_eq(&elapsed(5_400_000), &"1h30m".to_owned(), "elapsed hours")?;
    check_eq(&elapsed(176_400_000), &"2d01h".to_owned(), "elapsed days")?;
    check(
        (age_pressure(100.0, 100.0) - 0.5).abs() < 1e-9,
        "age_pressure at typical gap is 0.5",
    )?;
    check(
        (notice_interval(1.0, 10.0, 100.0) - 10.0).abs() < 1e-9,
        "interval at pressure 1",
    )?;
    let limits = Limits {
        shortest_ms: 300_000,
        longest_ms: 1_800_000,
        same_findings_floor_ms: 3_600_000,
    };
    let prev = Told {
        at_ms: 1_000_000,
        fingerprint: "fp1".to_owned(),
    };
    check(
        !due(
            Some(&prev),
            &Notice {
                fingerprint: "fp1",
                pressure: 1.0,
                now_ms: 2_000_000,
            },
            limits,
        ),
        "same findings wait for sameFindingsFloor",
    )?;
    check(
        due(
            Some(&prev),
            &Notice {
                fingerprint: "fp2",
                pressure: 1.0,
                now_ms: 1_300_000,
            },
            limits,
        ),
        "changed findings notify at shortest interval under full pressure",
    )?;

    // Agent-session-sync hook trigger returns {} instantaneously for Antigravity
    let agy_in = parse_payload(r#"{"hookEventName":"PostInvocation","conversationId":"conv-1"}"#)?;
    let t0 = Instant::now();
    let sync_ans = agent_session_sync::run(Harness::Antigravity, &agy_in, &EnvMap::new())?;
    let dt = t0.elapsed();
    check_eq(
        &sync_ans,
        &Some(json!({})),
        "Antigravity trigger answers {}",
    )?;
    check(
        dt < Duration::from_millis(50),
        &format!("trigger took {dt:?}"),
    )?;

    // Pure-Rust manage_examples via buffered Io
    let mut env = EnvMap::new();
    env.insert(
        "HOOKLOOM_REGISTRY".to_owned(),
        reg_path.to_string_lossy().into_owned(),
    );
    let mut io = Io::buffered(env, tmp.path.clone(), 0);
    let list_code = manage_examples(&mut io, Some("list"), &[])?;
    check_eq(&list_code, &0, "manage_examples list exit 0")?;
    check(
        io.lines
            .iter()
            .any(|l| l.starts_with("agent-session-sync:")),
        "manage_examples list prints agent-session-sync",
    )?;
    let _ = find_example("blocked-fetch").ok_or("blocked-fetch registered")?;
    Ok(())
}

#[test]
fn cli_round_trip_and_binary_end_to_end_smoke() -> TestResult {
    let tmp = TempDir::new("cli-bin")?;
    let reg_path = tmp.path.join("registry.json");
    let cache_dir = tmp.path.join("cache");
    let plugin_dir = tmp.path.join("fake-plugin");
    fs::create_dir_all(&cache_dir)?;
    fs::create_dir_all(plugin_dir.join("hooks"))?;

    // Test binary --version / --help / no-args
    let (v_code, v_out, _) = run_bin(&["--version"], &[], None)?;
    check_eq(&v_code, &0, "--version exits 0")?;
    check(!v_out.trim().is_empty(), "--version prints version")?;

    let (h_code, h_out, _) = run_bin(&["--help"], &[], None)?;
    check_eq(&h_code, &0, "--help exits 0")?;
    check(h_out.contains("hookloom setup"), "--help prints usage")?;

    let (empty_code, _, _) = run_bin(&[], &[], None)?;
    check_eq(&empty_code, &1, "no args exits 1")?;

    // Write valid registry & test validate + examples list + dispatch + _example
    let marker = tmp.path.join("dispatched.txt");
    let reg = json!({
        "$schema": "https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/registry.schema.json",
        "hooks": {
            "UserPromptSubmit": [{
                "harnesses": ["claude"],
                "command": format!("printf 'hook-ran' > '{}'", marker.to_string_lossy().replace('\'', "'\\''"))
            }]
        }
    });
    fs::write(&reg_path, reg.to_string())?;

    let env_vars = vec![
        (
            "HOOKLOOM_REGISTRY".to_owned(),
            reg_path.to_string_lossy().into_owned(),
        ),
        (
            "HOOKLOOM_CACHE_DIR".to_owned(),
            cache_dir.to_string_lossy().into_owned(),
        ),
    ];

    let (val_code, val_out, _) =
        run_bin(&["validate", &reg_path.to_string_lossy()], &env_vars, None)?;
    check_eq(&val_code, &0, "validate valid registry")?;
    check(val_out.contains(": valid"), "validate prints valid")?;

    let bad_reg = tmp.path.join("bad.json");
    fs::write(
        &bad_reg,
        r#"{"hooks":{"Stop":[{"harnesses":["claude"],"matcher":"[bad","command":"x"}]}}"#,
    )?;
    let (bad_code, _, _) = run_bin(&["validate", &bad_reg.to_string_lossy()], &env_vars, None)?;
    check_eq(&bad_code, &1, "validate broken registry exits 1")?;

    let (ex_code, ex_out, _) = run_bin(&["examples", "list"], &env_vars, None)?;
    check_eq(&ex_code, &0, "examples list exits 0")?;
    check(
        ex_out.contains("agent-session-sync:"),
        "examples list includes agent-session-sync",
    )?;

    let (disp_code, _, disp_err) = run_bin(
        &["dispatch", "claude"],
        &env_vars,
        Some(r#"{"hook_event_name":"UserPromptSubmit","session_id":"s1","prompt":"hello"}"#),
    )?;
    check_eq(
        &disp_code,
        &0,
        &format!("dispatch exits 0 (stderr={disp_err})"),
    )?;
    check_eq(
        &fs::read_to_string(&marker)?,
        &"hook-ran".to_owned(),
        "dispatch executed hook",
    )?;

    // Pure-Rust round_trip plugin probe calling compiled `hookloom dispatch claude`
    let bin_path = env!("CARGO_BIN_EXE_hookloom");
    fs::write(
        plugin_dir.join("hooks/hooks.json"),
        json!({
            "hooks": {
                "UserPromptSubmit": [{
                    "hooks": [{
                        "type": "command",
                        "command": format!("\"{bin_path}\" dispatch claude")
                    }]
                }]
            }
        })
        .to_string(),
    )?;
    let mut rt_env = EnvMap::new();
    rt_env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    rt_env.insert("HOME".to_owned(), tmp.path.to_string_lossy().into_owned());
    round_trip(
        Harness::Claude,
        &hookloom_cli::commands::harnesses::InstalledPlugin {
            version: "0.0.0".to_owned(),
            directory: plugin_dir,
        },
        &rt_env,
    )?;

    // `_example blocked-fetch` and `_example agent-session-sync`
    let (bf_code, bf_out, _) = run_bin(
        &["_example", "blocked-fetch", "claude"],
        &env_vars,
        Some(r#"{"tool_name":"WebFetch","tool_response":"HTTP/1.1 403 Forbidden"}"#),
    )?;
    check_eq(&bf_code, &0, "_example blocked-fetch exits 0")?;
    let bf_json: Value = serde_json::from_str(&bf_out)?;
    check(
        bf_json["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .is_some_and(|s| s.contains("browser")),
        "_example blocked-fetch outputs advice",
    )?;

    let t0 = Instant::now();
    let (sync_code, sync_out, _) = run_bin(
        &["_example", "agent-session-sync", "antigravity"],
        &env_vars,
        Some(r#"{"hookEventName":"PostInvocation","conversationId":"c1"}"#),
    )?;
    let sync_dt = t0.elapsed();
    check_eq(&sync_code, &0, "Antigravity sync trigger exits 0")?;
    check_eq(
        &sync_out.trim(),
        &"{}",
        "Antigravity sync trigger returns empty JSON object",
    )?;
    check(
        sync_dt < Duration::from_secs(2),
        &format!("CLI binary spawn elapsed {sync_dt:?}"),
    )?;

    // Binary `_sync-worker` syncing a real Codex JSONL peer to a Claude JSONL peer!
    let sync_state = tmp.path.join("sync-state");
    let codex_file = tmp.path.join("peer-codex.jsonl");
    let claude_file = tmp.path.join("peer-claude.jsonl");
    let canon_file = sync_state.join("worker.agent-session.json");
    fs::write(
        &codex_file,
        concat!(
            r#"{"timestamp":"2026-10-01T14:22:10Z","ordinal":0,"type":"session_meta","payload":{"session_id":"codex-cli-w1","cwd":"/tmp","cli_version":"0.171.0"}}"#,
            "\n",
            r#"{"timestamp":"2026-10-01T14:22:12Z","ordinal":1,"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Hi"}]}}"#,
            "\n"
        ),
    )?;

    let worker_stdin = json!({
        "harness": "codex",
        "hook_event": "Stop",
        "source_path": codex_file,
        "native_session_id": "codex-cli-w1",
        "canonical_path": canon_file,
        "state_root": sync_state,
        "peers": [
            { "harness": "codex", "path": codex_file },
            { "harness": "claude-code", "path": claude_file }
        ],
        "deadline_ms": 1200
    })
    .to_string();
    let (w_code, _, w_err) = run_bin(&["_sync-worker"], &env_vars, Some(&worker_stdin))?;
    check_eq(
        &w_code,
        &0,
        &format!("_sync-worker exits 0 (stderr={w_err})"),
    )?;
    check(
        claude_file.exists(),
        "_sync-worker created Claude peer file",
    )?;
    check(
        resolve_canonical_session_id(&sync_state, Harness::Codex, "codex-cli-w1").is_some(),
        "_sync-worker recorded canonical session binding",
    )?;

    // In-process run_cli verification for help & version
    let mut buf_io = Io::buffered(EnvMap::new(), tmp.path.clone(), 1);
    let (ver_rc, _, _) = run_cli(&["--version".to_owned()], &mut buf_io, "")?;
    check_eq(&ver_rc, &0, "in-process --version exits 0")?;
    check(
        !buf_io.lines.is_empty(),
        "in-process --version captures line",
    )?;
    Ok(())
}

/// Stands in for `claude plugin marketplace ...` as Claude Code records declarations: a user-scope add writes the
/// source path into `$CLAUDE_CONFIG_DIR/settings.json`, a local-scope add into `$PWD/.claude/settings.local.json`,
/// and a user-scope remove clears the user declaration.
#[cfg(unix)]
const CLAUDE_STAND_IN: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$CLAUDE_CONFIG_DIR/calls.log"
if [ "$1 $2 $3" = "plugin marketplace add" ]; then
  if [ "$5 $6" = "--scope local" ]; then
    mkdir -p .claude
    printf '{"extraKnownMarketplaces":{"hookloom":{"source":{"source":"directory","path":"%s"}}}}\n' "$4" > .claude/settings.local.json
  else
    printf '{"extraKnownMarketplaces":{"hookloom":{"source":{"source":"directory","path":"%s"}}}}\n' "$4" > "$CLAUDE_CONFIG_DIR/settings.json"
  fi
elif [ "$1 $2 $3 $4 $5 $6" = "plugin marketplace remove hookloom --scope user" ]; then
  printf '{"enabledPlugins":{},"extraKnownMarketplaces":{}}\n' > "$CLAUDE_CONFIG_DIR/settings.json"
fi
exit 0
"#;

/// `~/.claude/settings.json` is shared between machines, so `setup` must never leave the local marketplace's
/// machine-specific path in it, whether the file held one from an earlier release or not.
#[cfg(unix)]
#[test]
fn setup_keeps_a_local_marketplace_path_out_of_the_synced_claude_settings() -> TestResult {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new("claude-local-scope")?;
    let bin = tmp.path.join("bin");
    fs::create_dir_all(&bin)?;
    let claude = bin.join("claude");
    fs::write(&claude, CLAUDE_STAND_IN)?;
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755))?;
    let package = tmp.path.join("package");
    fs::create_dir_all(package.join(".claude-plugin"))?;
    fs::write(package.join(".claude-plugin/marketplace.json"), "{}")?;
    let source = package.to_string_lossy().into_owned();
    let claude_dir = tmp.path.join("claude");
    fs::create_dir_all(&claude_dir)?;
    let xdg = tmp.path.join("xdg");
    for earlier in [false, true] {
        let settings = claude_dir.join("settings.json");
        fs::write(
            &settings,
            if earlier {
                format!(
                    "{{\"extraKnownMarketplaces\":{{\"hookloom\":{{\"source\":{{\"source\":\"directory\",\"path\":\"{source}\"}}}}}}}}\n"
                )
            } else {
                "{}\n".to_owned()
            },
        )?;
        let env = vec![
            (
                "PATH".to_owned(),
                format!("{}:/usr/bin:/bin", bin.display()),
            ),
            ("HOME".to_owned(), tmp.path.to_string_lossy().into_owned()),
            (
                "CLAUDE_CONFIG_DIR".to_owned(),
                claude_dir.to_string_lossy().into_owned(),
            ),
            (
                "XDG_CONFIG_HOME".to_owned(),
                xdg.to_string_lossy().into_owned(),
            ),
            (
                "HOOKLOOM_REGISTRY".to_owned(),
                tmp.path
                    .join("registry.json")
                    .to_string_lossy()
                    .into_owned(),
            ),
        ];
        let (code, out, err) = run_bin(
            &["setup", "--harness", "claude", "--source", &source],
            &env,
            None,
        )?;
        check_eq(
            &code,
            &0,
            &format!("setup exit (earlier declaration: {earlier}): {out}{err}"),
        )?;
        let synced = fs::read_to_string(&settings)?;
        check(
            !synced.contains(&source),
            &format!(
                "synced settings.json still names {source} (earlier declaration: {earlier}): {synced}"
            ),
        )?;
        let local = fs::read_to_string(xdg.join("hookloom/.claude/settings.local.json"))?;
        check(
            local.contains(&source),
            "the declaration lives in hookloom's own local settings",
        )?;
    }
    Ok(())
}

#[test]
fn dispatch_bounds_an_oversized_registry_error() -> Result<(), Box<dyn std::error::Error>> {
    let directory = std::env::temp_dir().join(format!(
        "hookloom-cli-registry-error-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory)?;
    let registry = directory.join("registry.json");
    let key = "x".repeat(20_000);
    std::fs::write(&registry, format!(r#"{{"hooks": {{}}, "{key}": 1}}"#))?;
    let mut io = hookloom_cli::commands::Io::stdio();
    io.env.insert(
        "HOOKLOOM_REGISTRY".to_owned(),
        registry.to_string_lossy().into_owned(),
    );
    io.env.insert(
        "HOOKLOOM_CACHE_DIR".to_owned(),
        directory.join("cache").to_string_lossy().into_owned(),
    );
    let args = ["dispatch".to_owned(), "claude".to_owned()];
    let (code, stdout, stderr) = hookloom_cli::run_cli(
        &args,
        &mut io,
        r#"{"hook_event_name": "PreToolUse", "tool_name": "Bash"}"#,
    )?;
    std::fs::remove_dir_all(&directory)?;
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert!(stderr.len() < 5_000, "{} bytes", stderr.len());
    assert!(stderr.starts_with("hookloom: "), "{stderr}");
    assert!(stderr.contains("omitted"), "{stderr}");
    Ok(())
}
