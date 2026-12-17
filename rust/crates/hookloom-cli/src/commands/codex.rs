//! Codex app-server JSON-RPC client querying hook trust approvals via `hooks/list`.

use hookloom_core::error::HookloomError;
use hookloom_core::paths::EnvMap;
use hookloom_core::process_tree::stop_tree;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const RESPONSE_TIMEOUT_MS: u64 = 60_000;

/// Single hook trust status entry returned by Codex `app-server` (`hooks/list`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexHook {
    /// Internal hash key assigned by Codex.
    pub key: String,
    /// Current content hash.
    pub current_hash: String,
    /// Owning plugin identifier when installed from a plugin.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Hook event name.
    pub event_name: String,
    /// Whether the hook entry is enabled.
    pub enabled: bool,
    /// Trust decision (`trusted`, `untrusted`, etc.).
    pub trust_status: String,
}

#[derive(Debug, Deserialize)]
struct HooksListResponse {
    data: Vec<HooksListBucket>,
}

#[derive(Debug, Deserialize)]
struct HooksListBucket {
    hooks: Vec<CodexHook>,
}

struct AppServerGuard {
    child: Child,
}

impl Drop for AppServerGuard {
    fn drop(&mut self) {
        stop_tree(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn send_json(stdin: &mut ChildStdin, payload: &Value) -> Result<(), HookloomError> {
    let encoded = serde_json::to_string(payload).map_err(|err| {
        HookloomError::InvalidPayload(format!("failed serializing app-server request: {err}"))
    })?;
    writeln!(stdin, "{encoded}")?;
    stdin.flush()?;
    Ok(())
}

fn wait_response(
    rx: &mpsc::Receiver<String>,
    expected_id: u64,
    timeout: Duration,
) -> Result<Value, HookloomError> {
    loop {
        let line = rx
            .recv_timeout(timeout)
            .map_err(|_| HookloomError::Registry("Codex's app server did not answer".to_owned()))?;
        let val: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if val.get("method").is_some() {
            continue;
        }
        if val.get("id").and_then(Value::as_u64) != Some(expected_id) {
            continue;
        }
        if let Some(err) = val.get("error")
            && !err.is_null()
        {
            return Err(HookloomError::Registry(format!(
                "Codex refused the request: {err}"
            )));
        }
        return Ok(val.get("result").cloned().unwrap_or(Value::Null));
    }
}

/// Lists hooks Codex recognizes for `cwd` by running `codex app-server` over stdio.
pub fn list_hooks(
    codex_program: &Path,
    cwd: &Path,
    env: &EnvMap,
) -> Result<Vec<CodexHook>, HookloomError> {
    let ext_lower = codex_program
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let use_cmd = cfg!(windows) && matches!(ext_lower.as_str(), "cmd" | "bat");

    let mut cmd = if use_cmd {
        let mut c = Command::new(env.get("COMSPEC").map(String::as_str).unwrap_or("cmd.exe"));
        c.args([
            "/d",
            "/c",
            &format!("\"{}\" app-server", codex_program.display()),
        ]);
        c
    } else {
        let mut c = Command::new(codex_program);
        c.arg("app-server");
        c
    };

    cmd.current_dir(cwd)
        .env_clear()
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let child = cmd.spawn()?;
    let mut guard = AppServerGuard { child };
    let mut stdin = guard.child.stdin.take().ok_or_else(|| {
        HookloomError::Registry("failed opening stdin pipe to Codex app-server".to_owned())
    })?;
    let stdout = guard.child.stdout.take().ok_or_else(|| {
        HookloomError::Registry("failed opening stdout pipe from Codex app-server".to_owned())
    })?;

    let (tx, rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let timeout = Duration::from_millis(RESPONSE_TIMEOUT_MS);
    send_json(
        &mut stdin,
        &json!({ "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "hookloom", "version": "1" } } }),
    )?;
    let _ = wait_response(&rx, 1, timeout)?;
    send_json(&mut stdin, &json!({ "method": "initialized" }))?;
    send_json(
        &mut stdin,
        &json!({ "id": 2, "method": "hooks/list", "params": { "cwds": [cwd.to_string_lossy()] } }),
    )?;
    let result = wait_response(&rx, 2, timeout)?;
    drop(stdin);

    let parsed: HooksListResponse = serde_json::from_value(result).map_err(|err| {
        HookloomError::InvalidPayload(format!("unexpected Codex hooks/list payload: {err}"))
    })?;
    Ok(parsed.data.into_iter().flat_map(|b| b.hooks).collect())
}
