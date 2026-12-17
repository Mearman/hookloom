//! Registry and cache path resolution matching OS XDG / AppData conventions and `agent-shim`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Key-value environment view passed to path and dispatcher functions.
pub type EnvMap = BTreeMap<String, String>;

/// Captures the current process environment into an [`EnvMap`].
#[must_use]
pub fn current_env() -> EnvMap {
    std::env::vars().collect()
}

/// Resolves the user home directory from `env` with standard OS fallbacks.
#[must_use]
pub fn home_dir(env: &EnvMap) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(p) = env.get("USERPROFILE").filter(|s| !s.is_empty()) {
            return PathBuf::from(p);
        }
        if let (Some(drive), Some(path)) = (env.get("HOMEDRIVE"), env.get("HOMEPATH")) {
            return PathBuf::from(format!("{drive}{path}"));
        }
    }
    if let Some(home) = env.get("HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(home);
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home);
    }
    #[cfg(windows)]
    if let Ok(profile) = std::env::var("USERPROFILE")
        && !profile.is_empty()
    {
        return PathBuf::from(profile);
    }
    PathBuf::from(".")
}

fn base_dir(env: &EnvMap, windows_var: &str, xdg_var: &str, fallback: &[&str]) -> PathBuf {
    let key = if cfg!(windows) { windows_var } else { xdg_var };
    if let Some(chosen) = env.get(key).filter(|s| !s.is_empty()) {
        return PathBuf::from(chosen);
    }
    let mut path = home_dir(env);
    for seg in fallback {
        path.push(seg);
    }
    path
}

/// Returns `hookloom`'s configuration directory (`$XDG_CONFIG_HOME/hookloom` or `%APPDATA%\hookloom`).
#[must_use]
pub fn configuration_directory(env: &EnvMap) -> PathBuf {
    base_dir(env, "APPDATA", "XDG_CONFIG_HOME", &[".config"]).join("hookloom")
}

/// Expands a leading `~/` against `home` (leaving `~other/...` untouched, matching JS `paths.ts`).
#[must_use]
pub fn expand_tilde(path: &str, home: &Path) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

/// Returns the registry file path (`HOOKLOOM_REGISTRY` when set, otherwise `registry.json` under configuration directory).
#[must_use]
pub fn registry_path(env: &EnvMap) -> PathBuf {
    match env.get("HOOKLOOM_REGISTRY") {
        Some(named) => expand_tilde(named, &home_dir(env)),
        None => configuration_directory(env).join("registry.json"),
    }
}

/// Returns `hookloom`'s cache/state directory (`HOOKLOOM_CACHE_DIR` or XDG/LocalAppData fallback).
#[must_use]
pub fn cache_directory(env: &EnvMap) -> PathBuf {
    if let Some(dir) = env.get("HOOKLOOM_CACHE_DIR") {
        return PathBuf::from(dir);
    }
    base_dir(env, "LOCALAPPDATA", "XDG_CACHE_HOME", &[".cache"]).join("hookloom")
}

/// Returns Claude Code's user configuration directory (`CLAUDE_CONFIG_DIR` or `~/.claude`),
/// honoring `ExaDev/agent-shim` identity isolation invariants.
#[must_use]
pub fn claude_directory(env: &EnvMap) -> PathBuf {
    match env.get("CLAUDE_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => home_dir(env).join(".claude"),
    }
}
