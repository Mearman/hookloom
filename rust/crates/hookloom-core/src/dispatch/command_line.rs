//! Program and argv construction matching how Claude Code, Codex, and Antigravity invoke hooks.

use crate::error::HookloomError;
use crate::events::Harness;
use crate::paths::{EnvMap, home_dir};
use crate::registry::schema::{CommandHandler, ShellKind};
use std::path::Path;

/// Resolved program and argv for spawning a hook command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// Executable name or path.
    pub program: String,
    /// Arguments passed directly without further shell parsing.
    pub args: Vec<String>,
}

/// Platform environment abstraction so Unix and Windows command builders can be tested deterministically.
#[derive(Debug, Clone)]
pub struct Platform<'a> {
    /// True when building invocations for Windows.
    pub windows: bool,
    /// Environment map inspected for `SHELL`, `COMSPEC`, `PATH`, `CLAUDE_CODE_GIT_BASH_PATH`, etc.
    pub env: &'a EnvMap,
}

const GIT_BASH_INSTALLS: [&str; 2] = [
    r"C:\Program Files\Git\bin\bash.exe",
    r"C:\Program Files (x86)\Git\bin\bash.exe",
];

fn git_bash(platform: &Platform<'_>) -> Option<String> {
    if let Some(p) = platform.env.get("CLAUDE_CODE_GIT_BASH_PATH") {
        return Some(p.clone());
    }
    GIT_BASH_INSTALLS
        .iter()
        .find(|p| Path::new(p).exists())
        .map(|p| (*p).to_owned())
}

/// Whether Claude Code falls back to PowerShell (Windows without Git Bash).
#[must_use]
pub fn claude_uses_powershell(platform: &Platform<'_>) -> bool {
    platform.windows && git_bash(platform).is_none()
}

fn on_path(platform: &Platform<'_>, program: &str) -> bool {
    let raw = platform
        .env
        .get("PATH")
        .or_else(|| platform.env.get("Path"))
        .map(String::as_str)
        .unwrap_or("");
    let sep = if platform.windows { ';' } else { ':' };
    raw.split(sep)
        .filter(|dir| !dir.is_empty())
        .any(|dir| Path::new(dir).join(program).exists())
}

fn powershell(platform: &Platform<'_>, command: &str) -> Invocation {
    Invocation {
        program: if on_path(platform, "pwsh.exe") {
            "pwsh.exe".to_owned()
        } else {
            "powershell.exe".to_owned()
        },
        args: vec![
            "-NoProfile".to_owned(),
            "-Command".to_owned(),
            command.to_owned(),
        ],
    }
}

fn expand_home(command: &str, platform: &Platform<'_>) -> String {
    if let Some(rest) = command.strip_prefix("~/") {
        let home = home_dir(platform.env);
        format!("{}/{rest}", home.to_string_lossy())
    } else {
        command.to_owned()
    }
}

/// Builds the OS command [`Invocation`] matching each harness's native hook execution rules.
pub fn invocation(
    harness: Harness,
    handler: &CommandHandler,
    platform: &Platform<'_>,
) -> Result<Invocation, HookloomError> {
    if let Some(ref args) = handler.args {
        return Ok(Invocation {
            program: handler.command.clone(),
            args: args.clone(),
        });
    }
    let command = if platform.windows {
        handler
            .command_windows
            .as_deref()
            .unwrap_or(&handler.command)
    } else {
        handler.command.as_str()
    };
    if harness == Harness::Antigravity {
        if !platform.windows {
            return Ok(Invocation {
                program: "/bin/sh".to_owned(),
                args: vec!["-c".to_owned(), command.to_owned()],
            });
        }
        let comspec = platform
            .env
            .get("COMSPEC")
            .cloned()
            .unwrap_or_else(|| "cmd.exe".to_owned());
        return Ok(Invocation {
            program: comspec,
            args: vec![
                "/d".to_owned(),
                "/c".to_owned(),
                expand_home(command, platform),
            ],
        });
    }
    if handler.shell == Some(ShellKind::Powershell) {
        if !platform.windows {
            return Err(HookloomError::UnsupportedInvocation(
                "PowerShell command hooks require Windows".to_owned(),
            ));
        }
        return Ok(powershell(platform, command));
    }
    if harness == Harness::Codex {
        if platform.windows {
            return Ok(powershell(platform, command));
        }
        let shell = platform
            .env
            .get("SHELL")
            .cloned()
            .unwrap_or_else(|| "/bin/sh".to_owned());
        return Ok(Invocation {
            program: shell,
            args: vec!["-c".to_owned(), command.to_owned()],
        });
    }
    if !platform.windows {
        let prog = if handler.shell == Some(ShellKind::Bash) {
            "bash".to_owned()
        } else {
            "/bin/sh".to_owned()
        };
        return Ok(Invocation {
            program: prog,
            args: vec!["-c".to_owned(), command.to_owned()],
        });
    }
    let bash = git_bash(platform);
    if handler.shell == Some(ShellKind::Bash) {
        return Ok(Invocation {
            program: bash.unwrap_or_else(|| "bash".to_owned()),
            args: vec!["-c".to_owned(), command.to_owned()],
        });
    }
    Ok(match bash {
        Some(prog) => Invocation {
            program: prog,
            args: vec!["-c".to_owned(), command.to_owned()],
        },
        None => powershell(platform, command),
    })
}
