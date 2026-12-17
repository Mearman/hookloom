//! Selects registry handlers applicable to one event occurrence.

use crate::dispatch::payload::{
    Payload, named_field, nested_string_field, string_field, tool_input,
};
use crate::dispatch::permission_rule::{
    Directories, parse_permission_rule, permission_rule_matches,
};
use crate::error::HookloomError;
use crate::events::{EventContract, Harness, event_contract};
use crate::matcher::{matches_everything, matches_matcher};
use crate::registry::schema::{Group, Handler, Registry, handlers_of};
use regex::Regex;
use serde_json::{Map, Value};

/// Handler selected for execution along with the input payload it observes and its restriction flag.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    /// Owning matcher group.
    pub group: Group,
    /// Matched handler configuration.
    pub handler: Handler,
    /// Payload passed to the handler (`Monitor` may be translated to `Bash`).
    pub input: Payload,
    /// When `true`, permission allow-decisions and `updatedInput` rewrites are stripped.
    pub restricted: bool,
}

/// Occurrence context passed to [`select_handlers`].
#[derive(Debug, Clone)]
pub struct Occurrence<'a> {
    /// Triggering harness.
    pub harness: Harness,
    /// Event name.
    pub event: &'a str,
    /// Hook input payload.
    pub payload: &'a Payload,
    /// Anchor directories for permission-rule file matching.
    pub directories: &'a Directories,
}

fn codex_aliases(tool: &str) -> &'static [&'static str] {
    match tool {
        "apply_patch" => &["Write", "Edit"],
        "spawn_agent" => &["Agent"],
        _ => &[],
    }
}

fn is_monitor_event(event: &str) -> bool {
    matches!(event, "PreToolUse" | "PermissionRequest")
}

fn is_model_event(event: &str) -> bool {
    matches!(event, "PreModelSwitch" | "PostModelSwitch")
}

fn match_values(
    harness: Harness,
    event: &str,
    field: &str,
    payload: &Payload,
) -> Result<Vec<String>, HookloomError> {
    let value = nested_string_field(payload, field).ok_or_else(|| {
        HookloomError::MissingField(format!(
            "{event} has a matcher but its input has no {field}"
        ))
    })?;
    let compared = if is_model_event(event) {
        value.strip_suffix("[1m]").unwrap_or(value)
    } else {
        value
    };
    let mut out = vec![compared.to_owned()];
    if harness == Harness::Codex && field == "tool_name" {
        for &alias in codex_aliases(compared) {
            out.push(alias.to_owned());
        }
    }
    Ok(out)
}

fn matcher_selects(
    harness: Harness,
    event: &str,
    contract: EventContract,
    matcher: &str,
    payload: &Payload,
) -> Result<bool, HookloomError> {
    if matches_everything(matcher) {
        return Ok(true);
    }
    let Some(field) = contract.match_field else {
        return Ok(true);
    };
    let owned = match_values(harness, event, field, payload)?;
    let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
    matches_matcher(harness, event, matcher, &refs)
}

fn monitor_as_bash(occurrence: &Occurrence<'_>) -> Option<Payload> {
    if occurrence.harness != Harness::Claude
        || !is_monitor_event(occurrence.event)
        || string_field(occurrence.payload, "tool_name") != Some("Monitor")
    {
        return None;
    }
    let input = tool_input(occurrence.payload);
    let command = input.get("command").and_then(Value::as_str)?;
    let mut bash_input = Map::new();
    bash_input.insert("command".to_owned(), Value::String(command.to_owned()));
    if let Some(description) = input.get("description") {
        bash_input.insert("description".to_owned(), description.clone());
    }
    let mut out = occurrence.payload.clone();
    out.insert("tool_name".to_owned(), Value::String("Bash".to_owned()));
    out.insert("tool_input".to_owned(), Value::Object(bash_input));
    Some(out)
}

fn when_selects(handler: &Handler, payload: &Payload) -> bool {
    let Some(ref when) = handler.common().when else {
        return true;
    };
    Regex::new(&when.pattern).is_ok_and(|re| re.is_match(&named_field(payload, &when.field)))
}

fn select_handler(
    occurrence: &Occurrence<'_>,
    contract: EventContract,
    as_bash: Option<&Payload>,
    group: &Group,
    handler: Handler,
    matched: bool,
) -> Option<Selection> {
    let input = if matched {
        occurrence.payload.clone()
    } else {
        as_bash
            .cloned()
            .unwrap_or_else(|| occurrence.payload.clone())
    };
    let mut restricted = !matched;
    if let Some(ref if_rule) = handler.common().if_rule
        && contract.evaluates_if
    {
        let rule = parse_permission_rule(if_rule)?;
        if rule.tool == "Bash"
            && let Some(bash_payload) = as_bash
        {
            if !permission_rule_matches(&rule, bash_payload, occurrence.directories) {
                return None;
            }
            restricted = true;
        } else if (rule.tool == "Monitor" && !matched)
            || !permission_rule_matches(&rule, &input, occurrence.directories)
        {
            return None;
        }
    }
    if !when_selects(&handler, &input) {
        return None;
    }
    Some(Selection {
        group: group.clone(),
        handler,
        input,
        restricted,
    })
}

/// Selects every matching handler in `registry` for `occurrence`, preserving registry order.
pub fn select_handlers(
    registry: &Registry,
    occurrence: &Occurrence<'_>,
) -> Result<Vec<Selection>, HookloomError> {
    let Some(contract) = event_contract(occurrence.harness, occurrence.event) else {
        return Ok(Vec::new());
    };
    let Some(groups) = registry.events.get(occurrence.event) else {
        return Ok(Vec::new());
    };
    let as_bash = monitor_as_bash(occurrence);
    let mut out = Vec::new();
    for group in groups {
        if !group.harnesses().contains(&occurrence.harness) {
            continue;
        }
        let matcher = group.matcher().unwrap_or("");
        let matched = matcher_selects(
            occurrence.harness,
            occurrence.event,
            contract,
            matcher,
            occurrence.payload,
        )?;
        let matched_as_bash = if !matched && let Some(ref bash) = as_bash {
            matcher_selects(
                occurrence.harness,
                occurrence.event,
                contract,
                matcher,
                bash,
            )?
        } else {
            false
        };
        if !matched && !matched_as_bash {
            continue;
        }
        for handler in handlers_of(group) {
            if let Some(sel) = select_handler(
                occurrence,
                contract,
                as_bash.as_ref(),
                group,
                handler,
                matched,
            ) {
                out.push(sel);
            }
        }
    }
    Ok(out)
}
