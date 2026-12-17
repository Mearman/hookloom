//! Pure-Rust end-to-end plugin round-trip probe executed by `hookloom status`.

use crate::commands::harnesses::InstalledPlugin;
use hookloom_core::dispatch::command_line::{Platform, claude_uses_powershell, invocation};
use hookloom_core::error::HookloomError;
use hookloom_core::events::Harness;
use hookloom_core::paths::EnvMap;
use hookloom_core::registry::schema::{CommandHandler, CommonHandlerFields};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static PROBE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbeHandlerEntry {
    command: String,
    #[serde(default)]
    command_windows: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StandardHooksRoot {
    hooks: BTreeMap<String, Vec<StandardHooksGroup>>,
}

#[derive(Debug, Deserialize)]
struct StandardHooksGroup {
    hooks: Vec<ProbeHandlerEntry>,
}

#[derive(Debug, Deserialize)]
struct AntigravityHooksRoot {
    hookloom: BTreeMap<String, Vec<AntigravityEntry>>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AntigravityEntry {
    Group { hooks: Vec<ProbeHandlerEntry> },
    Flat(ProbeHandlerEntry),
}

struct ProbeDir(PathBuf);

impl ProbeDir {
    fn create() -> Result<Self, HookloomError> {
        let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("hookloom-status-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for ProbeDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn entry_handler(
    harness: Harness,
    plugin_dir: &Path,
    probe_event: &str,
) -> Result<Option<ProbeHandlerEntry>, HookloomError> {
    if harness == Harness::Antigravity {
        let raw = fs::read_to_string(plugin_dir.join("hooks.json"))?;
        let parsed: AntigravityHooksRoot = serde_json::from_str(&raw).map_err(|err| {
            HookloomError::Registry(format!("invalid installed Antigravity hooks.json: {err}"))
        })?;
        return Ok(parsed
            .hookloom
            .get(probe_event)
            .and_then(|v| v.first())
            .and_then(|e| match e {
                AntigravityEntry::Flat(h) => Some(ProbeHandlerEntry {
                    command: h.command.clone(),
                    command_windows: h.command_windows.clone(),
                }),
                AntigravityEntry::Group { hooks } => hooks.first().map(|h| ProbeHandlerEntry {
                    command: h.command.clone(),
                    command_windows: h.command_windows.clone(),
                }),
            }));
    }

    let file = match harness {
        Harness::Claude => "hooks.json",
        Harness::Codex => "codex.json",
        Harness::Antigravity => "hooks.json",
    };
    let raw = fs::read_to_string(plugin_dir.join("hooks").join(file))?;
    let parsed: StandardHooksRoot = serde_json::from_str(&raw)
        .map_err(|err| HookloomError::Registry(format!("invalid installed {file}: {err}")))?;
    Ok(parsed
        .hooks
        .get(probe_event)
        .and_then(|groups| groups.first())
        .and_then(|g| g.hooks.first())
        .map(|h| ProbeHandlerEntry {
            command: h.command.clone(),
            command_windows: h.command_windows.clone(),
        }))
}

fn as_handed_to_shell(
    harness: Harness,
    command: &str,
    root: &str,
    platform: &Platform<'_>,
) -> String {
    match harness {
        Harness::Codex => command.replace("${PLUGIN_ROOT}", &root.replace('\\', "/")),
        Harness::Antigravity => command.to_owned(),
        Harness::Claude => {
            if claude_uses_powershell(platform) {
                command.replace("${CLAUDE_PLUGIN_ROOT}", "${env:CLAUDE_PLUGIN_ROOT}")
            } else {
                command.to_owned()
            }
        }
    }
}

/// Runs the installed plugin hook entry once against a temporary registry whose pure-OS probe creates a marker file.
pub fn round_trip(
    harness: Harness,
    plugin: &InstalledPlugin,
    env: &EnvMap,
) -> Result<(), HookloomError> {
    let dir = ProbeDir::create()?;
    let probe_event = if harness == Harness::Antigravity {
        "PreInvocation"
    } else {
        "UserPromptSubmit"
    };
    let marker = dir.0.join("ran");
    let probe_cmd = if cfg!(windows) {
        format!("cmd /d /c \"echo ran > \\\"{}\\\"\"", marker.display())
    } else {
        format!(
            "printf ran > '{}'",
            marker.to_string_lossy().replace('\'', "'\\''")
        )
    };

    let registry = dir.0.join("registry.json");
    fs::write(
        &registry,
        json!({
            probe_event: [{
                "harnesses": [harness.as_str()],
                "command": probe_cmd
            }]
        })
        .to_string(),
    )?;

    let handler = entry_handler(harness, &plugin.directory, probe_event)?.ok_or_else(|| {
        HookloomError::Registry("the installed plugin has no prompt hook entry".to_owned())
    })?;

    let plugin_dir_str = plugin.directory.to_string_lossy().into_owned();
    let mut child_env = env.clone();
    child_env.insert(
        "HOOKLOOM_REGISTRY".to_owned(),
        registry.to_string_lossy().into_owned(),
    );
    child_env.insert(
        "HOOKLOOM_CACHE_DIR".to_owned(),
        dir.0.join("cache").to_string_lossy().into_owned(),
    );
    child_env.insert("CLAUDE_PLUGIN_ROOT".to_owned(), plugin_dir_str.clone());
    child_env.insert("PLUGIN_ROOT".to_owned(), plugin_dir_str.clone());
    if let Ok(exe) = std::env::current_exe() {
        child_env.insert(
            "HOOKLOOM_BIN".to_owned(),
            exe.to_string_lossy().into_owned(),
        );
    }

    let windows = cfg!(windows);
    let platform = Platform {
        windows,
        env: &child_env,
    };
    let configured = if windows {
        handler
            .command_windows
            .as_deref()
            .unwrap_or(&handler.command)
    } else {
        handler.command.as_str()
    };
    let resolved_cmd = as_handed_to_shell(harness, configured, &plugin_dir_str, &platform);
    let inv = invocation(
        harness,
        &CommandHandler {
            command: resolved_cmd,
            args: None,
            command_windows: None,
            shell: None,
            async_mode: None,
            async_rewake: None,
            additional_context_limit: None,
            common: CommonHandlerFields::default(),
        },
        &platform,
    )?;

    let mut cmd = Command::new(&inv.program);
    cmd.args(&inv.args)
        .current_dir(&plugin.directory)
        .env_clear()
        .envs(&child_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    let input = if harness == Harness::Antigravity {
        json!({
            "hookEventName": "PreInvocation",
            "invocationNum": 0,
            "initialNumSteps": 0,
            "lastUserInput": "hookloom status",
            "cwd": dir.0.to_string_lossy()
        })
        .to_string()
    } else {
        json!({
            "hook_event_name": probe_event,
            "prompt": "hookloom status"
        })
        .to_string()
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    let mut err_buf = Vec::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_end(&mut err_buf);
    }
    let _ = child.wait()?;

    if !marker.exists() {
        let msg = String::from_utf8_lossy(&err_buf).trim().to_owned();
        return Err(HookloomError::Registry(if msg.is_empty() {
            "the probe hook did not run".to_owned()
        } else {
            msg
        }));
    }
    Ok(())
}
