//! SHA-256 memoized registry loader.

use crate::dispatch::state::sha256_hex;
use crate::error::HookloomError;
use crate::events::Harness;
use crate::files::atomic_write;
use crate::registry::check::check_registry;
use crate::registry::schema::{Registry, parse_registry};
use serde_json::Value;
use std::fs;
use std::path::Path;

const MEMO_PREFIX: &str = "registry-";

fn validate_registry(text: &str, path: &Path) -> Result<Registry, HookloomError> {
    let val: Value = serde_json::from_str(text).map_err(|err| {
        HookloomError::Registry(format!("{}: invalid JSON: {err}", path.display()))
    })?;
    let registry = parse_registry(&val)?;
    let problems = check_registry(&registry, &Harness::ALL);
    if !problems.is_empty() {
        let detail = problems
            .iter()
            .map(|p| format!("{} {}: {}", p.harness, p.event, p.message))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(HookloomError::Registry(format!(
            "{} cannot run:\n{detail}",
            path.display()
        )));
    }
    Ok(registry)
}

fn forget_others(directory: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with(MEMO_PREFIX) && name_str != keep {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Loads, validates, and caches the validated [`Registry`] keyed by crate version and raw content hash.
pub fn load_registry(path: &Path, cache_dir: &Path) -> Result<Registry, HookloomError> {
    let text = fs::read_to_string(path)?;
    let key_input = format!("{}\0{text}", env!("CARGO_PKG_VERSION"));
    let name = format!("{MEMO_PREFIX}{}.memo", sha256_hex(key_input.as_bytes()));
    let memo = cache_dir.join(&name);

    if let Ok(memo_text) = fs::read_to_string(&memo)
        && let Ok(remembered) = serde_json::from_str::<Registry>(&memo_text)
    {
        return Ok(remembered);
    }

    let registry = validate_registry(&text, path)?;
    if let Ok(serialized) = serde_json::to_string(&registry) {
        let _ = atomic_write(&memo, &serialized);
        forget_others(cache_dir, &name);
    }
    Ok(registry)
}
