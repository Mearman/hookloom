//! TTL + input-glob response caching matching `src/dispatch/cache.ts`.

use crate::dispatch::payload::{Payload, named_field};
use crate::dispatch::result::HookResult;
use crate::dispatch::state::{digest, now_millis, read_record, records, write_record};
use crate::events::Harness;
use crate::paths::{EnvMap, home_dir};
use crate::registry::schema::{CacheConfig, Handler};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const MILLISECONDS_PER_SECOND: f64 = 1000.0;
const ANCESTORS_PREFIX: &str = "{chain}/";

/// Context passed into [`cached`].
#[derive(Debug, Clone)]
pub struct CacheContext<'a> {
    /// Directory storing cached handler responses.
    pub directory: &'a Path,
    /// Originating harness.
    pub harness: Harness,
    /// Lifecycle event name.
    pub event: &'a str,
    /// Hook input payload.
    pub payload: &'a Payload,
    /// Environment map for home directory resolution.
    pub env: &'a EnvMap,
}

fn self_and_ancestors(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut cur = Some(dir);
    while let Some(p) = cur {
        out.push(p.to_path_buf());
        cur = p.parent();
    }
    out
}

fn fingerprint(patterns: &[String], payload: &Payload, env: &EnvMap) -> String {
    let raw_cwd = named_field(payload, "cwd");
    let cwd_base = if raw_cwd.is_empty() { "." } else { &raw_cwd };
    let cwd = fs::canonicalize(cwd_base)
        .or_else(|_| std::env::current_dir().map(|d| d.join(cwd_base)))
        .unwrap_or_else(|_| PathBuf::from(cwd_base));
    let home = home_dir(env);

    let mut expanded = Vec::new();
    for pattern in patterns {
        if let Some(suffix) = pattern.strip_prefix(ANCESTORS_PREFIX) {
            for ancestor in self_and_ancestors(&cwd) {
                expanded.push(ancestor.join(suffix).to_string_lossy().replace('\\', "/"));
            }
        } else if pattern == "~" {
            expanded.push(home.to_string_lossy().replace('\\', "/"));
        } else if let Some(rest) = pattern.strip_prefix("~/") {
            expanded.push(home.join(rest).to_string_lossy().replace('\\', "/"));
        } else {
            expanded.push(pattern.replace('\\', "/"));
        }
    }

    let mut seen: Vec<Value> = Vec::new();
    for pattern in expanded {
        let Ok(paths) = glob::glob(&pattern) else {
            continue;
        };
        let mut matched: Vec<PathBuf> = paths.flatten().collect();
        matched.sort();
        for p in matched {
            let Ok(meta) = fs::metadata(&p) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
            seen.push(json!([p.to_string_lossy(), meta.len(), mtime_ms,]));
        }
    }
    digest(&Value::Array(seen))
}

fn entry_path(handler: &Handler, cache: &CacheConfig, context: &CacheContext<'_>) -> PathBuf {
    let mut parts: Vec<Value> = Vec::new();
    parts.push(Value::String(context.harness.as_str().to_owned()));
    parts.push(Value::String(context.event.to_owned()));
    parts.push(match handler {
        Handler::Command(cmd) => json!([cmd.command, cmd.args]),
        Handler::Http(http) => json!([http.url]),
    });
    let default_keys = ["cwd".to_owned()];
    let keys = cache.key.as_deref().unwrap_or(&default_keys);
    for name in keys {
        parts.push(Value::String(named_field(context.payload, name)));
    }
    if let Some(ref inputs) = cache.inputs {
        parts.push(Value::String(fingerprint(
            inputs,
            context.payload,
            context.env,
        )));
    }
    context
        .directory
        .join(format!("{}.json", digest(&Value::Array(parts))))
}

fn prune_expired(directory: &Path, now_ms: u64) {
    for path in records(directory) {
        let expires = read_record(&path).and_then(|r| r.get("expires_at").and_then(Value::as_f64));
        if expires.is_none_or(|exp| exp <= (now_ms as f64)) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Evaluates `run` or returns a valid cached response silently (unless `cache.replay == Some(true)`).
pub fn cached(
    handler: &Handler,
    context: &CacheContext<'_>,
    run: impl FnOnce() -> HookResult,
) -> HookResult {
    let Some(ref cache) = handler.common().cache else {
        return run();
    };
    let path = entry_path(handler, cache, context);
    let now_ms = now_millis();
    if let Some(stored) = read_record(&path)
        && let Some(expires) = stored.get("expires_at").and_then(Value::as_f64)
        && expires > (now_ms as f64)
        && let Some(stdout) = stored.get("stdout").and_then(Value::as_str)
        && let Some(stderr) = stored.get("stderr").and_then(Value::as_str)
    {
        return if cache.replay == Some(true) {
            HookResult {
                stdout: stdout.to_owned(),
                stderr: stderr.to_owned(),
                ..HookResult::silent()
            }
        } else {
            HookResult::silent()
        };
    }

    let result = run();
    if result.code == 0 {
        let expires_at = (now_ms as f64) + cache.ttl * MILLISECONDS_PER_SECOND;
        let mut rec = Map::new();
        rec.insert("expires_at".to_owned(), json!(expires_at));
        rec.insert("stdout".to_owned(), Value::String(result.stdout.clone()));
        rec.insert("stderr".to_owned(), Value::String(result.stderr.clone()));
        write_record(&path, &rec);
        prune_expired(context.directory, now_ms);
    }
    result
}
