//! Decides which native hooks the dispatcher can run identically and which stay in native settings.

use fluent_uri::Uri;
use hookloom_core::error::HookloomError;
use hookloom_core::events::{Harness, event_contract};
use hookloom_core::registry::check::check_registry;
use hookloom_core::registry::schema::parse_registry;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Events inside Antigravity `hooks.json` structured as matcher-group arrays rather than flat handler lists.
pub const ANTIGRAVITY_GROUP_EVENTS: [&str; 2] = ["PreToolUse", "PostToolUse"];

const DESCRIPTION_LENGTH: usize = 80;
const MODEL_EVENTS: [&str; 2] = ["PreModelSwitch", "PostModelSwitch"];

/// A normalized registry group ready to move into `hookloom`'s registry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Moved {
    /// Lifecycle event name.
    pub event: String,
    /// Normalized JSON group object preserving original registry representation.
    pub group: Value,
}

/// Redacted summary of a native handler that cannot move cleanly into `hookloom`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staying {
    /// Lifecycle event or hook block name.
    pub event: String,
    /// Handler summary omitting headers, arguments, and URL paths.
    pub handler: String,
    /// Explanation why the handler must stay in native settings.
    pub reason: String,
}

/// Planned migration output for one harness's native hook configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct HarnessPlan {
    /// Handlers that can move safely to the `hookloom` registry.
    pub moved: Vec<Moved>,
    /// Handlers remaining in the native settings file with reasons.
    pub staying: Vec<Staying>,
    /// Updated native `hooks` (or Antigravity top-level) map after removing moved handlers.
    pub remaining: Map<String, Value>,
}

/// Returns a human description of `handler` without leaking headers, arguments, or URL paths.
#[must_use]
pub fn describe_handler(handler: &Value) -> String {
    let Some(obj) = handler.as_object() else {
        return "unreadable handler".to_owned();
    };
    let kind = obj
        .get("type")
        .map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Null => "undefined".to_owned(),
            other => other.to_string(),
        })
        .unwrap_or_else(|| "undefined".to_owned());

    if let Some(cmd) = obj.get("command").and_then(Value::as_str) {
        return if cmd.chars().count() > DESCRIPTION_LENGTH {
            let truncated: String = cmd.chars().take(DESCRIPTION_LENGTH).collect();
            format!("{truncated}...")
        } else {
            cmd.to_owned()
        };
    }
    if let Some(url) = obj.get("url").and_then(Value::as_str) {
        if let Ok(parsed) = Uri::parse(url)
            && let Some(host) = parsed.authority().map(|a| a.host())
            && !host.is_empty()
        {
            return format!("{kind} hook to {host}");
        }
        return format!("{kind} hook");
    }
    format!("{kind} hook")
}

fn convert_handler(
    harness: Harness,
    event: &str,
    matcher: Option<&str>,
    handler: &Value,
) -> Result<Value, String> {
    let Some(contract) = event_contract(harness, event) else {
        return Err(format!("hookloom does not know a {harness} {event} event"));
    };
    let Some(obj) = handler.as_object() else {
        return Err("the handler is not an object".to_owned());
    };
    let mut normalized = obj.clone();
    if harness == Harness::Antigravity && !normalized.contains_key("type") {
        normalized.insert("type".to_owned(), Value::String("command".to_owned()));
    }
    let kind = normalized.get("type").and_then(Value::as_str);
    if !matches!(kind, Some("command" | "http")) {
        return Err("hookloom runs command and HTTP hooks only".to_owned());
    }
    if normalized.get("asyncRewake").and_then(Value::as_bool) == Some(true) {
        return Err("asyncRewake wakes the session later, which a dispatcher cannot do".to_owned());
    }
    let compared = match (contract.match_field, matcher) {
        (Some(_), Some(m)) if !m.is_empty() => Some(m),
        _ => None,
    };
    if compared.is_some() && MODEL_EVENTS.contains(&event) {
        return Err(
            "Claude Code compares a model matcher with a canonical name the hook input does not carry"
                .to_owned(),
        );
    }

    let mut group_obj = Map::new();
    group_obj.insert("harnesses".to_owned(), json!([harness.as_str()]));
    if let Some(m) = compared {
        group_obj.insert("matcher".to_owned(), Value::String(m.to_owned()));
    }
    group_obj.insert(
        "hooks".to_owned(),
        Value::Array(vec![Value::Object(normalized)]),
    );
    let candidate = Value::Object(group_obj);

    let registry =
        parse_registry(&json!({ "hooks": { event: [candidate.clone()] } })).map_err(|_| {
            let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
            if harness == Harness::Antigravity && !obj.contains_key("type") {
                keys.insert(0, "type");
            }
            format!(
                "it has a field or value the registry cannot hold (fields: {})",
                keys.join(", ")
            )
        })?;

    let problems = check_registry(&registry, &[harness]);
    if let Some(first) = problems.first() {
        return Err(first.message.clone());
    }
    Ok(candidate)
}

fn merge_accepted_groups(accepted: &[Value]) -> Option<Value> {
    let first = accepted.first()?.as_object()?.clone();
    let mut hooks = Vec::new();
    for item in accepted {
        if let Some(arr) = item
            .as_object()
            .and_then(|o| o.get("hooks"))
            .and_then(Value::as_array)
        {
            hooks.extend(arr.iter().cloned());
        }
    }
    let mut merged = first;
    merged.insert("hooks".to_owned(), Value::Array(hooks));
    Some(Value::Object(merged))
}

struct GroupPlan {
    moved: Option<Moved>,
    staying: Vec<Staying>,
    kept: Option<Value>,
}

fn plan_group(harness: Harness, event: &str, value: &Value) -> GroupPlan {
    let Some(raw) = value.as_object() else {
        return GroupPlan {
            moved: None,
            staying: vec![Staying {
                event: event.to_owned(),
                handler: "matcher group".to_owned(),
                reason: "it has fields hookloom does not know".to_owned(),
            }],
            kept: Some(value.clone()),
        };
    };
    let matcher = raw.get("matcher");
    let matcher_str = match matcher {
        None => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => {
            return GroupPlan {
                moved: None,
                staying: vec![Staying {
                    event: event.to_owned(),
                    handler: "matcher group".to_owned(),
                    reason: "it has fields hookloom does not know".to_owned(),
                }],
                kept: Some(value.clone()),
            };
        }
    };
    let Some(hooks_arr) = raw.get("hooks").and_then(Value::as_array) else {
        return GroupPlan {
            moved: None,
            staying: vec![Staying {
                event: event.to_owned(),
                handler: "matcher group".to_owned(),
                reason: "it has fields hookloom does not know".to_owned(),
            }],
            kept: Some(value.clone()),
        };
    };
    let unknown_key = raw.keys().any(|k| k != "matcher" && k != "hooks");
    if unknown_key {
        return GroupPlan {
            moved: None,
            staying: vec![Staying {
                event: event.to_owned(),
                handler: "matcher group".to_owned(),
                reason: "it has fields hookloom does not know".to_owned(),
            }],
            kept: Some(value.clone()),
        };
    }

    let mut staying = Vec::new();
    let mut accepted = Vec::new();
    let mut rest = Vec::new();
    for handler in hooks_arr {
        match convert_handler(harness, event, matcher_str, handler) {
            Ok(group) => accepted.push(group),
            Err(reason) => {
                staying.push(Staying {
                    event: event.to_owned(),
                    handler: describe_handler(handler),
                    reason,
                });
                rest.push(handler.clone());
            }
        }
    }
    let moved = merge_accepted_groups(&accepted).map(|group| Moved {
        event: event.to_owned(),
        group,
    });
    let kept = if rest.is_empty() {
        None
    } else {
        let mut kept_obj = raw.clone();
        kept_obj.insert("hooks".to_owned(), Value::Array(rest));
        Some(Value::Object(kept_obj))
    };
    GroupPlan {
        moved,
        staying,
        kept,
    }
}

struct FlatPlan {
    moved: Option<Moved>,
    staying: Vec<Staying>,
    kept: Vec<Value>,
}

fn plan_antigravity_flat(event: &str, handlers: &[Value]) -> FlatPlan {
    let mut staying = Vec::new();
    let mut accepted = Vec::new();
    let mut kept = Vec::new();
    for handler in handlers {
        match convert_handler(Harness::Antigravity, event, None, handler) {
            Ok(group) => accepted.push(group),
            Err(reason) => {
                staying.push(Staying {
                    event: event.to_owned(),
                    handler: describe_handler(handler),
                    reason,
                });
                kept.push(handler.clone());
            }
        }
    }
    let moved = merge_accepted_groups(&accepted).map(|group| Moved {
        event: event.to_owned(),
        group,
    });
    FlatPlan {
        moved,
        staying,
        kept,
    }
}

struct AntigravityHookPlan {
    moved: Vec<Moved>,
    staying: Vec<Staying>,
    kept: Option<Value>,
}

fn plan_antigravity_hook(name: &str, spec: &Value) -> Result<AntigravityHookPlan, HookloomError> {
    let Some(obj) = spec.as_object() else {
        return Ok(AntigravityHookPlan {
            moved: Vec::new(),
            staying: vec![Staying {
                event: name.to_owned(),
                handler: "hook spec".to_owned(),
                reason: "it is not a JSON object".to_owned(),
            }],
            kept: Some(spec.clone()),
        });
    };
    if obj.get("enabled").and_then(Value::as_bool) == Some(false) {
        return Ok(AntigravityHookPlan {
            moved: Vec::new(),
            staying: vec![Staying {
                event: name.to_owned(),
                handler: "hook spec".to_owned(),
                reason: "the hook is disabled".to_owned(),
            }],
            kept: Some(spec.clone()),
        });
    }

    let mut moved = Vec::new();
    let mut staying = Vec::new();
    let mut remaining_events = Map::new();
    for (event, value) in obj {
        if event == "enabled" {
            continue;
        }
        let Some(entries) = value.as_array() else {
            return Err(HookloomError::Registry(format!(
                "antigravity {name}.{event} is not a list"
            )));
        };
        if ANTIGRAVITY_GROUP_EVENTS.contains(&event.as_str()) {
            let mut kept_groups = Vec::new();
            for entry in entries {
                let gp = plan_group(Harness::Antigravity, event, entry);
                if let Some(m) = gp.moved {
                    moved.push(m);
                }
                staying.extend(gp.staying);
                if let Some(k) = gp.kept {
                    kept_groups.push(k);
                }
            }
            if !kept_groups.is_empty() {
                remaining_events.insert(event.clone(), Value::Array(kept_groups));
            }
        } else {
            let fp = plan_antigravity_flat(event, entries);
            if let Some(m) = fp.moved {
                moved.push(m);
            }
            staying.extend(fp.staying);
            if !fp.kept.is_empty() {
                remaining_events.insert(event.clone(), Value::Array(fp.kept));
            }
        }
    }
    let kept = if remaining_events.is_empty() {
        None
    } else {
        let mut out = Map::new();
        if obj.get("enabled").and_then(Value::as_bool) == Some(true) {
            out.insert("enabled".to_owned(), Value::Bool(true));
        }
        for (k, v) in remaining_events {
            out.insert(k, v);
        }
        Some(Value::Object(out))
    };
    Ok(AntigravityHookPlan {
        moved,
        staying,
        kept,
    })
}

/// Plans migrating one harness's native `hooks` configuration into `hookloom`.
pub fn plan_import(
    harness: Harness,
    hooks: &Map<String, Value>,
) -> Result<HarnessPlan, HookloomError> {
    if harness == Harness::Antigravity {
        let mut moved = Vec::new();
        let mut staying = Vec::new();
        let mut remaining = Map::new();
        for (name, spec) in hooks {
            let hp = plan_antigravity_hook(name, spec)?;
            moved.extend(hp.moved);
            staying.extend(hp.staying);
            if let Some(kept_val) = hp.kept {
                remaining.insert(name.clone(), kept_val);
            }
        }
        return Ok(HarnessPlan {
            moved,
            staying,
            remaining,
        });
    }

    let mut moved = Vec::new();
    let mut staying = Vec::new();
    let mut remaining = Map::new();
    for (event, value) in hooks {
        let Some(groups) = value.as_array() else {
            return Err(HookloomError::Registry(format!(
                "{harness} {event} is not a list of matcher groups"
            )));
        };
        let mut kept_groups = Vec::new();
        for group in groups {
            let gp = plan_group(harness, event, group);
            if let Some(m) = gp.moved {
                moved.push(m);
            }
            staying.extend(gp.staying);
            if let Some(k) = gp.kept {
                kept_groups.push(k);
            }
        }
        if !kept_groups.is_empty() {
            remaining.insert(event.clone(), Value::Array(kept_groups));
        }
    }
    Ok(HarnessPlan {
        moved,
        staying,
        remaining,
    })
}
