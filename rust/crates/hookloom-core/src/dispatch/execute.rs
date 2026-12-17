//! Foreground/background command and HTTP webhook handler execution.

use crate::dispatch::command_line::{Invocation, Platform, invocation};
use crate::dispatch::result::HookResult;
use crate::events::Harness;
use crate::paths::EnvMap;
use crate::process_tree::stop_tree;
use crate::registry::schema::{CommandHandler, Handler, HttpHandler};
use regex::Regex;
use serde_json::Value;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::thread;
use std::time::{Duration, Instant};

const TIMED_OUT_CODE: i32 = 124;
const NOT_STARTED_CODE: i32 = 127;

static ALLOWED_ENV_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?").ok());

/// Handler invocation parameters passed to [`execute`].
#[derive(Debug, Clone)]
pub struct Execution<'a> {
    /// Invoking harness.
    pub harness: Harness,
    /// JSON input serialized for stdin or POST body.
    pub input: &'a str,
    /// Merged environment variables (`registry.env` -> `group.env` -> `handler.env`).
    pub env: &'a EnvMap,
    /// Full base environment of the dispatcher process.
    pub base_env: &'a EnvMap,
    /// Configured timeout budget in seconds.
    pub timeout_seconds: f64,
}

fn merged_env(exec: &Execution<'_>) -> EnvMap {
    let mut out = exec.base_env.clone();
    for (k, v) in exec.env {
        out.insert(k.clone(), v.clone());
    }
    out
}

fn spawn_configured(inv: &Invocation, env: &EnvMap, background: bool) -> Command {
    let mut cmd = Command::new(&inv.program);
    cmd.args(&inv.args);
    cmd.env_clear();
    cmd.envs(env);
    cmd.stdin(Stdio::piped());
    if background {
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::null());
    } else {
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

fn run_in_background(inv: &Invocation, exec: &Execution<'_>, env: &EnvMap) -> HookResult {
    let mut child = match spawn_configured(inv, env, true).spawn() {
        Ok(c) => c,
        Err(err) => {
            return HookResult {
                code: NOT_STARTED_CODE,
                stdout: String::new(),
                stderr: format!("{err}\n"),
                failed: true,
                timed_out: false,
            };
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(exec.input.as_bytes());
    }
    HookResult::silent()
}

fn run_to_completion(
    inv: &Invocation,
    exec: &Execution<'_>,
    env: &EnvMap,
    description: &str,
) -> HookResult {
    let mut child = match spawn_configured(inv, env, false).spawn() {
        Ok(c) => c,
        Err(err) => {
            return HookResult {
                code: NOT_STARTED_CODE,
                stdout: String::new(),
                stderr: format!("{err}\n"),
                failed: true,
                timed_out: false,
            };
        }
    };
    let pid = child.id();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    if let Some(mut stdin) = child.stdin.take() {
        let input_bytes = exec.input.as_bytes().to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&input_bytes);
        });
    }
    let out_handle = thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });

    let timeout = Duration::from_secs_f64(exec.timeout_seconds.max(0.001));
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let exit_status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    stop_tree(pid);
                    let _ = child.kill();
                    break child.wait().ok();
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => break None,
        }
    };

    let stdout_bytes = out_handle.join().unwrap_or_default();
    let stderr_bytes = err_handle.join().unwrap_or_default();
    let errors = String::from_utf8_lossy(&stderr_bytes).into_owned();
    let raw_code = exit_status.and_then(|s| s.code());
    let code = if timed_out {
        TIMED_OUT_CODE
    } else {
        raw_code.unwrap_or(1)
    };
    let stderr = if timed_out {
        format!(
            "{errors}Hook command timed out after {} seconds: {description}\n",
            exec.timeout_seconds
        )
    } else {
        errors
    };
    let failed = timed_out || raw_code.is_none() || raw_code == Some(NOT_STARTED_CODE);

    HookResult {
        code,
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr,
        failed,
        timed_out,
    }
}

fn expand_allowed(value: &str, allowed: &[String], env: &EnvMap) -> String {
    let Some(re) = ALLOWED_ENV_RE.as_ref() else {
        return value.to_owned();
    };
    re.replace_all(value, |caps: &regex::Captures<'_>| {
        let name = caps.get(1).map_or("", |m| m.as_str());
        if allowed.iter().any(|a| a == name) {
            env.get(name).map_or("", String::as_str)
        } else {
            ""
        }
    })
    .into_owned()
}

fn is_json_object(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|v| v.is_object())
}

fn post_http(handler: &HttpHandler, exec: &Execution<'_>) -> HookResult {
    let env = merged_env(exec);
    let failure = |stderr: String, timed_out: bool| HookResult {
        code: 1,
        stdout: String::new(),
        stderr: format!("{stderr}\n"),
        failed: true,
        timed_out,
    };

    let timeout = Duration::from_secs_f64(exec.timeout_seconds.max(0.001));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into();

    let mut req = agent
        .post(&handler.url)
        .header("Content-Type", "application/json");
    let allowed = handler.allowed_env_vars.as_deref().unwrap_or(&[]);
    if let Some(ref headers) = handler.headers {
        for (k, v) in headers {
            req = req.header(k, &expand_allowed(v, allowed, &env));
        }
    }
    let response = match req.send(exec.input) {
        Ok(resp) => resp,
        Err(err) => {
            let timed_out = matches!(err, ureq::Error::Timeout(_));
            return failure(format!("HTTP hook request failed: {err}"), timed_out);
        }
    };
    let status = response.status().as_u16();
    let body = match response.into_body().read_to_string() {
        Ok(text) => text,
        Err(err) => {
            let timed_out = matches!(err, ureq::Error::Timeout(_));
            return failure(format!("HTTP hook request failed: {err}"), timed_out);
        }
    };
    if !(200..=299).contains(&status) {
        return failure(format!("HTTP hook returned status {status}"), false);
    }
    if body.trim().is_empty() {
        return HookResult::silent();
    }
    if !is_json_object(&body) {
        return failure("HTTP hook response is not a JSON object".to_owned(), false);
    }
    HookResult {
        stdout: body,
        ..HookResult::silent()
    }
}

fn run_command(handler: &CommandHandler, exec: &Execution<'_>) -> HookResult {
    let env = merged_env(exec);
    let platform = Platform {
        windows: cfg!(windows),
        env: &env,
    };
    let inv = match invocation(exec.harness, handler, &platform) {
        Ok(i) => i,
        Err(err) => {
            return HookResult {
                code: NOT_STARTED_CODE,
                stdout: String::new(),
                stderr: format!("{err}\n"),
                failed: true,
                timed_out: false,
            };
        }
    };
    if handler.async_mode == Some(true) {
        run_in_background(&inv, exec, &env)
    } else {
        run_to_completion(&inv, exec, &env, &handler.command)
    }
}

/// Executes one matched handler synchronously or asynchronously and returns its [`HookResult`].
#[must_use]
pub fn execute(handler: &Handler, exec: &Execution<'_>) -> HookResult {
    match handler {
        Handler::Command(cmd) => run_command(cmd, exec),
        Handler::Http(http) => post_http(http, exec),
    }
}
