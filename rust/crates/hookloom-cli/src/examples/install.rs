//! Registry installer & remover for built-in `hookloom` examples.

use crate::examples::catalogue::{Example, Registration};
use crate::migrate::apply::EMPTY_REGISTRY;
use hookloom_core::error::HookloomError;
use hookloom_core::events::Harness;
use hookloom_core::files::atomic_write;
use hookloom_core::registry::check::check_registry;
use hookloom_core::registry::schema::parse_registry;
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;

fn command_line(name: &str, harness: Harness, windows: bool) -> String {
    let h = harness.as_str();
    if windows && harness != Harness::Antigravity {
        format!("& \"${{HOOKLOOM_BIN}}\" _example {name} {h}; exit $LASTEXITCODE")
    } else {
        format!("\"${{HOOKLOOM_BIN}}\" _example {name} {h}")
    }
}

fn groups_for(name: &str, reg: &Registration, windows: bool) -> Vec<Value> {
    reg.harnesses
        .iter()
        .map(|&harness| {
            let mut hook = Map::new();
            hook.insert("type".to_owned(), Value::String("command".to_owned()));
            hook.insert(
                "command".to_owned(),
                Value::String(command_line(name, harness, windows)),
            );
            hook.insert("timeout".to_owned(), json!(reg.timeout));
            if let Some(pattern) = reg.command_pattern {
                hook.insert(
                    "when".to_owned(),
                    json!({ "field": "command", "pattern": pattern }),
                );
            }

            let mut group = Map::new();
            group.insert("harnesses".to_owned(), json!([harness.as_str()]));
            if let Some(matcher) = reg.matcher {
                group.insert("matcher".to_owned(), Value::String(matcher.to_owned()));
            }
            group.insert("hooks".to_owned(), Value::Array(vec![Value::Object(hook)]));
            Value::Object(group)
        })
        .collect()
}

fn runs_example(group: &Value, name: &str) -> bool {
    let Some(hooks) = group
        .as_object()
        .and_then(|o| o.get("hooks"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    let legacy_needle = format!("/dist/examples/{name}.mjs\"");
    let bin_prefix = format!(" _example {name} ");
    hooks.iter().any(|h| {
        h.as_object()
            .and_then(|o| o.get("command"))
            .and_then(Value::as_str)
            .is_some_and(|cmd| cmd.contains(&legacy_needle) || cmd.contains(&bin_prefix))
    })
}

fn without(events: &Map<String, Value>, name: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for (event, val) in events {
        let Some(groups) = val.as_array() else {
            out.insert(event.clone(), val.clone());
            continue;
        };
        let kept: Vec<Value> = groups
            .iter()
            .filter(|g| !runs_example(g, name))
            .cloned()
            .collect();
        if !kept.is_empty() {
            out.insert(event.clone(), Value::Array(kept));
        }
    }
    out
}

fn rewrite(
    path: &Path,
    change: impl FnOnce(&Map<String, Value>) -> Map<String, Value>,
) -> Result<(), HookloomError> {
    let raw = if path.exists() {
        fs::read_to_string(path)?
    } else {
        EMPTY_REGISTRY.to_owned()
    };
    let parsed: Value = serde_json::from_str(&raw).map_err(|err| {
        HookloomError::Registry(format!("{}: invalid JSON: {err}", path.display()))
    })?;
    let mut root = match parsed {
        Value::Object(map) => map,
        _ => {
            return Err(HookloomError::Registry(format!(
                "{} does not hold a JSON object",
                path.display()
            )));
        }
    };
    let next_val = if let Some(Value::Object(hooks)) = root.get("hooks") {
        let next_hooks = change(hooks);
        root.insert("hooks".to_owned(), Value::Object(next_hooks));
        Value::Object(root)
    } else {
        Value::Object(change(&root))
    };

    let validated = parse_registry(&next_val)?;
    let problems = check_registry(&validated, &Harness::ALL);
    if !problems.is_empty() {
        let detail = problems
            .iter()
            .map(|p| format!("{}: {}", p.event, p.message))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(HookloomError::Registry(format!(
            "the registry would not run: {detail}"
        )));
    }

    let serialized = serde_json::to_string_pretty(&next_val).map_err(|err| {
        HookloomError::InvalidPayload(format!("failed serializing registry: {err}"))
    })?;
    atomic_write(path, &format!("{serialized}\n"))?;
    Ok(())
}

/// Inserts or replaces all matcher groups for `example` in the registry at `path`.
pub fn add_example(path: &Path, example: &Example, windows: bool) -> Result<(), HookloomError> {
    rewrite(path, |events| {
        let mut next = without(events, example.name);
        for reg in example.registrations {
            let mut existing = next
                .get(reg.event)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            existing.extend(groups_for(example.name, reg, windows));
            next.insert(reg.event.to_owned(), Value::Array(existing));
        }
        next
    })
}

/// Removes any matcher groups registered for example `name` from `path`.
pub fn remove_example(path: &Path, name: &str) -> Result<(), HookloomError> {
    rewrite(path, |events| without(events, name))
}
