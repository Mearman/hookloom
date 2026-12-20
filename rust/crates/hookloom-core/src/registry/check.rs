//! Semantic validation of parsed registries against per-harness event contracts.

use crate::dispatch::combine::{failure_can_block, is_policy_exempt};
use crate::dispatch::permission_rule::permission_rule_problem;
use crate::events::{EventContract, Harness, event_contract};
use crate::matcher::matches_everything;
use crate::registry::schema::{Group, Handler, OnFailure, Registry, handlers_of};
use regex::Regex;

/// Validation problem reporting why a harness cannot run an event group or handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Harness encountering the incompatibility.
    pub harness: Harness,
    /// Lifecycle event name.
    pub event: String,
    /// Human-readable reason.
    pub message: String,
}

fn unsupported_fields(harness: Harness, handler: &Handler) -> Vec<&'static str> {
    let mut found = Vec::new();
    let check_cmd_field =
        |cond: bool, name: &'static str, list: &[&str], out: &mut Vec<&'static str>| {
            if cond && list.contains(&name) {
                out.push(name);
            }
        };
    let forbidden: &[&str] = match harness {
        Harness::Claude => &["additionalContextLimit", "commandWindows"],
        Harness::Codex => &["args", "asyncRewake", "if", "shell"],
        Harness::Antigravity => &[
            "additionalContextLimit",
            "args",
            "async",
            "asyncRewake",
            "commandWindows",
            "if",
            "shell",
        ],
    };
    if let Handler::Command(cmd) = handler {
        check_cmd_field(
            cmd.additional_context_limit.is_some(),
            "additionalContextLimit",
            forbidden,
            &mut found,
        );
        check_cmd_field(cmd.args.is_some(), "args", forbidden, &mut found);
        check_cmd_field(cmd.async_mode.is_some(), "async", forbidden, &mut found);
        check_cmd_field(
            cmd.async_rewake.is_some(),
            "asyncRewake",
            forbidden,
            &mut found,
        );
        check_cmd_field(
            cmd.command_windows.is_some(),
            "commandWindows",
            forbidden,
            &mut found,
        );
        check_cmd_field(cmd.common.if_rule.is_some(), "if", forbidden, &mut found);
        check_cmd_field(
            cmd.common.on_failure.is_some(),
            "onFailure",
            forbidden,
            &mut found,
        );
        check_cmd_field(cmd.shell.is_some(), "shell", forbidden, &mut found);
    } else {
        let common = handler.common();
        check_cmd_field(common.if_rule.is_some(), "if", forbidden, &mut found);
        check_cmd_field(
            common.on_failure.is_some(),
            "onFailure",
            forbidden,
            &mut found,
        );
    }
    found
}

fn is_advisory_deciding_event(event: &str) -> bool {
    matches!(event, "UserPromptSubmit" | "PreInvocation")
}

fn handler_problems(
    harness: Harness,
    event: &str,
    contract: EventContract,
    handler: &Handler,
) -> Vec<String> {
    let mut problems = Vec::new();
    let background = matches!(
        handler,
        Handler::Command(c) if c.async_mode == Some(true) || c.async_rewake == Some(true)
    );
    let unsupported = unsupported_fields(harness, handler);
    if !unsupported.is_empty() {
        problems.push(format!(
            "{harness} does not support the handler fields {}",
            unsupported.join(", ")
        ));
    }
    if matches!(handler, Handler::Http(_)) && harness != Harness::Claude {
        problems.push("HTTP handlers are only supported by Claude Code".to_owned());
    }
    if let Handler::Command(cmd) = handler
        && cmd.async_mode == Some(true)
        && cmd.async_rewake == Some(true)
    {
        problems.push("async and asyncRewake cannot be combined".to_owned());
    }
    let common = handler.common();
    if common.on_failure == Some(OnFailure::Block)
        && !is_policy_exempt(event)
        && !failure_can_block(harness, event)
    {
        problems.push(format!(
            "{harness} cannot refuse {event}, so onFailure must be continue"
        ));
    }
    if let Some(ref rule) = common.if_rule {
        if !contract.evaluates_if {
            problems.push(format!("{harness} ignores if on this event"));
        }
        if let Some(problem) = permission_rule_problem(rule) {
            problems.push(problem);
        }
    }
    if let Some(timeout) = common.timeout
        && timeout > contract.max_timeout_seconds
    {
        problems.push(format!(
            "timeout {timeout} exceeds the {} second limit a plugin hook has on this event",
            contract.max_timeout_seconds
        ));
    }
    if common.cache.is_some() {
        if contract.decides {
            problems.push(
                "a deciding event cannot cache, because a silent hit would skip the decision"
                    .to_owned(),
            );
        }
        if background {
            problems.push("a background handler has no result to cache".to_owned());
        }
    }
    if common.repeat.is_some() {
        if contract.decides && !is_advisory_deciding_event(event) {
            problems.push(
                "a deciding event cannot suppress repeats, because a dropped block would skip the decision"
                    .to_owned(),
            );
        }
        if background {
            problems.push("a background handler has no output to suppress".to_owned());
        }
    }
    problems
}

fn group_problems(harness: Harness, event: &str, group: &Group) -> Vec<String> {
    let Some(contract) = event_contract(harness, event) else {
        return vec![format!("{harness} has no {event} event")];
    };
    if !contract.registered_by_plugin {
        return vec![format!(
            "the plugin does not register {event}; keep this hook in the native settings"
        )];
    }
    let mut problems = Vec::new();
    let matcher = group.matcher().unwrap_or("");
    if !matcher.is_empty() {
        if contract.match_field.is_none() {
            problems.push(format!("{harness} does not support matchers on this event"));
        }
        if !matches_everything(matcher) && Regex::new(matcher).is_err() {
            let quoted = serde_json::to_string(matcher).unwrap_or_else(|_| format!("{matcher:?}"));
            problems.push(format!(
                "matcher {quoted} is not a valid regular expression"
            ));
        }
    }
    for handler in handlers_of(group) {
        problems.extend(handler_problems(harness, event, contract, &handler));
    }
    problems
}

/// Checks `registry` against every selected harness and returns all compatibility problems.
#[must_use]
pub fn check_registry(registry: &Registry, selected: &[Harness]) -> Vec<Problem> {
    let mut out = Vec::new();
    for (event, entries) in &registry.events {
        for group in entries {
            for &harness in group.harnesses() {
                if !selected.contains(&harness) {
                    continue;
                }
                for message in group_problems(harness, event, group) {
                    out.push(Problem {
                        harness,
                        event: event.clone(),
                        message,
                    });
                }
            }
        }
    }
    out
}
