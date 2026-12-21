//! PATH executable discovery and timeout-bounded subprocess execution.

use hookloom_core::error::HookloomError;
use hookloom_core::paths::EnvMap;
use hookloom_core::process_tree::stop_tree;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Default timeout for setup/inspection harness CLI calls (5 minutes).
pub const COMMAND_TIMEOUT_MS: u64 = 300_000;

/// Captured subprocess exit status and streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// Process exit status (`1` on spawn error or timeout).
    pub code: i32,
    /// Decoded standard output.
    pub stdout: String,
    /// Decoded standard error (appends timeout notice on expiry).
    pub stderr: String,
}

/// Finds `name` on `PATH` (respecting `PATHEXT` on Windows), returning the first existing regular file.
#[must_use]
pub fn find_program(name: &str, env: &EnvMap) -> Option<PathBuf> {
    let windows = cfg!(windows);
    let pathext_owned = env
        .get("PATHEXT")
        .cloned()
        .unwrap_or_else(|| ".EXE;.CMD;.BAT".to_owned());
    let extensions: Vec<&str> = if windows {
        pathext_owned.split(';').collect()
    } else {
        vec![""]
    };

    let raw_path = env
        .get("PATH")
        .or_else(|| env.get("Path"))
        .map(String::as_str)
        .unwrap_or("");
    let sep = if windows { ';' } else { ':' };

    for dir in raw_path.split(sep).filter(|d| !d.is_empty()) {
        for ext in &extensions {
            let candidate = Path::new(dir).join(format!("{name}{ext}"));
            let abs = if candidate.is_absolute() {
                candidate
            } else if let Ok(cwd) = std::env::current_dir() {
                cwd.join(candidate)
            } else {
                candidate
            };
            if abs.is_file() {
                return Some(abs);
            }
        }
    }
    None
}

fn quote_batch_arg(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'_' | b'@' | b'.' | b':' | b'/' | b'\\' | b'=' | b'-')
        });
    if safe {
        arg.to_owned()
    } else {
        format!("\"{}\"", arg.replace('"', "\"\""))
    }
}

/// Runs `program` with `args` under `env`, stopping the entire process tree if `limit_ms` expires.
pub fn run_program(
    program: &Path,
    args: &[&str],
    env: &EnvMap,
    limit_ms: Option<u64>,
) -> Result<Finished, HookloomError> {
    run_program_in(program, args, env, limit_ms, None)
}

/// [`run_program`] with the working directory set to `cwd` when given, else inherited.
pub fn run_program_in(
    program: &Path,
    args: &[&str],
    env: &EnvMap,
    limit_ms: Option<u64>,
    cwd: Option<&Path>,
) -> Result<Finished, HookloomError> {
    let timeout_ms = limit_ms.unwrap_or(COMMAND_TIMEOUT_MS).max(1);
    let ext_lower = program
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let is_batch = cfg!(windows) && matches!(ext_lower.as_str(), "cmd" | "bat");

    let mut cmd = if is_batch {
        let mut line = quote_batch_arg(&program.to_string_lossy());
        for a in args {
            line.push(' ');
            line.push_str(&quote_batch_arg(a));
        }
        let mut c = Command::new(env.get("COMSPEC").map(String::as_str).unwrap_or("cmd.exe"));
        c.args(["/d", "/s", "/c", &line]);
        c
    } else {
        let mut c = Command::new(program);
        c.args(args);
        c
    };

    cmd.env_clear()
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            return Ok(Finished {
                code: 1,
                stdout: String::new(),
                stderr: format!("{err}\n"),
            });
        }
    };
    let pid = child.id();
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&[]);
    }
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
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
    let raw_err = String::from_utf8_lossy(&stderr_bytes).into_owned();
    let code = if timed_out {
        1
    } else {
        status.and_then(|s| s.code()).unwrap_or(1)
    };
    let stderr = if timed_out {
        format!(
            "{raw_err}{} timed out after {} seconds\n",
            program.display(),
            (timeout_ms as f64) / 1000.0
        )
    } else {
        raw_err
    };

    Ok(Finished {
        code,
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr,
    })
}
