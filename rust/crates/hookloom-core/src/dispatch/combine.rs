//! Folds multiple handler execution outcomes into one harness-specific response.

use crate::dispatch::bounded::head_and_tail;
use crate::dispatch::result::{BLOCKING_CODE, HookResult};
use crate::events::{Harness, event_contract};
use crate::registry::schema::OnFailure;
use serde_json::{Map, Value, json};

/// Execution outcome paired with its failure-policy and restriction flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Raw handler execution result.
    pub result: HookResult,
    /// Configured `onFailure` policy.
    pub on_failure: Option<OnFailure>,
    /// True when executed unattended in background (`async` or `asyncRewake`).
    pub background: bool,
    /// True when allow permissions and input rewrites must be suppressed.
    pub restricted: bool,
}

/// Final combined response handed back to the invoking harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// Process exit code to return to the harness.
    pub code: i32,
    /// Standard output to write.
    pub stdout: String,
    /// Standard error to write.
    pub stderr: String,
}

type JsonMap = Map<String, Value>;

/// Whether `event` ignores `onFailure: "block"` and keeps a failing handler's own result (`continue` still applies).
#[must_use]
pub fn is_policy_exempt(event: &str) -> bool {
    matches!(
        event,
        "Stop" | "SubagentStop" | "TaskCompleted" | "TeammateIdle"
    )
}

fn is_plain_text_event(event: &str) -> bool {
    matches!(
        event,
        "SessionStart"
            | "Setup"
            | "UserPromptSubmit"
            | "UserPromptExpansion"
            | "SubagentStart"
            | "PreCompact"
    )
}

fn permission_rank(val: Option<&Value>) -> Option<usize> {
    match val.and_then(Value::as_str) {
        Some("allow") => Some(0),
        Some("ask") => Some(1),
        Some("defer") => Some(2),
        Some("deny") => Some(3),
        _ => None,
    }
}

fn behavior_rank(val: Option<&Value>) -> Option<usize> {
    match val.and_then(Value::as_str) {
        Some("allow") => Some(0),
        Some("deny") => Some(1),
        _ => None,
    }
}

fn parse_object(text: &str) -> Option<JsonMap> {
    match serde_json::from_str::<Value>(text).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn invalid_json(text: &str) -> bool {
    text.starts_with('{') && parse_object(text).is_none()
}

/// Antigravity's refusal for `event`, as the protojson its strict parser accepts, or `None` when the event has no way to refuse.
fn antigravity_refusal(event: &str, message: &str) -> Option<Value> {
    match event {
        "PreToolUse" => Some(json!({ "decision": "deny", "reason": message })),
        "PreInvocation" | "PostInvocation" => Some(json!({
            "injectSteps": [{ "errorMessage": { "userMessage": message } }],
            "terminationBehavior": "terminate",
        })),
        _ => None,
    }
}

/// Whether `onFailure: "block"` can turn a failing handler into a refusal on `harness`'s `event`.
///
/// For Claude Code and Codex the refusal is exit status 2 (or a `PermissionRequest` denial), passed on any event just as a handler's own exit 2 is; Antigravity ignores exit status and has a refusal shape only on `PreToolUse`, `PreInvocation` and `PostInvocation`.
#[must_use]
pub fn failure_can_block(harness: Harness, event: &str) -> bool {
    harness != Harness::Antigravity || antigravity_refusal(event, "").is_some()
}

fn apply_policy(harness: Harness, event: &str, outcome: &Outcome) -> HookResult {
    let result = &outcome.result;
    let failure = result.failed
        || (result.code != 0 && result.code != BLOCKING_CODE)
        || (result.code == 0 && invalid_json(result.stdout.trim()));

    // A failure's text is a diagnostic, unlike the reason a handler gives when it blocks deliberately, which stays whole.
    let bounded;
    let result = if failure {
        bounded = HookResult {
            stderr: head_and_tail(&result.stderr),
            ..result.clone()
        };
        &bounded
    } else {
        result
    };

    if result.timed_out && event == "PreModelSwitch" {
        return HookResult {
            code: BLOCKING_CODE,
            ..result.clone()
        };
    }
    if !failure || outcome.background {
        return result.clone();
    }
    let Some(policy) = outcome.on_failure else {
        return result.clone();
    };
    if policy == OnFailure::Continue {
        return HookResult {
            code: 0,
            stdout: String::new(),
            ..result.clone()
        };
    }
    if is_policy_exempt(event) {
        return result.clone();
    }
    let message = if result.stderr.trim().is_empty() {
        format!("{event} handler failed and is configured to block.\n")
    } else {
        result.stderr.clone()
    };
    if harness == Harness::Antigravity {
        // `check_registry` rejects `block` wherever `failure_can_block` is false, so a loaded registry never reaches this arm.
        let Some(refusal) = antigravity_refusal(event, message.trim()) else {
            return result.clone();
        };
        return HookResult {
            code: 0,
            stdout: refusal.to_string(),
            stderr: String::new(),
            ..result.clone()
        };
    }
    if event == "PermissionRequest" {
        let denial = json!({
            "hookSpecificOutput": {
                "hookEventName": event,
                "decision": {
                    "behavior": "deny",
                    "message": message.trim(),
                }
            }
        });
        return HookResult {
            code: 0,
            stdout: denial.to_string(),
            stderr: String::new(),
            ..result.clone()
        };
    }
    HookResult {
        code: BLOCKING_CODE,
        stdout: String::new(),
        stderr: message,
        ..result.clone()
    }
}

fn specific(output: &JsonMap) -> JsonMap {
    output
        .get("hookSpecificOutput")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn without(mut map: JsonMap, keys: &[&str]) -> JsonMap {
    for k in keys {
        map.remove(*k);
    }
    map
}

fn restrict(mut output: JsonMap) -> JsonMap {
    let inner = specific(&output);
    if inner.is_empty() {
        return output;
    }
    let kept = without(inner, &["updatedInput"]);
    let sanitized = if kept.get("permissionDecision").and_then(Value::as_str) == Some("allow") {
        without(kept, &["permissionDecision", "permissionDecisionReason"])
    } else {
        kept
    };
    output.insert("hookSpecificOutput".to_owned(), Value::Object(sanitized));
    output
}

fn drop_overruled(outputs: Vec<JsonMap>) -> Vec<JsonMap> {
    let max_perm = outputs
        .iter()
        .filter_map(|o| permission_rank(specific(o).get("permissionDecision")))
        .max();
    let blocked = outputs
        .iter()
        .any(|o| o.get("decision").and_then(Value::as_str) == Some("block"));

    outputs
        .into_iter()
        .map(|mut output| {
            let inner = specific(&output);
            if let (Some(max_rank), Some(rank)) =
                (max_perm, permission_rank(inner.get("permissionDecision")))
                && rank < max_rank
            {
                output.insert(
                    "hookSpecificOutput".to_owned(),
                    Value::Object(without(
                        inner,
                        &["permissionDecision", "permissionDecisionReason"],
                    )),
                );
            }
            if blocked
                && let Some(dec) = output.get("decision")
                && dec.as_str() != Some("block")
            {
                output = without(output, &["decision", "reason"]);
            }
            output
        })
        .collect()
}

fn strictest(left: Value, right: Value, is_behavior: bool) -> Value {
    let l_rank = if is_behavior {
        behavior_rank(Some(&left))
    } else {
        permission_rank(Some(&left))
    };
    let r_rank = if is_behavior {
        behavior_rank(Some(&right))
    } else {
        permission_rank(Some(&right))
    };
    match (l_rank, r_rank) {
        (Some(l), Some(r)) if r > l => right,
        (None, Some(_)) => right,
        _ => left,
    }
}

fn merge_value(left: Value, right: Value, key: &str) -> Value {
    if key == "updatedInput" {
        return right;
    }
    if key == "behavior" {
        return strictest(left, right, true);
    }
    if key == "permissionDecision" {
        return strictest(left, right, false);
    }
    if key == "continue" {
        let l = left.as_bool() != Some(false);
        let r = right.as_bool() != Some(false);
        return Value::Bool(l && r);
    }
    match (left, right) {
        (Value::Object(l), Value::Object(r)) => Value::Object(merge_objects(l, r)),
        (Value::Array(mut l), Value::Array(r)) => {
            l.extend(r);
            Value::Array(l)
        }
        (Value::String(l), Value::String(r)) if key != "decision" && key != "hookEventName" => {
            if l == r {
                Value::String(l)
            } else {
                Value::String(format!("{l}\n{r}"))
            }
        }
        (_, r) => r,
    }
}

fn merge_objects(mut left: JsonMap, right: JsonMap) -> JsonMap {
    for (k, rv) in right {
        if let Some(lv) = left.remove(&k) {
            let merged = merge_value(lv, rv, &k);
            left.insert(k, merged);
        } else {
            left.insert(k, rv);
        }
    }
    left
}

fn with_text(event: &str, mut combined: JsonMap, text: &str) -> JsonMap {
    if !is_plain_text_event(event) {
        return combined;
    }
    let mut inner = specific(&combined);
    let next = match inner.get("additionalContext").and_then(Value::as_str) {
        Some(prior) => format!("{prior}\n{text}"),
        None => text.to_owned(),
    };
    inner.insert("hookEventName".to_owned(), Value::String(event.to_owned()));
    inner.insert("additionalContext".to_owned(), Value::String(next));
    combined.insert("hookSpecificOutput".to_owned(), Value::Object(inner));
    combined
}

fn structured(event: &str, harness: Harness, successful: &[&Outcome]) -> String {
    let mut outputs = Vec::new();
    let mut plain = Vec::new();
    for outcome in successful {
        let trimmed = outcome.result.stdout.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(obj) = parse_object(trimmed) {
            outputs.push(if outcome.restricted {
                restrict(obj)
            } else {
                obj
            });
        } else {
            plain.push(trimmed.to_owned());
        }
    }
    let mut drained = drop_overruled(outputs).into_iter();
    let Some(first) = drained.next() else {
        return if plain.is_empty() {
            String::new()
        } else {
            format!("{}\n", plain.join("\n"))
        };
    };
    let combined = drained.fold(first, merge_objects);
    let final_obj = if !plain.is_empty() && event_contract(harness, event).is_some() {
        with_text(event, combined, &plain.join("\n"))
    } else {
        combined
    };
    format!("{}\n", Value::Object(final_obj))
}

const ANTIGRAVITY_PRE_TOOL_ORDER: [&str; 4] = ["allow", "ask", "force_ask", "deny"];
const ANTIGRAVITY_PRE_INVOCATION_ORDER: [&str; 2] = ["", "terminate"];
const ANTIGRAVITY_POST_INVOCATION_ORDER: [&str; 3] = ["", "force_continue", "terminate"];

fn join_unique_reasons<'a>(reasons: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut unique = Vec::new();
    for r in reasons {
        let trimmed = r.trim();
        if !trimmed.is_empty() && !unique.iter().any(|u: &String| u == trimmed) {
            unique.push(trimmed.to_owned());
        }
    }
    if unique.is_empty() {
        None
    } else {
        Some(unique.join("\n"))
    }
}

struct NormalizedAntigravityPreTool<'a> {
    decision_rank: Option<usize>,
    reason: Option<&'a str>,
    permission_overrides: Vec<String>,
    overwrite: Option<&'a JsonMap>,
}

fn normalize_antigravity_pre_tool(output: &JsonMap) -> NormalizedAntigravityPreTool<'_> {
    let raw_decision_rank = output
        .get("decision")
        .and_then(Value::as_str)
        .and_then(|d| ANTIGRAVITY_PRE_TOOL_ORDER.iter().position(|x| *x == d));
    let allow_tool = output.get("allowTool").and_then(Value::as_bool);
    let deny_reason = output.get("denyReason").and_then(Value::as_str);
    let legacy_deny = raw_decision_rank.is_none()
        && (allow_tool == Some(false) || (deny_reason.is_some() && allow_tool != Some(true)));
    let decision_rank = if legacy_deny {
        Some(3) // "deny"
    } else {
        raw_decision_rank
    };
    let reason = output
        .get("reason")
        .and_then(Value::as_str)
        .or(if legacy_deny { deny_reason } else { None });
    let permission_overrides = output
        .get("permissionOverrides")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let overwrite = output.get("overwrite").and_then(Value::as_object);
    NormalizedAntigravityPreTool {
        decision_rank,
        reason,
        permission_overrides,
        overwrite,
    }
}

fn merge_antigravity_pre_tool(outputs: &[JsonMap]) -> Option<JsonMap> {
    let normalized: Vec<_> = outputs.iter().map(normalize_antigravity_pre_tool).collect();
    let max_rank = normalized.iter().filter_map(|n| n.decision_rank).max();
    let mut merged = JsonMap::new();
    if let Some(rank) = max_rank {
        merged.insert(
            "decision".to_owned(),
            Value::String(ANTIGRAVITY_PRE_TOOL_ORDER[rank].to_owned()),
        );
    }
    if let Some(reason) = join_unique_reasons(normalized.iter().filter_map(|n| {
        if let Some(max) = max_rank
            && n.decision_rank != Some(max)
        {
            return None;
        }
        n.reason
    })) {
        merged.insert("reason".to_owned(), Value::String(reason));
    }
    let mut overrides = Vec::new();
    let mut overwrite = JsonMap::new();
    for entry in normalized {
        for item in entry.permission_overrides {
            if !overrides.contains(&item) {
                overrides.push(item);
            }
        }
        if let Some(ow) = entry.overwrite {
            for (k, v) in ow {
                overwrite.insert(k.clone(), v.clone());
            }
        }
    }
    if !overrides.is_empty() {
        merged.insert(
            "permissionOverrides".to_owned(),
            Value::Array(overrides.into_iter().map(Value::String).collect()),
        );
    }
    if !overwrite.is_empty() {
        merged.insert("overwrite".to_owned(), Value::Object(overwrite));
    }
    (!merged.is_empty()).then_some(merged)
}

fn collect_inject_steps(outputs: &[JsonMap]) -> Vec<Value> {
    let mut out = Vec::new();
    for output in outputs {
        if let Some(steps) = output.get("injectSteps").and_then(Value::as_array) {
            for step in steps {
                if step.is_object() {
                    out.push(step.clone());
                }
            }
        }
    }
    out
}

fn merge_antigravity_invocation(outputs: &[JsonMap], order: &[&str]) -> Option<JsonMap> {
    let inject_steps = collect_inject_steps(outputs);
    let max_rank = outputs
        .iter()
        .filter_map(|o| o.get("terminationBehavior").and_then(Value::as_str))
        .filter_map(|tb| order.iter().position(|x| *x == tb))
        .max()
        .unwrap_or(0);
    let tb = order[max_rank];
    let mut merged = JsonMap::new();
    if !inject_steps.is_empty() {
        merged.insert("injectSteps".to_owned(), Value::Array(inject_steps));
    }
    if !tb.is_empty() {
        merged.insert(
            "terminationBehavior".to_owned(),
            Value::String(tb.to_owned()),
        );
    }
    (!merged.is_empty()).then_some(merged)
}

fn merge_antigravity_stop(outputs: &[JsonMap]) -> Option<JsonMap> {
    let continuing: Vec<&JsonMap> = outputs
        .iter()
        .filter(|o| o.get("decision").and_then(Value::as_str) == Some("continue"))
        .collect();
    if !continuing.is_empty() {
        let mut merged = JsonMap::new();
        merged.insert("decision".to_owned(), Value::String("continue".to_owned()));
        if let Some(reason) = join_unique_reasons(
            continuing
                .iter()
                .filter_map(|o| o.get("reason").and_then(Value::as_str)),
        ) {
            merged.insert("reason".to_owned(), Value::String(reason));
        }
        return Some(merged);
    }
    let decided = outputs
        .iter()
        .rfind(|o| o.get("decision").and_then(Value::as_str).is_some())?;
    let mut merged = JsonMap::new();
    if let Some(dec) = decided.get("decision").cloned() {
        merged.insert("decision".to_owned(), dec);
    }
    if let Some(reason) = decided
        .get("reason")
        .and_then(Value::as_str)
        .filter(|r| !r.trim().is_empty())
    {
        merged.insert("reason".to_owned(), Value::String(reason.to_owned()));
    }
    Some(merged)
}

fn merge_antigravity_event(event: &str, outputs: &[JsonMap]) -> Option<JsonMap> {
    match event {
        "PreToolUse" => merge_antigravity_pre_tool(outputs),
        "PostToolUse" => {
            let winner = outputs
                .iter()
                .rfind(|o| o.get("overwriteResult").and_then(Value::as_str).is_some())?;
            let mut merged = JsonMap::new();
            if let Some(val) = winner.get("overwriteResult").cloned() {
                merged.insert("overwriteResult".to_owned(), val);
            }
            Some(merged)
        }
        "SessionStart" => {
            let steps = collect_inject_steps(outputs);
            if steps.is_empty() {
                None
            } else {
                let mut merged = JsonMap::new();
                merged.insert("injectSteps".to_owned(), Value::Array(steps));
                Some(merged)
            }
        }
        "PreInvocation" => merge_antigravity_invocation(outputs, &ANTIGRAVITY_PRE_INVOCATION_ORDER),
        "PostInvocation" => {
            merge_antigravity_invocation(outputs, &ANTIGRAVITY_POST_INVOCATION_ORDER)
        }
        "Stop" => merge_antigravity_stop(outputs),
        _ => None,
    }
}

fn combine_antigravity(event: &str, settled: &[Outcome]) -> Response {
    let outputs: Vec<JsonMap> = settled
        .iter()
        .filter(|o| o.result.code == 0)
        .filter_map(|o| parse_object(o.result.stdout.trim()))
        .collect();
    let stderr: String = settled.iter().map(|o| o.result.stderr.as_str()).collect();
    if let Some(merged) = merge_antigravity_event(event, &outputs) {
        return Response {
            code: 0,
            stdout: format!("{}\n", Value::Object(merged)),
            stderr,
        };
    }
    let code = settled
        .iter()
        .find(|o| o.result.code != 0)
        .map_or(0, |o| o.result.code);
    Response {
        code,
        stdout: String::new(),
        stderr,
    }
}

/// Applies failure policies to `outcomes` and merges them into one harness [`Response`].
#[must_use]
pub fn combine(harness: Harness, event: &str, outcomes: &[Outcome]) -> Response {
    let settled: Vec<Outcome> = outcomes
        .iter()
        .map(|o| Outcome {
            result: apply_policy(harness, event, o),
            ..o.clone()
        })
        .collect();
    if harness == Harness::Antigravity {
        return combine_antigravity(event, &settled);
    }
    let successful: Vec<&Outcome> = settled.iter().filter(|o| o.result.code == 0).collect();
    let blocking: Vec<&Outcome> = settled
        .iter()
        .filter(|o| o.result.code == BLOCKING_CODE)
        .collect();
    let stdout = structured(event, harness, &successful);
    let stderr: String = settled.iter().map(|o| o.result.stderr.as_str()).collect();
    let stops = parse_object(&stdout).and_then(|obj| obj.get("continue").and_then(Value::as_bool))
        == Some(false);
    if !blocking.is_empty() && !stops {
        let block_stderr: String = blocking.iter().map(|o| o.result.stderr.as_str()).collect();
        return Response {
            code: BLOCKING_CODE,
            stdout: String::new(),
            stderr: block_stderr,
        };
    }
    if !stdout.is_empty() {
        return Response {
            code: 0,
            stdout,
            stderr,
        };
    }
    let code = settled
        .iter()
        .find(|o| o.result.code != 0 && o.result.code != BLOCKING_CODE)
        .map_or(0, |o| o.result.code);
    Response {
        code,
        stdout,
        stderr,
    }
}
